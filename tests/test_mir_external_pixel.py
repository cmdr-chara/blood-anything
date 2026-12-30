import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
use std::ops::Deref;

pub trait Convert<T> {
    fn convert(self) -> T;
}
impl Convert<f32> for i32 {
    fn convert(self) -> f32 { self as f32 }
}

pub trait Pix: Copy {
    type Subpixel: Copy;
    const CHANNELS: u8;
    fn from_slice(slice: &[Self::Subpixel]) -> &Self;
}

pub trait Chan {
    type Subpixel: Copy;
    fn channels(&self) -> &[Self::Subpixel];
}

pub struct Triple<T>(pub [T; 3]);
impl<T: Copy> Chan for Triple<T> {
    type Subpixel = T;
    fn channels(&self) -> &[T] { &self.0 }
}

pub struct Channels<T>(pub [T; 1]);
impl<T> Channels<T> {
    pub fn as_slice(&self) -> &[T] { &self.0 }
}

pub struct Buffer<P, Container> {
    pub width: u32,
    pub height: u32,
    pub data: Container,
    pub marker: core::marker::PhantomData<P>,
}

impl<P: Pix, Container: Deref<Target = [P::Subpixel]>> Buffer<P, Container> {
    fn indices(&self, x: u32, y: u32) -> Option<std::ops::Range<usize>> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let width = self.width as usize;
        let channels = P::CHANNELS as usize;
        let start = (y as usize * width + x as usize) * channels;
        Some(start..start + channels)
    }

    pub fn read(&self, x: u32, y: u32) -> &P {
        match self.indices(x, y) {
            None => panic!(
                "pixel {:?} outside {:?}",
                (x, y),
                (self.width, self.height)
            ),
            Some(range) => P::from_slice(&self.data[range]),
        }
    }
}
'''

APP = r'''
use dep::{Buffer, Chan, Channels, Pix, Triple};
use std::ops::Deref;

pub fn convert_channel(n: i32) -> f32 {
    dep::Convert::convert(n)
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct Band { pub v: u8 }

impl Pix for Band {
    type Subpixel = u8;
    const CHANNELS: u8 = 1;
    fn from_slice(slice: &[u8]) -> &Self {
        assert!(slice.len() == 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }
}

pub fn readgeneric<P: Pix, Container: Deref<Target = [P::Subpixel]>>(
    image: &Buffer<P, Container>,
    x: u32,
    y: u32,
) -> P {
    *image.read(x, y)
}

pub fn concrete(image: &Buffer<Band, Vec<u8>>, x: u32, y: u32) -> u8 {
    readgeneric(image, x, y).v
}

pub fn firstgeneric<T: Copy>(channels: &Channels<T>) -> T {
    channels.as_slice()[0]
}

pub fn firstconcrete(channels: &Channels<u8>) -> u8 {
    firstgeneric(channels)
}

pub fn triplefirst<T: Copy>(triple: &Triple<T>) -> T
where
    Triple<T>: Chan<Subpixel = T>,
{
    triple.channels()[0]
}
'''

MAIN = r'''
use app::{firstgeneric, readgeneric, Band};
use dep::{Buffer, Channels, Triple};
fn main() {
    println!("test \"external mir pixel direct generic literals\" {{");
    for n in [0, -17, 16_777_217, -16_777_219, i32::MAX] {
        println!("    assert convert_channel({n}) == {:.1}f32", app::convert_channel(n));
    }
    let image = Buffer::<Band, Vec<u8>> {
        width: 3,
        height: 2,
        data: vec![5u8, 7, 11, 13, 17, 19],
        marker: core::marker::PhantomData,
    };
    println!("    let img = Ext_dep__Buffer<Band, Vec<u8>> {{ width: 3, height: 2, data: [5u8, 7u8, 11u8, 13u8, 17u8, 19u8], marker: () }}");
    for (x, y) in [(0u32, 0u32), (2, 0), (0, 1), (2, 1)] {
        let direct = readgeneric::<Band, Vec<u8>>(&image, x, y);
        let through = app::concrete(&image, x, y);
        println!("    assert readgeneric<u8, Band, Vec<u8>>(img, {x}, {y}).v == {}u8", direct.v);
        println!("    assert concrete(img, {x}, {y}) == {through}u8");
    }
    let one = Channels([41u8]);
    println!("    let one = Ext_dep__Channels<u8> {{ field0: [41u8] }}");
    let first = firstgeneric::<u8>(&one);
    println!("    assert firstgeneric<u8>(one) == {}u8", first);
    println!("    assert firstconcrete(one) == {}u8", app::firstconcrete(&one));
    let triple = Triple([43u8, 44, 45]);
    println!("    let triple = Ext_dep__Triple<u8> {{ field0: [43u8, 44u8, 45u8] }}");
    let triple_first = app::triplefirst::<u8>(&triple);
    println!("    assert triplefirst<u8>(triple) == {}u8", triple_first);
    println!("}}");
}
'''

NEG_DEP = r"""
use std::sync::atomic::{AtomicUsize, Ordering};

static HITS: AtomicUsize = AtomicUsize::new(0);

pub fn effect_or_value<T: Copy>(flag: bool, value: T) -> T {
    if !flag {
        HITS.fetch_add(1, Ordering::SeqCst);
        panic!("effectful panic payload {:?}", flag);
    }
    value
}

pub fn loop_or_value<T: Copy>(flag: bool, value: T) -> T {
    if flag {
        loop {}
    }
    value
}
"""

NEG_APP = r"""
pub fn effectcall(flag: bool) -> u8 {
    dep::effect_or_value::<u8>(flag, 9)
}

pub fn loopcall(flag: bool) -> u8 {
    dep::loop_or_value::<u8>(flag, 9)
}
"""

POSITIVE_WITNESSES = r'''
impl BaTrait_dep_Pix<u8> for Band {
    fn CHANNELS() -> u8 { 1u8 }
    fn from_slice(data: [u8]) -> Self { Band { v: data[0] } }
}

impl BaTrait_std_clone_Clone for Band { }
'''

PANIC_TESTS = {
    "external mir pixel out of bounds panics": "    let _ = readgeneric<u8, Band, Vec<u8>>(img, 3, 0)\n",
    "external mir pixel arithmetic overflow panics": "    let _ = readgeneric<u8, Band, Vec<u8>>(huge, 4294967295, 4294967295)\n",
}

PANIC_PREFIX = r'''
test "{name}" {{
    let img = Ext_dep__Buffer<Band, Vec<u8>> {{ width: 3, height: 2, data: [5u8, 7u8, 11u8, 13u8, 17u8, 19u8], marker: () }}
    let huge = Ext_dep__Buffer<Band, Vec<u8>> {{ width: 4294967295, height: 4294967295, data: [5u8], marker: () }}
{body}}}

'''


class MirExternalPixel(unittest.TestCase):
    def test_external_fused_multiply_add(self):
        from test_typed import CLI, TOOLCHAIN

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST.format("fma-oracle") +
                '[dependencies]\nnum-traits = "=0.2.19"\n')
            (root / "src/lib.rs").write_text("""
pub fn accum32(a: f32, b: f32, c: f32) -> u32 {
    num_traits::MulAdd::mul_add(a, b, c).to_bits()
}
pub fn accum64(a: f64, b: f64, c: f64) -> u64 {
    num_traits::MulAdd::mul_add(a, b, c).to_bits()
}
""")
            (root / "src/main.rs").write_text("""
use fma_oracle::*;
fn main() {
    let (a,b,c) = (1.0f32 + f32::EPSILON, 1.0f32 - f32::EPSILON, -1.0f32);
    println!("assert accum32({a:?}f32, {b:?}f32, {c:?}f32) == {}u32", accum32(a,b,c));
    let (a,b,c) = (1.0f64 + f64::EPSILON, 1.0f64 - f64::EPSILON, -1.0f64);
    println!("assert accum64({a:?}f64, {b:?}f64, {c:?}f64) == {}u64", accum64(a,b,c));
}
""")
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report["functions"])
            oracle = subprocess.check_output(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True)
            (port / "oracle.blood").write_text('namespace baport\ntest "fused oracle" {\n' + oracle + '}\n')
            result = subprocess.run(["blood", "test", "--engine", "native"], cwd=port, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0", result.stdout + result.stderr)

    def test_external_mir_pixel_read_and_panics(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "app/src/lib.rs").write_text(APP)
            (root / "app/src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "app/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["readgeneric"]["todo"])
            self.assertIsNone(functions["concrete"]["todo"])
            self.assertIsNone(functions["firstgeneric"]["todo"])
            self.assertIsNone(functions["firstconcrete"]["todo"])
            self.assertIsNone(functions["triplefirst"]["todo"])
            self.assertIsNone(functions["convert_channel"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("BaTrait_dep_Pix", blood)
            self.assertIn("impl BaTrait_std_ops_Deref<[u8]> for Vec<u8>", blood)

            driver = ROOT / "skills/blood-anything/rustc/target/debug" / (
                "ba-rustc.exe" if os.name == "nt" else "ba-rustc"
            )
            built = driver.stat().st_mtime_ns
            with (root / "app/src/lib.rs").open("a") as app:
                app.write('\n#[cfg(target_probe)] pub fn flag_seen() -> bool { true }\n')
            for variable, separator in [("RUSTFLAGS", " "), ("CARGO_ENCODED_RUSTFLAGS", "\x1f")]:
                with self.subTest(variable=variable):
                    ub_port = root / variable
                    ub_env = os.environ.copy()
                    ub_env.pop("CARGO_ENCODED_RUSTFLAGS", None)
                    ub_env[variable] = separator.join(["-Zub-checks=yes", "--cfg=target_probe"])
                    subprocess.run(
                        ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                         str(root / "app/Cargo.toml"), str(ub_port), "--rustc"],
                        cwd=ROOT, check=True, capture_output=True, timeout=600, env=ub_env,
                    )
                    ub_report = json.loads((ub_port / "translation.json").read_text())
                    ub_functions = {item["name"]: item for item in ub_report["functions"]}
                    self.assertIsNone(ub_functions["readgeneric"]["todo"])
                    self.assertIsNone(ub_functions["flag_seen"]["todo"])
                    self.assertEqual(driver.stat().st_mtime_ns, built)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=root / "app", check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            positive = blood + POSITIVE_WITNESSES + oracle
            (port / "port.blood").write_text(positive)
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])

            panic_port = root / "panicport"
            panic_port.mkdir()
            (panic_port / "package.blood").write_text((port / "package.blood").read_text())
            for name, body in PANIC_TESTS.items():
                (panic_port / "port.blood").write_text(
                    blood
                    + POSITIVE_WITNESSES
                    + PANIC_PREFIX.format(name=name, body=body)
                )
                trapped = subprocess.run(
                    ["blood", "test", name, "--engine", "native", "--db", str(root / f"panic-db-{len(name)}")],
                    cwd=panic_port, env=env, capture_output=True, text=True, timeout=600,
                )
                self.assertNotEqual(trapped.returncode, 0, name)
                self.assertIn("blood trap:", trapped.stdout + trapped.stderr, name)


    def test_mir_ord_method_keeps_direct_generic_witness(self):
        source = r"""
use std::cmp::min;
pub fn min3<T: Ord>(a: T, b: T, c: T) -> T {
    min(a, min(b, c))
}
"""
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            input_rs = root / "min3.rs"
            input_rs.write_text(source)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(input_rs), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["min3"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("BaTrait_std_cmp_Ord", blood)
            witnesses = r"""
test "mir ord direct generic literals" {
    assert min3<u8>(3u8, 5u8, 4u8) == 3u8
    assert min3<u8>(9u8, 2u8, 7u8) == 2u8
    assert min3<u8>(8u8, 6u8, 1u8) == 1u8
}
"""
            (port / "port.blood").write_text(blood + witnesses)
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "blood-db")],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output, output[-2500:])

    def test_divergence_scan_keeps_effects_and_loops(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(NEG_DEP)
            (root / "app/src/lib.rs").write_text(NEG_APP)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(root / "app/Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(functions["effectcall"]["todo"])
            if functions["loopcall"]["todo"] is None:
                blood = (port / "port.blood").read_text()
                self.assertNotIn("assert false", blood)
                self.assertIn("while baMbb", blood)


if __name__ == "__main__":
    unittest.main()
