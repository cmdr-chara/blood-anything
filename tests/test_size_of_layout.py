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
SKILL = ROOT / "skills/blood-anything"
_IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(_IMAGE_ENV) if _IMAGE_ENV else next(
    (candidate for candidate in [ROOT.parent / "clones" / "image"] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "image",
)
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
#[repr(C)]
pub struct ReprC { a: u8, b: u32, c: u8 }
pub struct RustRepr { a: u8, b: u64, c: u8 }
pub enum EnumLayout { A, B(u32), C { x: u8 } }
pub struct Empty;
pub type Alias = (u8, u32);
pub fn sizes() -> (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) {
    (
        std::mem::size_of::<ReprC>() as u64,
        std::mem::size_of::<RustRepr>() as u64,
        std::mem::size_of::<EnumLayout>() as u64,
        std::mem::size_of::<Alias>() as u64,
        std::mem::size_of::<[u16; 7]>() as u64,
        std::mem::size_of::<Vec<u8>>() as u64,
        std::mem::size_of::<&u8>() as u64,
        std::mem::size_of::<String>() as u64,
        std::mem::size_of::<Empty>() as u64,
        std::mem::size_of::<()>() as u64,
    )
}
pub fn fixed<T>(value: T) -> u64 { let _ = value; std::mem::size_of::<ReprC>() as u64 }
pub fn fixed_caller() -> u64 { fixed(7u16) }
pub fn generic<T>() -> u64 { std::mem::size_of::<T>() as u64 }
pub fn generic_caller() -> u64 { generic::<u8>() }
pub fn width_of<T: Copy>() -> usize { std::mem::size_of::<T>() }
pub fn forwarded<U: Copy>() -> usize { width_of::<U>() }
pub fn array_width<U: Copy>() -> usize { std::mem::size_of::<[U; 2]>() }
pub fn borrowed_width<U: Copy>() -> usize { width_of::<&U>() }
pub trait Encoding {
    type Word;
    fn width() -> u32 { std::mem::size_of::<Self::Word>() as u32 }
}
pub struct Byte;
pub struct Wide;
pub struct Marker;
impl Encoding for Byte { type Word = u8; }
impl Encoding for Wide { type Word = ReprC; }
impl Encoding for Marker { type Word = Empty; }
pub fn measure<E: Encoding>() -> usize { core::mem::size_of::<E::Word>() }
pub fn call() -> usize { measure::<Wide>() }
pub fn outer() -> usize { call() }
pub fn default_width() -> u32 { Byte::width() }
pub trait Family { type Item<T>; }
pub fn unresolved<F: Family>() -> usize { std::mem::size_of::<F::Item<u8>>() }
pub trait Collision {
    type Word;
    fn baSizeOf_Word() -> usize { 99 }
}
impl Collision for Byte { type Word = u16; }
pub fn conflict<E: Collision>() -> usize { std::mem::size_of::<E::Word>() }
'''

ORACLE_MAIN = r'''
fn main() {
    let s = sizes();
    println!("sizes {} {} {} {} {} {} {} {} {} {}", s.0, s.1, s.2, s.3, s.4, s.5, s.6, s.7, s.8, s.9);
    assert_eq!(fixed_caller(), s.0);
    println!("generic {}", generic_caller());
    println!("scalar {} {} {} {} {} {}", forwarded::<u8>(), forwarded::<u16>(),
        forwarded::<i32>(), forwarded::<u64>(), forwarded::<f32>(), forwarded::<f64>());
    println!("words {} {} {}", default_width(), outer(), Marker::width());
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, rustup and the pinned nightly")
class SizeOfLayout(unittest.TestCase):
    def test_concrete_layouts_match_rust_and_generic_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sizes.rs"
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
            expected = rows["sizes"].split()
            self.assertEqual(len(expected), 10)
            self.assertEqual(rows["generic"], "1")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["sizes"]["todo"])
            self.assertIsNone(items["generic_caller"]["todo"])
            self.assertEqual(items["generic"]["todo"], "size_of of a generic type")
            self.assertIsNone(items["width_of"]["todo"])
            self.assertIsNone(items["forwarded"]["todo"])
            self.assertIsNotNone(items["borrowed_width"]["todo"])
            for name in ("array_width", "unresolved", "conflict"):
                self.assertEqual(items[name]["todo"], "size_of of a generic type")

            assertions = ["namespace baport", 'test "concrete size_of layouts" {']
            for index, value in enumerate(expected):
                assertions.append(f"    assert sizes().{index} == {value}u64")
            for call in ("fixed<u16>(7u16)", "fixed__u16(7u16)", "fixed_caller()"):
                assertions.append(f"    assert {call} == {expected[0]}u64")
            assertions.append("    assert generic_caller() == 1u64")
            assertions.append("    assert generic__u8() == 1u64")
            for scalar, size in zip(("u8", "u16", "i32", "u64", "f32", "f64"), rows["scalar"].split(), strict=True):
                assertions.append(f"    assert forwarded<{scalar}>() == {size}u64")
            byte, wide, empty = rows["words"].split()
            for word, owner, size in (("u8", "Byte", byte), ("ReprC", "Wide", wide), ("Empty", "Marker", empty)):
                assertions.append(f"    assert measure<{word}, {owner}>() == {size}u64")
                assertions.append(f"    assert width<{word}, {owner}>() == {size}u32")
            for call in ("measure__Wide()", "call()", "outer()"):
                assertions.append(f"    assert {call} == {wide}u64")
            for call in ("width__Byte()", "default_width()"):
                assertions.append(f"    assert {call} == {byte}u32")
            assertions.append("}")
            (port / "sizes_test.blood").write_text("\n".join(assertions) + "\n")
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
            native = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "sizes_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


    def test_real_hdr_set_limits_uses_exact_pixel_size(self):
        if not (IMAGE / "Cargo.toml").is_file():
            self.skipTest("requires pinned image checkout")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = IMAGE / "tests/images/hdr/images/image1.hdr"
            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "hdr_limit_oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.as_posix()}" }}\n'
            )
            rust_oracle = r'''
use image::codecs::hdr::HdrDecoder;
use image::{ImageDecoder, Limits};
use std::io::Cursor;

fn main() {
    let bytes = include_bytes!(r"FIXTURE");
    let mut decoder = HdrDecoder::new(Cursor::new(bytes.as_slice())).unwrap();
    let (width, height) = decoder.prepare_image().unwrap().layout.dimensions();
    println!("dimensions {} {}", width, height);
    for amount in [width as u64 * 4, width as u64 * 4 - 1] {
        let mut limits = Limits::default();
        limits.max_alloc = Some(amount);
        println!("limit {} {}", amount, decoder.set_limits(limits).is_ok());
    }
}
'''.replace('FIXTURE', str(fixture))
            (oracle_dir / "src/main.rs").write_text(rust_oracle)
            oracle = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--manifest-path", str(oracle_dir / "Cargo.toml")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            rows = dict(line.split(maxsplit=1) for line in oracle.stdout.splitlines())
            width, height = map(int, rows["dimensions"].split())
            exact = width * 4
            limit_rows = {
                int(line.split()[1]): line.split()[2]
                for line in oracle.stdout.splitlines() if line.startswith("limit ")
            }
            self.assertEqual(limit_rows[exact], "true")
            self.assertEqual(limit_rows[exact - 1], "false")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(
                item for item in report["functions"]
                if item["rust"] == "<codecs::hdr::decoder::HdrDecoder<R> as io::decoder::ImageDecoder>::set_limits"
            )
            self.assertIsNone(item["todo"])

            def decoder_literal():
                return (
                    "HdrDecoder<[u8]> { r: [], meta: HdrMetadata { "
                    f"width: {width}u32, height: {height}u32, "
                    "orientation: ((1i8, 1i8), (1i8, 1i8)), exposure: .None, "
                    "color_correction: .None, pixel_aspect_ratio: .None, custom_attributes: [] } }"
                )

            def case(amount, expect_ok):
                ok_branch = "()" if expect_ok else "assert false"
                err_branch = "assert false" if expect_ok else "()"
                return (
                    "    let limits = Limits { max_image_width: .None, max_image_height: .None, "
                    f"max_alloc: .Some({amount}u64) }}\n"
                    "    match (try codecs__hdr__decoder__HdrDecoder_R__set_limits<[u8]>(mut dec, move limits)) "
                    f"{{ .Ok(_) => {ok_branch}, .Err(_) => {err_branch} }}"
                )

            test = f'''namespace baport
test "hdr exact scanline allocation succeeds" {{
    let dec = {decoder_literal()}
{case(exact, True)}
}}
test "hdr one-byte-short scanline allocation fails" {{
    let dec = {decoder_literal()}
{case(exact - 1, False)}
}}
'''
            (port / "hdr_limits_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "hdr-check"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "hdr-db"), "test", "--engine", "native", "hdr_limits_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout + native.stderr)
