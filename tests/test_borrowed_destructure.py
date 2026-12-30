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
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGEPROC_ENV = os.environ.get("BA_IMAGEPROC_CHECKOUT")
IMAGEPROC = Path(IMAGEPROC_ENV) if IMAGEPROC_ENV else None


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


PROBE = r'''
#[derive(Copy, Clone)]
pub struct Line { pub a: f64, pub b: f64, pub c: f64 }
pub fn coefficients(line: Result<Line, u8>) -> Result<f64, u8> {
    line.map(|Line { c: bias, a, .. }| a - bias)
}
pub fn mapped_line(ok: bool) -> Result<f64, u8> {
    let line = if ok { Ok(Line { a: 4.0, b: 2.0, c: 7.0 }) } else { Err(11) };
    coefficients(line)
}
impl Line {
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        let Line { a, b, c } = self;
        (a * x + b * y + c).abs() / (a * a + b * b).sqrt()
    }
}
pub fn inverse2(t: &[f64; 4]) -> Option<[f64; 4]> {
    let [a, b, c, d] = t;
    let det = a * d - b * c;
    if det == 0.0 { return None; }
    Some([d / det, -b / det, -c / det, a / det])
}
pub struct Duo<T> { pub x: T, pub y: T }
impl<T: Copy> Duo<T> {
    pub fn first_generic(&self) -> T {
        let Duo { x, y: _ } = self;
        *x
    }
}
pub fn direct_generic() -> u8 {
    Duo { x: 3u8, y: 4u8 }.first_generic()
}
pub fn range_start(r: std::ops::Range<u32>) -> u32 {
    let std::ops::Range { start, .. } = r;
    start
}
pub fn range_end(r: std::ops::Range<u32>) -> u32 {
    let std::ops::Range { end, .. } = r;
    end
}
pub fn range_reuse(r: std::ops::Range<u32>) -> u32 {
    let std::ops::Range { start, .. } = r;
    start + r.end
}
pub fn range_string(r: std::ops::Range<String>) -> usize {
    let std::ops::Range { start, .. } = r;
    start.len()
}
pub fn range_cell(r: std::ops::Range<std::cell::Cell<u8>>) -> u8 {
    let std::ops::Range { start, .. } = r;
    start.get()
}
pub struct RefPair<'a> { pub left: &'a u8, pub right: &'a u8 }
impl<'a> RefPair<'a> {
    pub fn tuple_ref_sum(&self) -> u8 {
        let (left, right) = (self.left, self.right);
        *left + *right
    }
}
pub struct StringPair<'a> { pub left: &'a String, pub right: &'a String }
impl<'a> StringPair<'a> {
    pub fn tuple_ref_len(&self) -> usize {
        let (left, right) = (self.left, self.right);
        left.len() + right.len()
    }
}
pub struct Owned { pub s: String, pub n: u8 }
pub fn owned_field(value: Result<Owned, u8>) -> Result<String, u8> {
    value.map(|Owned { s, .. }| s)
}
impl Owned {
    pub fn shared_noncopy(&self) -> u8 {
        let Owned { s, n } = self;
        s.len() as u8 + *n
    }
}
pub struct Interior { pub cell: std::cell::Cell<u8>, pub n: u8 }
impl Interior {
    pub fn negative_cell(&self) -> u8 {
        let Interior { cell, n } = self;
        cell.get() + *n
    }
}
'''


def blood_f64(value):
    return format(float(value), ".17g") + "f64"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BorrowedDestructure(unittest.TestCase):
    def test_shared_struct_and_array_patterns_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let line = Line { a: 3.0, b: 4.0, c: 5.0 };
    println!("mapped={}", mapped_line(true).unwrap());
    println!("error={}", mapped_line(false).unwrap_err());
    println!("d0={:.17}", line.distance(1.0, 2.0));
    println!("d1={:.17}", Line { a: -2.0, b: 5.0, c: 1.5 }.distance(-0.5, 0.25));
    println!("i0={:?}", inverse2(&[2.0, 1.0, 1.0, 3.0]));
    println!("i1={:?}", inverse2(&[1.0, 2.0, 2.0, 4.0]));
    println!("g0={}", direct_generic());
    println!("r0={}", range_start(2..5));
    println!("r1={}", range_end(2..5));
    println!("r2={}", range_reuse(2..5));
    let left = 3u8;
    let right = 5u8;
    println!("p0={}", RefPair { left: &left, right: &right }.tuple_ref_sum());
    let left_text = String::from("abcd");
    let right_text = String::from("xy");
    println!("p1={}", StringPair { left: &left_text, right: &right_text }.tuple_ref_len());
    println!("o0={}", Owned { s: String::from("abc"), n: 4 }.shared_noncopy());
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            oracle = {}
            for line in run.stdout.splitlines():
                key, value = line.split("=", 1)
                oracle[key] = value.strip()
            self.assertEqual(len(oracle), 13)
            inv = eval(oracle["i0"], {"Some": lambda x: x, "None": None})
            self.assertIsNotNone(inv)
            inv_literals = ", ".join(blood_f64(x) for x in inv)

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["owned_field"]["todo"])
            for name in ["coefficients", "mapped_line"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ["Line_distance", "inverse2", "Duo_T__first_generic", "direct_generic", "range_start", "range_end", "range_reuse", "RefPair__a__tuple_ref_sum", "StringPair__a__tuple_ref_len", "Owned_shared_noncopy"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ["Interior_negative_cell", "range_string", "range_cell"]:
                self.assertEqual(items[name]["todo"], "destructuring binding")

            test = f'''namespace baport

test "shared struct and array destructuring" {{
    assert match (try mapped_line(true)) {{ .Ok(v) => v == {oracle["mapped"]}f64, .Err(_) => false }}
    assert match (try mapped_line(false)) {{ .Ok(_) => false, .Err(e) => e.value == {oracle["error"]}u8 }}
    let line0 = Line {{ a: 3.0f64, b: 4.0f64, c: 5.0f64 }}
    assert Line_distance(line0, 1.0f64, 2.0f64) == {oracle["d0"]}f64
    let line1 = Line {{ a: -2.0f64, b: 5.0f64, c: 1.5f64 }}
    assert Line_distance(line1, -0.5f64, 0.25f64) == {oracle["d1"]}f64
    assert inverse2([2.0f64, 1.0f64, 1.0f64, 3.0f64]) == Option<[f64; 4]>.Some([{inv_literals}])
    assert inverse2([1.0f64, 2.0f64, 2.0f64, 4.0f64]) == Option<[f64; 4]>.None
    let duo = Duo<u8> {{ x: 3, y: 4 }}
    assert Duo_T__first_generic<u8>(duo) == 3
    assert Duo_T__first_generic__u8(duo) == 3
    assert direct_generic() == 3
    assert range_start((2u32, 5u32)) == {oracle["r0"]}u32
    assert range_end((2u32, 5u32)) == {oracle["r1"]}u32
    assert range_reuse((2u32, 5u32)) == {oracle["r2"]}u32
    let pair = RefPair {{ left: 3, right: 5 }}
    assert RefPair__a__tuple_ref_sum(pair) == {oracle["p0"]}u8
    let string_pair = StringPair {{ left: "abcd", right: "xy" }}
    assert StringPair__a__tuple_ref_len(string_pair) == {oracle["p1"]}u64
    let owned = Owned {{ s: "abc", n: 4 }}
    assert Owned_shared_noncopy(owned) == {oracle["o0"]}u8
}}
'''
            (port / "destructure_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "destructure_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    @unittest.skipUnless(
        IMAGEPROC is not None and IMAGEPROC.exists(), "requires BA_IMAGEPROC_CHECKOUT"
    )
    def test_imageproc_projection_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-imageproc"
            patched.mkdir()
            shutil.copytree(IMAGEPROC / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md"]:
                source = IMAGEPROC / name
                if source.exists():
                    shutil.copy(source, patched / name)
            geometry = patched / "src/geometric_transformations.rs"
            geometry.write_text(
                geometry.read_text()
                .replace("    transform: [f32; 9],", "    pub transform: [f32; 9],", 1)
                .replace("    inverse: [f32; 9],", "    pub inverse: [f32; 9],", 1)
            )
            lib = patched / "src/lib.rs"
            lib.write_text(lib.read_text().replace("#![deny(missing_docs)]", "#![allow(missing_docs)]", 1))
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                f'''[package]
name = "imageproc-destructure-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = "{patched.as_posix()}" }}
'''
            )
            matrix = [2.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 1.0]
            (oracle / "src/main.rs").write_text(
                '''use imageproc::geometric_transformations::Projection;
fn main() {
    let p = Projection::from_matrix([2.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 1.0]).unwrap();
    println!("{:?}", p.inverse);
    assert!(Projection::from_matrix([1.0, 2.0, 3.0, 2.0, 4.0, 6.0, 0.0, 0.0, 1.0]).is_none());
}
'''
            )
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            inverse = [part.strip() for part in run.stdout.strip().strip("[]").split(",")]
            self.assertEqual(len(inverse), 9)
            inverse_literals = ", ".join(
                x + ("f32" if any(c in x for c in ".eE") else ".0f32") for x in inverse
            )

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "geometric_transformations__Projection_from_matrix",
                "try_inverse",
                "point__Line_distance_from_point",
                "approximate_polygon_dp",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            matrix_literal = ", ".join(str(x) + "f32" for x in matrix)
            singular_literal = ", ".join(
                str(x) + "f32" for x in [1.0, 2.0, 3.0, 2.0, 4.0, 6.0, 0.0, 0.0, 1.0]
            )
            (port / "imageproc_destructure_test.blood").write_text(
                f'''namespace baport

test "imageproc borrowed matrix destructuring" {{
    let some = geometric_transformations__Projection_from_matrix([{matrix_literal}])
    match some {{
        .Some(p) => {{ assert p.inverse == [{inverse_literals}] }},
        .None => {{ assert false }},
    }}
    match geometric_transformations__Projection_from_matrix([{singular_literal}]) {{
        .Some(p) => {{ assert false }},
        .None => {{}},
    }}
}}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "proc-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "proc-test-db"), "test", "--engine", "native", "imageproc_destructure_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
