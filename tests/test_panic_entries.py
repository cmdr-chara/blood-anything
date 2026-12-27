import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
IMAGE = Path(os.environ.get("BA_IMAGE_CHECKOUT", "/home/ubuntu/repos/clones/image"))
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
pub fn checked(x: u8) -> u8 {
    if x == 0 { panic!("bad {x}") }
    x + 1
}
pub fn unwrap_like(x: Option<u8>) -> u8 {
    match x { Some(v) => v, None => panic!("missing") }
}
pub fn generic_checked<T: Copy>(value: T, ok: bool) -> T {
    if ok { value } else { panic!("bad generic value") }
}
pub fn pair<T: Copy>(v: T, x: T) -> (T, T) { (v, generic_checked(x, true)) }
pub fn generic_caller(x: u8) -> u8 { generic_checked(x, true) }
pub fn pair_caller(x: u8) -> (u8, u8) { pair(3u8, x) }
pub fn caller(x: u8) -> u8 { checked(x) }
'''

ORACLE_MAIN = r'''
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    println!("checked {} {}", checked(1), checked(254));
    println!("checked_panics {}", std::panic::catch_unwind(|| checked(0)).is_err());
    println!("unwrap {}", unwrap_like(Some(9)));
    println!("unwrap_panics {}", std::panic::catch_unwind(|| unwrap_like(None)).is_err());
    println!("generic {}", generic_checked(7u8, true));
    println!("generic_panics {}", std::panic::catch_unwind(|| generic_checked(7u8, false)).is_err());
    println!("caller {} {}", generic_caller(8), caller(2));
    println!("pair {:?}", pair_caller(6));
}
'''


EFFECT_SOURCE = r"""
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

static DISPLAYS: AtomicU64 = AtomicU64::new(0);
static DROPS: AtomicU64 = AtomicU64::new(0);
static REORDERED_DISPLAYS: AtomicU64 = AtomicU64::new(0);
static DEBUGS: AtomicU64 = AtomicU64::new(0);

#[inline(never)]
pub fn bump(calls: &mut u64) -> u32 {
    *calls += 1;
    *calls as u32
}
pub fn effectful(calls: &mut u64) -> u8 {
    panic!("{}", { *calls += 1; 42 })
}
pub fn direct_bump(calls: &mut u64) -> u8 {
    panic!("{}", bump(calls))
}
pub fn prefix_bump(calls: &mut u64, x: u32) -> u8 {
    panic!("prefix {}", { bump(calls); x })
}
pub fn zero_divisor(x: u32) -> u8 {
    panic!("{}", 100u32 / x)
}
pub fn reordered_scalars(calls: &mut u64) -> u8 {
    panic!("{1:?} {0}", { *calls += 1; 3u32 }, { *calls += 1; 4u32 })
}
pub fn repeated_effect(calls: &mut u64) -> u8 {
    panic!("{0} {0}", { *calls += 1; 5u32 })
}
pub fn two_panics(mode: bool) -> u8 {
    if mode { panic!("{}", 1u32) }
    panic!("{1} {0}", 2u32, 3u32)
}
pub fn closure_mixed(calls: &mut u64, mode: bool) -> u8 {
    let mut f = || { *calls += 1; panic!("closure {}", 7u32) };
    if mode { panic!("ok {}", 3u32) } else { f() }
}

pub struct Custom;
impl fmt::Display for Custom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        DISPLAYS.fetch_add(1, Ordering::SeqCst);
        write!(f, "custom")
    }
}
pub fn custom_display() -> u8 { panic!("{}", Custom) }

#[derive(Copy, Clone, Debug)]
pub struct ReorderedCustom { n: u8 }
impl fmt::Display for ReorderedCustom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        REORDERED_DISPLAYS.fetch_add(1, Ordering::SeqCst);
        write!(f, "reordered")
    }
}
pub fn reordered_custom(c: ReorderedCustom, s: u32) -> u8 {
    panic!("{1:?} {0}", c, s)
}

pub struct ManualDebug;
impl fmt::Debug for ManualDebug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        DEBUGS.fetch_add(1, Ordering::SeqCst);
        write!(f, "manual")
    }
}
pub fn manual_debug() -> u8 { panic!("{:?}", ManualDebug) }

pub struct Droppable;
impl fmt::Display for Droppable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "drop") }
}
impl Drop for Droppable {
    fn drop(&mut self) { DROPS.fetch_add(1, Ordering::SeqCst); }
}
pub fn drop_payload() -> u8 {
    let payload = Droppable;
    panic!("{}", payload)
}

#[inline(never)]
pub fn inner_effect(calls: &mut u64) -> u8 { *calls += 1; panic!("inner") }
pub fn nested_effect(calls: &mut u64) -> u8 { panic!("{}", inner_effect(calls)) }
"""

EFFECT_ORACLE_MAIN = r"""
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut calls = 0;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| effectful(&mut calls))).is_err();
    println!("effectful {} {}", panicked, calls);
    let mut direct_calls = 0;
    let direct_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| direct_bump(&mut direct_calls))).is_err();
    println!("direct {} {}", direct_panicked, direct_calls);
    let mut prefix_calls = 0;
    let prefix_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prefix_bump(&mut prefix_calls, 9))).is_err();
    println!("prefix {} {}", prefix_panicked, prefix_calls);
    println!("zero_divisor {}", std::panic::catch_unwind(|| zero_divisor(0)).is_err());
    let mut reordered_calls = 0;
    let reordered_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reordered_scalars(&mut reordered_calls))).is_err();
    println!("reordered {} {}", reordered_panicked, reordered_calls);
    let mut repeated_calls = 0;
    let repeated_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| repeated_effect(&mut repeated_calls))).is_err();
    println!("repeated {} {}", repeated_panicked, repeated_calls);
    println!("two_panics {}", std::panic::catch_unwind(|| two_panics(true)).is_err());
    println!("custom {} {}", std::panic::catch_unwind(|| custom_display()).is_err(), DISPLAYS.load(Ordering::SeqCst));
    println!("reordered_custom {} {}", std::panic::catch_unwind(|| reordered_custom(ReorderedCustom { n: 7 }, 3)).is_err(), REORDERED_DISPLAYS.load(Ordering::SeqCst));
    println!("manual_debug {} {}", std::panic::catch_unwind(|| manual_debug()).is_err(), DEBUGS.load(Ordering::SeqCst));
    println!("drop {} {}", std::panic::catch_unwind(|| drop_payload()).is_err(), DROPS.load(Ordering::SeqCst));
    let mut nested_calls = 0;
    let nested_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| nested_effect(&mut nested_calls))).is_err();
    println!("nested {} {}", nested_panicked, nested_calls);
}
"""

RECT_WITNESS = r'''
pub struct TinyImage { w: u32, h: u32 }

impl BaTrait_images_generic_image_GenericImageView<Luma<u8>> for TinyImage {
    fn dimensions(arg0: TinyImage) -> (u32, u32) { (arg0.w, arg0.h) }
    fn get_pixel(arg0: TinyImage, move arg1: u32, move arg2: u32) -> Luma<u8> { Luma<u8> { field0: [0u8] } }
    fn height(arg0: TinyImage) -> u32 { arg0.h }
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
    fn pixel_blend(mut arg0: Luma<u8>, arg1: Luma<u8>) -> () { () }
    fn pixel_invert(mut arg0: Luma<u8>) -> () { () }
    fn width(arg0: TinyImage) -> u32 { arg0.w }
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def blood_test(port, filename, db):
    return subprocess.run(
        ["blood", "--db", str(db), "test", "--engine", "native", filename],
        cwd=port,
        env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
        capture_output=True,
        text=True,
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class PanicEntries(unittest.TestCase):
    def test_panic_entries_match_rust_success_and_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "panic.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = dict(line.split(maxsplit=1) for line in subprocess.check_output([binary], text=True).splitlines())
            self.assertEqual(rows["checked"], "2 255")
            self.assertEqual(rows["checked_panics"], "true")
            self.assertEqual(rows["unwrap"], "9")
            self.assertEqual(rows["unwrap_panics"], "true")
            self.assertEqual(rows["generic"], "7")
            self.assertEqual(rows["generic_panics"], "true")
            self.assertEqual(rows["caller"], "8 3")
            self.assertEqual(rows["pair"], "(3, 6)")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            (port / "panic_positive.blood").write_text('''namespace baport
test "panic entries positive" {
 assert checked(1) == 2u8
 assert checked(254) == 255u8
 assert unwrap_like(.Some(9u8)) == 9u8
 assert generic_checked<u8>(7u8, true) == 7u8
 assert generic_checked__u8(7u8, true) == 7u8
 assert generic_caller(8u8) == 8u8
 assert caller(2u8) == 3u8
 let direct = pair<u8>(4u8, 6u8)
 assert direct.0 == 4u8
 assert direct.1 == 6u8
 let concrete = pair__u8(5u8, 6u8)
 assert concrete.0 == 5u8
 assert concrete.1 == 6u8
 let nested = pair_caller(6u8)
 assert nested.0 == 3u8
 assert nested.1 == 6u8
}
''')
            (port / "panic_negative.blood").write_text('''namespace baport
test "panic zero" { let _ = checked(0) }
test "panic none" { let _ = unwrap_like(.None) }
test "panic generic" { let _ = generic_checked<u8>(7u8, false) }
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            positive = blood_test(port, "panic_positive.blood", root / "positive-db")
            self.assertEqual(positive.returncode, 0, positive.stdout + positive.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", positive.stdout + positive.stderr)
            negative = blood_test(port, "panic_negative.blood", root / "negative-db")
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("listed=0 picked=3 executed=3 passed=0 failed=3 skipped=0 refused=0", negative.stdout + negative.stderr)
            self.assertEqual((negative.stdout + negative.stderr).count("blood trap: assertion_failed"), 3)


    def test_effectful_or_custom_panic_payloads_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "panic_effects.rs"
            source.write_text(EFFECT_SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(EFFECT_SOURCE + EFFECT_ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = dict(line.split(maxsplit=1) for line in subprocess.check_output([binary], text=True).splitlines())
            self.assertEqual(rows["effectful"], "true 1")
            self.assertEqual(rows["direct"], "true 1")
            self.assertEqual(rows["prefix"], "true 1")
            self.assertEqual(rows["zero_divisor"], "true")
            self.assertEqual(rows["reordered"], "true 2")
            self.assertEqual(rows["repeated"], "true 1")
            self.assertEqual(rows["two_panics"], "true")
            self.assertEqual(rows["custom"], "true 1")
            self.assertEqual(rows["reordered_custom"], "true 1")
            self.assertEqual(rows["manual_debug"], "true 1")
            self.assertEqual(rows["drop"], "true 1")
            self.assertEqual(rows["nested"], "true 1")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for rust in [
                "effectful",
                "direct_bump",
                "prefix_bump",
                "zero_divisor",
                "nested_effect",
                "reordered_scalars",
                "repeated_effect",
                "two_panics",
            ]:
                self.assertIsNone(items[rust]["todo"], rust)
            for rust in ["custom_display", "reordered_custom", "manual_debug", "drop_payload", "closure_mixed"]:
                self.assertIsNotNone(items[rust]["todo"], rust)
            self.assertEqual(items["custom_display"]["todo"], "panic display payload")

            blood = (port / "port.blood").read_text()
            effect_pos = blood.index("pub fn effectful")
            self.assertLess(blood.index("calls +=", effect_pos), blood.index("assert false", effect_pos))
            direct_pos = blood.index("pub fn direct_bump")
            self.assertLess(blood.index("bump(mut calls)", direct_pos), blood.index("assert false", direct_pos))
            prefix_pos = blood.index("pub fn prefix_bump")
            self.assertLess(blood.index("bump(mut calls)", prefix_pos), blood.index("assert false", prefix_pos))
            nested_pos = blood.index("pub fn nested_effect")
            self.assertLess(blood.index("inner_effect(mut calls)", nested_pos), blood.index("assert false", nested_pos))
            def generated_function(name):
                start = blood.index(f"pub fn {name}")
                end = blood.find("\npub fn ", start + 1)
                return blood[start:end if end >= 0 else len(blood)]

            reordered_body = generated_function("reordered_scalars")
            first_input = re.search(r"baPanicArg\d+_0", reordered_body)
            second_input = re.search(r"baPanicArg\d+_1", reordered_body)
            self.assertIsNotNone(first_input)
            self.assertIsNotNone(second_input)
            self.assertLess(first_input.start(), second_input.start())
            self.assertLess(second_input.start(), reordered_body.index("assert false"))
            repeated_body = generated_function("repeated_effect")
            self.assertEqual(repeated_body.count("calls +="), 1)
            two_body = generated_function("two_panics")
            self.assertEqual(two_body.count("assert false"), 2)

            (port / "ordered_negative.blood").write_text('''namespace baport
test "division happens before panic" { let _ = zero_divisor(0u32) }
test "direct bump panic" { let calls = 0u64; let _ = direct_bump(mut calls) }
test "prefix bump panic" { let calls = 0u64; let _ = prefix_bump(mut calls, 9u32) }
test "reordered panic" { let calls = 0u64; let _ = reordered_scalars(mut calls) }
test "repeated panic" { let calls = 0u64; let _ = repeated_effect(mut calls) }
''')
            negative = blood_test(port, "ordered_negative.blood", root / "ordered-db")
            self.assertNotEqual(negative.returncode, 0)
            output = negative.stdout + negative.stderr
            self.assertIn("listed=0 picked=5 executed=5 passed=0 failed=5 skipped=0 refused=0", output)
            self.assertEqual(output.count("blood trap: division_by_zero"), 1)
            self.assertEqual(output.count("blood trap: assertion_failed"), 4)

    @unittest.skipUnless((IMAGE / "Cargo.toml").is_file(), "requires pinned image checkout")
    def test_real_image_rect_assert_and_panic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "rect_panic_oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE}" }}\n'
            )
            (oracle_dir / "src/main.rs").write_text(r'''
use image::{GenericImageView, RgbaImage};
use image::math::Rect;
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let image = RgbaImage::new(4, 3);
    let inside = Rect { x: 1, y: 1, width: 2, height: 2 };
    let outside = Rect { x: 3, y: 1, width: 2, height: 1 };
    println!("inside={}", std::panic::catch_unwind(|| { let _ = image.view(inside); }).is_ok());
    println!("outside={}", std::panic::catch_unwind(|| { let _ = image.view(outside); }).is_err());
}
''')
            oracle = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--manifest-path", str(oracle_dir / "Cargo.toml")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("inside=true", oracle.stdout)
            self.assertIn("outside=true", oracle.stdout)

            port = root / "port"
            translated = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for rust in ["math::rect::Rect::assert_in_bounds_of", "math::rect::panic_out_of_bounds"]:
                self.assertIsNone(items[rust]["todo"], rust)

            positive_witness = RECT_WITNESS.replace("TinyImage", "TinyPositiveImage")
            (port / "rect_positive.blood").write_text(f'''namespace baport
{positive_witness}
test "rect assert positive" {{
    let img = TinyPositiveImage {{ w: 4, h: 3 }}
    let inside = Rect {{ x: 1, y: 1, width: 2, height: 2 }}
    math__rect__Rect_assert_in_bounds_of<Luma<u8>, TinyPositiveImage>(inside, img)
    assert math__rect__Rect_shrink_to_bounds_of<Luma<u8>, TinyPositiveImage>(inside, img).width == 2
}}
''')
            negative_witness = RECT_WITNESS.replace("TinyImage", "TinyNegativeImage")
            (port / "rect_negative.blood").write_text(f'''namespace baport
{negative_witness}
test "rect assert panic" {{
    let img = TinyNegativeImage {{ w: 4, h: 3 }}
    let outside = Rect {{ x: 3, y: 1, width: 2, height: 1 }}
    math__rect__Rect_assert_in_bounds_of<Luma<u8>, TinyNegativeImage>(outside, img)
}}
''')
            positive = blood_test(port, "rect_positive.blood", root / "rect-positive-db")
            self.assertEqual(positive.returncode, 0, positive.stdout + positive.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", positive.stdout + positive.stderr)
            negative = blood_test(port, "rect_negative.blood", root / "rect-negative-db")
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", negative.stdout + negative.stderr)
            self.assertIn("blood trap: assertion_failed", negative.stdout + negative.stderr)
