import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i8)]
pub enum Level { Low = -3, Mid = 5, High = 2 }
impl Level {
    pub fn by_ref(&self) -> i32 { match self { Level::Low => 10, Level::Mid => 20, Level::High => 30 } }
    pub fn by_value(self) -> i32 { match self { Level::Low => 10, Level::Mid => 20, Level::High => 30 } }
    pub fn number(self) -> i32 { self as i32 }
}
pub fn order(o: &core::cmp::Ordering) -> i32 {
    match o {
        core::cmp::Ordering::Less => 1,
        core::cmp::Ordering::Equal => 2,
        core::cmp::Ordering::Greater => 3,
    }
}
pub fn switch(x: i32) -> i32 { match x { -1 => 7, 0 => 8, 5 => 9, _ => 1 } }
pub fn letter(c: char) -> u8 { match c { 'a' => 1, 'é' => 2, _ => 3 } }
fn pick(x: bool) -> i32 { if x { 1 } else { 2 } }
pub fn nested(x: bool, y: i32) -> i32 { pick(x).wrapping_add(y) }
pub fn logic(a: bool, b: bool) -> bool { ((a | b) ^ (a == b)) & b }
pub fn narrow(x: i32) -> u8 { x as u8 }
pub fn extend(x: i8) -> u64 { x as u64 }
pub fn flag(x: bool) -> u32 { x as u32 }
pub fn checked(x: u32) -> Result<u32, bool> { if x > 3 { Ok(x) } else { Err(x == 0) } }
pub fn add(x: u32, y: u32) -> u32 { x + y }
pub fn wide(x: u128, y: u128) -> bool { x < y }
pub fn wide_signed(x: i128, y: i128) -> bool { x <= y }
pub fn wide_constant(x: u128) -> bool { x == 0x123456789abcdef0fedcba9876543210u128 }
pub fn wide_bits_match(x: u128, y: u128, expected: u128) -> bool {
    ((x & 0xffff0000ffff0000ffff0000ffff0000u128) | (y ^ 0xff00ff00ff00ff00ff00ff00ff00ff00u128)) == expected
}
pub fn wide_low(x: u128) -> u64 { x as u64 }
pub fn wide_extend_matches(x: i32, expected: i128) -> bool { (x as i128) == expected }
pub fn wide_roundtrip(x: i64) -> i64 { (x as i128) as i64 }
pub fn wide_shift_matches(x: u128, y: u128, expected: u128) -> bool { (x << (y as u32)) == expected }
pub fn drop_vec(_value: Vec<String>) -> u32 { 7 }
pub struct Guard;
impl Drop for Guard { fn drop(&mut self) {} }
pub fn make_guard_drop() -> u32 {
    let _guard = Guard;
    7
}
'''

APP = r'''
use dep::*;
pub fn by_ref(x: Level) -> i32 { x.by_ref() }
pub fn by_value(x: Level) -> i32 { x.by_value() }
pub fn number(x: Level) -> i32 { x.number() }
pub fn order_of(x: i32) -> i32 { order(&x.cmp(&0)) }
pub fn switched(x: i32) -> i32 { switch(x) }
pub fn letter_of(x: char) -> u8 { letter(x) }
pub fn nested_if(x: bool, y: i32) -> i32 { nested(x, y) }
pub fn logic_of(a: bool, b: bool) -> bool { logic(a, b) }
pub fn narrowed(x: i32) -> u8 { narrow(x) }
pub fn extended(x: i8) -> u64 { extend(x) }
pub fn flagged(x: bool) -> u32 { flag(x) }
pub fn returned(x: u32) -> Result<u32, bool> { checked(x) }
pub fn question(x: u32) -> Result<u32, bool> { let y = checked(x)?; Ok(y - 1) }
pub fn split(p: &mut (i32, (i32, i32))) { let (a, (b, c)) = p; *a = *b; *c += 1; }
pub fn copied<T: Clone>(x: &[T]) -> Vec<T> { x.to_vec() }
pub fn overflowing(x: u32, y: u32) -> u32 { add(x, y) }
pub fn wide_of(x: u128, y: u128) -> bool { wide(x, y) }
pub fn wide_signed_of(x: i128, y: i128) -> bool { wide_signed(x, y) }
pub fn wide_constant_of(x: u128) -> bool { wide_constant(x) }
pub fn wide_bits_match_of(x: u128, y: u128, expected: u128) -> bool { wide_bits_match(x, y, expected) }
pub fn wide_low_of(x: u128) -> u64 { wide_low(x) }
pub fn wide_extend_matches_of(x: i32, expected: i128) -> bool { wide_extend_matches(x, expected) }
pub fn wide_roundtrip_of(x: i64) -> i64 { wide_roundtrip(x) }
pub fn wide_shift_matches_of(x: u128, y: u128, expected: u128) -> bool { wide_shift_matches(x, y, expected) }
pub fn vec_drop_of(value: Vec<String>) -> u32 { drop_vec(value) }
pub fn make_guard_drop_of() -> u32 { make_guard_drop() }
pub fn stored_tuple(x: &mut i32, y: &mut i32) { let t = (x, y); *t.0 += 1; *t.1 += 1; }
pub fn stored_vec(x: &mut Vec<i32>) { let mut v = Vec::new(); v.push(x); v[0].push(1); }
'''

MAIN = r'''
use app::*;
use dep::Level;
fn result(call: &str, value: Result<u32, bool>) {
    match value {
        Ok(v) => println!("    assert (match (try {call}) {{ .Ok(v) => v == {v}, .Err(_) => false }})"),
        Err(e) => println!("    assert (match (try {call}) {{ .Ok(_) => false, .Err(e) => e.value == {e} }})"),
    }
}
fn uarg(x: u128) -> String { format!("({}u64, {}u64)", x as u64, (x >> 64) as u64) }
fn iarg(x: i128) -> String { uarg(x as u128) }
struct Stamp(i32);
impl Clone for Stamp {
    fn clone(&self) -> Self { Self(self.0 + 1) }
}
fn main() {
    println!("namespace baport\ntest \"dependency bodies equal rust\" {{");
    let input = [Stamp(9), Stamp(-1), Stamp(4)];
    println!("    let source: [Stamp; 3] = [Stamp {{ n: 9 }}, Stamp {{ n: -1 }}, Stamp {{ n: 4 }}]");
    println!("    let result = copied<Stamp>(source)");
    for (i, item) in copied(&input).iter().enumerate() {
        println!("    assert result[{i}].n == {}", item.0);
        println!("    assert source[{i}].n == {}", input[i].0);
    }
    for x in [Level::Low, Level::Mid, Level::High] {
        println!("    assert by_ref(Ext_dep__Level.{x:?}) == {}", by_ref(x));
        println!("    assert by_value(Ext_dep__Level.{x:?}) == {}", by_value(x));
        println!("    assert number(Ext_dep__Level.{x:?}) == {}", number(x));
    }
    for x in [-1, 0, 1, 5, 300, i32::MIN, i32::MAX] {
        println!("    assert order_of({x}) == {}", order_of(x));
        println!("    assert switched({x}) == {}", switched(x));
        println!("    assert narrowed({x}) == {}", narrowed(x));
        for b in [true, false] {
            println!("    assert nested_if({b}, {x}) == {}", nested_if(b, x));
        }
    }
    for x in ['a', 'é', 'z'] {
        println!("    assert letter_of({}) == {}", x as u32, letter_of(x));
    }
    for a in [true, false] {
        println!("    assert flagged({a}) == {}", flagged(a));
        for b in [true, false] {
            println!("    assert logic_of({a}, {b}) == {}", logic_of(a, b));
        }
    }
    for x in [i8::MIN, -1, 0, i8::MAX] {
        println!("    assert extended({x}) == {}", extended(x));
    }
    for x in [0, 3, 4, u32::MAX] {
        result(&format!("returned({x})"), returned(x));
        result(&format!("question({x})"), question(x));
    }
    for (x, y) in [(0u32, 0u32), (3, 4), (u32::MAX - 1, 1)] {
        println!("    assert overflowing({x}u32, {y}u32) == {}", overflowing(x, y));
    }
    for (x, y) in [
        (0u128, 1u128),
        (1u128 << 64, 1u128),
        ((1u128 << 64) + 3, (1u128 << 64) + 2),
        (u128::MAX, u128::MAX),
    ] {
        println!("    assert wide_of({}, {}) == {}", uarg(x), uarg(y), wide_of(x, y));
    }
    for (x, y) in [(-1i128, 0i128), (i128::MIN, -1i128), (5, 5), (0, i128::MIN)] {
        println!("    assert wide_signed_of({}, {}) == {}", iarg(x), iarg(y), wide_signed_of(x, y));
    }
    for x in [0u128, 0x123456789abcdef0fedcba9876543210u128, u128::MAX] {
        println!("    assert wide_constant_of({}) == {}", uarg(x), wide_constant_of(x));
        println!("    assert wide_low_of({}) == {}", uarg(x), wide_low_of(x));
    }
    for (x, y) in [(0u128, u128::MAX), (0x123456789abcdef0fedcba9876543210u128, 7u128)] {
        let expected = true;
        println!("    assert wide_bits_match_of({}, {}, {}) == {}", uarg(x), uarg(y), uarg((x & 0xffff0000ffff0000ffff0000ffff0000u128) | (y ^ 0xff00ff00ff00ff00ff00ff00ff00ff00u128)), expected);
        println!("    assert wide_bits_match_of({}, {}, {}) == false", uarg(x), uarg(y), uarg(0));
    }
    for (x, expected) in [(0i32, 0i128), (-1, -1i128), (i32::MIN, i32::MIN as i128), (i32::MAX, i32::MAX as i128)] {
        println!("    assert wide_extend_matches_of({x}, {}) == {}", iarg(expected), wide_extend_matches_of(x, expected));
        println!("    assert wide_extend_matches_of({x}, {}) == false", iarg(expected + 1));
    }
    for x in [0i64, -1, i64::MIN, i64::MAX] {
        println!("    assert wide_roundtrip_of({x}) == {}", wide_roundtrip_of(x));
    }
    let mut p = (1, (2, 3));
    split(&mut p);
    println!("    let p: (i32, (i32, i32)) = (1, (2, 3))\n    split(mut p)\n    assert p == ({}, ({}, {}))", p.0, p.1.0, p.1.1);
    println!("    assert vec_drop_of([]) == {}", vec_drop_of(Vec::new()));
    println!("}}");
}
'''


class DependencyBodies(unittest.TestCase):
    def test_dependency_bodies(self):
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
            self.assertEqual(
                sorted(todos),
                ["make_guard_drop_of", "stored_tuple", "stored_vec", "wide_shift_matches_of"],
            )
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=root / "app", check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            (port / "generic_test.blood").write_text(oracle + """
struct Stamp { n: i32 }
impl BaTrait_std_clone_Clone for Stamp {
    fn clone_op(arg0: Stamp) -> Stamp { Stamp { n: arg0.n + 1 } }
}
""")
            result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
            output = result.stdout + result.stderr
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", output, output[-2000:])


if __name__ == "__main__":
    unittest.main()
