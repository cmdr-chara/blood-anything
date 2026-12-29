import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
pub fn add_limbs(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let mut carry = 0u64;
    let n = a.len().max(b.len());
    let mut i = 0usize;
    while i < n {
        let x = if i < a.len() { a[i] } else { 0 };
        let y = if i < b.len() { b[i] } else { 0 };
        let (s1, c1) = x.overflowing_add(y);
        let (s2, c2) = s1.overflowing_add(carry);
        out.push(s2);
        carry = (c1 as u64) + (c2 as u64);
        i += 1;
    }
    if carry > 0 { out.push(carry); }
    out
}

pub fn sum_slice(v: &[u64]) -> u64 {
    let mut total = 0u64;
    let mut i = 0usize;
    while i < v.len() {
        total = total.wrapping_add(v[i] * 2);
        i += 1;
    }
    total
}

pub fn strict_add(a: u64, b: u64) -> u64 {
    let mut total = a;
    let mut i = 0u64;
    while i < b {
        total = total + 1;
        i += 1;
    }
    total
}

pub fn at(v: &[u64], i: usize) -> u64 {
    v[i]
}

pub fn scaled(width: u32) -> Option<usize> {
    Some(3usize).and_then(|size| size.checked_mul(width as usize))
}

pub fn mapped(width: u32) -> Option<usize> {
    Some(2usize).map(|size| size * width as usize)
}

pub fn widen(value: u32) -> Option<f64> {
    Some(value as f64)
}

pub fn left(value: u8, bits: i64) -> u8 { value << bits }
pub fn right(value: i32, bits: u8) -> i32 { value >> bits }
'''

APP = r'''
pub fn use_dep(x: u32) -> u64 {
    let a = vec![x as u64, 2, 3];
    let b = vec![4u64, 5];
    let r = dep::add_limbs(&a, &b);
    r[0] + r.len() as u64 + dep::sum_slice(&r)
}
pub fn limbs_sum(a: &[u64], b: &[u64]) -> u64 {
    dep::sum_slice(&dep::add_limbs(a, b))
}
pub fn strict(x: u64, y: u64) -> u64 {
    dep::strict_add(x, y)
}
pub fn element(v: &[u64], i: usize) -> u64 {
    dep::at(v, i)
}
pub fn use_scaled(x: u32) -> u64 {
    match dep::scaled(x) {
        Some(v) => v as u64 + 1,
        None => 0,
    }
}
pub fn use_mapped(x: u32) -> u64 {
    dep::mapped(x).unwrap_or(0) as u64
}
pub fn use_widen(x: u32) -> f64 {
    dep::widen(x).unwrap_or(-1.0)
}
pub fn left(value: u8, bits: i64) -> u8 { dep::left(value, bits) }
pub fn right(value: i32, bits: u8) -> i32 { dep::right(value, bits) }
pub fn ordered() -> u8 {
    let mut n = 1;
    let x = dep::left({ n += 1; n }, { n *= 2; n as i64 });
    x + n
}
'''

MAIN = r'''
fn main() {
    assert!(std::panic::catch_unwind(|| app::left(1, -1)).is_err());
    assert!(std::panic::catch_unwind(|| app::left(1, 256)).is_err());
    println!("test \"mir machine equals rust\" {{");
    for bits in [0, 1, 7] {
        println!("    assert left(193, {bits}) == {}", app::left(193, bits));
    }
    for bits in [0, 1, 7, 31] {
        println!("    assert right(-129, {bits}) == {}", app::right(-129, bits));
    }
    println!("    assert ordered() == {}", app::ordered());
    for x in [0u32, 1, 7, u32::MAX] {
        println!("    assert use_dep({x}u32) == {}", app::use_dep(x));
    }
    let cases: Vec<(Vec<u64>, Vec<u64>)> = vec![
        (vec![], vec![]),
        (vec![u64::MAX], vec![1]),
        (vec![u64::MAX, 3], vec![1, u64::MAX]),
        (vec![1, 2, 3, 4], vec![5, 6]),
        (vec![0, 0, u64::MAX], vec![0, 1, 1]),
    ];
    for (a, b) in &cases {
        let av = a.iter().map(|v| format!("{v}u64")).collect::<Vec<_>>().join(", ");
        let bv = b.iter().map(|v| format!("{v}u64")).collect::<Vec<_>>().join(", ");
        println!("    assert limbs_sum([{av}], [{bv}]) == {}", app::limbs_sum(a, b));
    }
    for (x, y) in [(0u64, 0u64), (3, 5), (u64::MAX - 4, 4)] {
        println!("    assert strict({x}u64, {y}u64) == {}", app::strict(x, y));
    }
    let v = vec![10u64, 20, 30];
    for i in [0usize, 1, 2] {
        println!("    assert element([10u64, 20u64, 30u64], {i}) == {}", app::element(&v, i));
    }
    for x in [0u32, 1, 7, 1000, u32::MAX] {
        println!("    assert use_scaled({x}u32) == {}", app::use_scaled(x));
        println!("    assert use_mapped({x}u32) == {}", app::use_mapped(x));
        println!("    assert use_widen({x}u32) == {:.1}f64", app::use_widen(x));
    }
    println!("}}");
}
'''

PANIC_TESTS = r'''
test "mir machine strict overflow panics" {
    let _ = strict(18446744073709551615u64, 1u64)
}

test "mir machine index out of bounds panics" {
    let _ = element([10u64, 20u64, 30u64], 3)
}

test "negative shift count panics" {
    let _ = left(1, -1)
}

test "shift overflow is checked before narrowing" {
    let _ = left(1, 256)
}
'''


class MirMachine(unittest.TestCase):
    def test_mutable_specialization_keeps_concrete_dispatch(self):
        # Rust distinguishes usize from the unsigned integer of the same
        # width even when both lower to the same Blood type.
        source = r"""
#[cfg(target_pointer_width = "64")] type Word = u64;
#[cfg(target_pointer_width = "32")] type Word = u32;
#[cfg(target_pointer_width = "16")] type Word = u16;
pub trait Step { fn amount(&self) -> u32; }
unsafe extern "C" { fn external_amount() -> u32; }
impl Step for Word { fn amount(&self) -> u32 { 1 } }
impl Step for usize { fn amount(&self) -> u32 { unsafe { external_amount() } } }

pub struct Counter<T> { pub tag: T, pub pos: u32 }
impl<T: Step> Counter<T> {
    pub fn advance(&mut self) { self.pos += self.tag.amount(); }
}
pub fn local_step(c: &mut Counter<Word>) { c.advance(); }
pub fn external_step(c: &mut Counter<usize>) { c.advance(); }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "input.rs"
            rust.write_text(source)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", rust, port],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn local_step(", blood)
            self.assertIn("// TODO external_step ", blood)
            subprocess.run(
                ["blood", "--db", root / "check-db", "check", "--all-errors"],
                cwd=port, check=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )

    def test_mir_machine(self):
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
            blood = (port / "port.blood").read_text()
            todos = [line.split()[2] for line in blood.splitlines() if line.startswith("// TODO")]
            self.assertEqual(todos, [], blood[:2000])
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=root / "app", check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            value_port = port / "port.blood"
            value_port.write_text(blood + oracle)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                ["blood", "--db", root / "check-db", "check", "--all-errors"],
                cwd=port, env=env, check=True,
            )
            result = subprocess.run(
                ["blood", "--db", root / "test-db", "test", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", output, output[-2000:])
            # Panic cases: overflow and out-of-bounds indexing trap in Blood
            # exactly where Rust panics.
            panic_port = root / "panicport"
            panic_port.mkdir()
            (panic_port / "package.blood").write_text((port / "package.blood").read_text())
            (panic_port / "port.blood").write_text(blood + PANIC_TESTS)
            for test in (
                "mir machine strict overflow panics",
                "mir machine index out of bounds panics",
                "negative shift count panics",
                "shift overflow is checked before narrowing",
            ):
                trapped = subprocess.run(
                    ["blood", "--db", root / "panic-db", "test", test, "--engine", "native"],
                    cwd=panic_port, env=env, capture_output=True, text=True,
                )
                self.assertNotEqual(trapped.returncode, 0, test)
                self.assertIn("blood trap:", trapped.stdout + trapped.stderr, test)


if __name__ == "__main__":
    unittest.main()
