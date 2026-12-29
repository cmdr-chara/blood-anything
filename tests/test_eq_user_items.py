"""Static eq dispatch for concrete user-typed items.

When both item types normalize to concrete types, rustc resolves the cross
equality to a unique impl. If that impl is local and its eq lowers to a
pure two-argument value function, the machine dispatches statically: each
polled item is consumed exactly once by the comparison, so passing values
preserves move semantics and the pure body has no effects to order.

Pins:
- the user semantics must be the dispatched one: the modular Key equality
  treats Key(1) and Key(257) as equal, primitive equality does not — the
  wrap drive is bitwise with the cargo oracle only if the user impl runs.
- cross-type equality (Key against u64) dispatches to the cross impl.
- a panicking eq lowers to an assert in the same sequence position, so
  calm inputs stay bitwise and firing inputs fail the probe exactly.
- items of std types resolve to non-local impls: no exact static dispatch
  exists and the drive stays an honest refusal.
"""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = r"""
#[derive(Clone, Copy)]
pub struct Key(pub u64);

// Modular equality on purpose: Key(1) equals Key(257) here but not under
// primitive equality, so a wrong dispatch is observable.
impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        self.0 % 256 == other.0 % 256
    }
}

// Cross-type equality against a primitive.
impl PartialEq<u64> for Key {
    fn eq(&self, other: &u64) -> bool {
        self.0 % 256 == other % 256
    }
}

// An eq body that can panic: the machine cannot order the fail channel.
#[derive(Clone, Copy)]
pub struct PanicKey(pub u64);
impl PartialEq for PanicKey {
    fn eq(&self, other: &PanicKey) -> bool {
        if self.0 == 999 {
            panic!("panic eq invoked")
        }
        self.0 == other.0
    }
}

// Non-Copy user type: the machine owns each polled item and consumes it
// exactly once in the comparison, matching the Rust drop-after-compare
// lifecycle even without Copy.
#[derive(Clone)]
pub struct Heavy(Vec<u64>);
impl PartialEq for Heavy {
    fn eq(&self, other: &Heavy) -> bool {
        self.0.len() == other.0.len()
    }
}
pub struct HeavyIt {
    data: Vec<Heavy>,
    pos: usize,
}
impl HeavyIt {
    pub fn new(data: Vec<Heavy>) -> Self { HeavyIt { data, pos: 0 } }
}
impl Iterator for HeavyIt {
    type Item = Heavy;
    fn next(&mut self) -> Option<Heavy> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos].clone();
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}
pub fn heavy_equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = Heavy>,
    J: IntoIterator<Item = Heavy>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}
pub fn drive_heavy() -> u64 {
    if heavy_equal(HeavyIt::new(vec![Heavy(vec![1, 2])]), HeavyIt::new(vec![Heavy(vec![9, 8])])) { 100 } else { 23 }
}

// Derived equality is the common case in real code: the generated impl is
// local to the crate, so the same static dispatch applies.
#[derive(Clone, Copy, PartialEq)]
pub struct Flat {
    a: u64,
    b: u64,
}
pub struct FlatIt {
    data: Vec<Flat>,
    pos: usize,
}
impl FlatIt {
    pub fn new(data: Vec<Flat>) -> Self { FlatIt { data, pos: 0 } }
}
impl Iterator for FlatIt {
    type Item = Flat;
    fn next(&mut self) -> Option<Flat> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}
pub fn flat_equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = Flat>,
    J: IntoIterator<Item = Flat>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}
pub fn drive_flat_equal() -> u64 {
    if flat_equal(FlatIt::new(vec![Flat { a: 1, b: 2 }]), FlatIt::new(vec![Flat { a: 1, b: 2 }])) { 100 } else { 25 }
}
pub fn drive_flat_divergent() -> u64 {
    if flat_equal(FlatIt::new(vec![Flat { a: 1, b: 2 }]), FlatIt::new(vec![Flat { a: 1, b: 3 }])) { 100 } else { 27 }
}

pub struct KeyIt {
    data: Vec<Key>,
    pos: usize,
}
impl KeyIt {
    pub fn new(data: Vec<Key>) -> Self { KeyIt { data, pos: 0 } }
}
impl Iterator for KeyIt {
    type Item = Key;
    fn next(&mut self) -> Option<Key> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub struct NumIt {
    data: Vec<u64>,
    pos: usize,
}
impl NumIt {
    pub fn new(data: Vec<u64>) -> Self { NumIt { data, pos: 0 } }
}
impl Iterator for NumIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub struct PanicIt {
    data: Vec<PanicKey>,
    pos: usize,
}
impl PanicIt {
    pub fn new(data: Vec<PanicKey>) -> Self { PanicIt { data, pos: 0 } }
}
impl Iterator for PanicIt {
    type Item = PanicKey;
    fn next(&mut self) -> Option<PanicKey> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub fn key_equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = Key>,
    J: IntoIterator<Item = Key>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

pub fn key_cross<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = Key>,
    J: IntoIterator<Item = u64>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

pub fn panic_equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = PanicKey>,
    J: IntoIterator<Item = PanicKey>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}

pub fn drive_user_equal() -> u64 {
    if key_equal(KeyIt::new(vec![Key(1), Key(2)]), KeyIt::new(vec![Key(1), Key(2)])) { 100 } else { 7 }
}

pub fn drive_user_divergent() -> u64 {
    if key_equal(KeyIt::new(vec![Key(1)]), KeyIt::new(vec![Key(2)])) { 100 } else { 9 }
}

// Discriminating drive: Key(1) equals Key(257) only under the user impl.
pub fn drive_user_wrap() -> u64 {
    if key_equal(KeyIt::new(vec![Key(1)]), KeyIt::new(vec![Key(257)])) { 100 } else { 11 }
}

// Cross-type: Key(258) equals 2u64 only under the user impl.
pub fn drive_user_cross() -> u64 {
    if key_cross(KeyIt::new(vec![Key(258)]), NumIt::new(vec![2])) { 100 } else { 13 }
}

fn middle_layer(a: Vec<Key>, b: Vec<Key>) -> bool {
    key_equal(KeyIt::new(a), KeyIt::new(b))
}
pub fn drive_two_level() -> u64 {
    if middle_layer(vec![Key(3)], vec![Key(259)]) { 100 } else { 15 }
}

// The panic-carrying eq is exact on inputs that never fire: the panic
// lowers to an assert in the same sequence position as the Rust panic.
pub fn drive_panic_calm() -> u64 {
    if panic_equal(PanicIt::new(vec![PanicKey(1)]), PanicIt::new(vec![PanicKey(1)])) { 100 } else { 17 }
}

// Input that fires the panic in the comparison itself.
pub fn drive_panic_fire() -> u64 {
    if panic_equal(PanicIt::new(vec![PanicKey(999)]), PanicIt::new(vec![PanicKey(999)])) { 100 } else { 19 }
}

// Items of a std type: the Vec equality impl is not local, so no exact
// static dispatch exists and this drive must stay refused.
pub struct VecIt {
    data: Vec<Vec<u64>>,
    pos: usize,
}
impl VecIt {
    pub fn new(data: Vec<Vec<u64>>) -> Self { VecIt { data, pos: 0 } }
}
impl Iterator for VecIt {
    type Item = Vec<u64>;
    fn next(&mut self) -> Option<Vec<u64>> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos].clone();
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}
pub fn vec_equal<I, J>(a: I, b: J) -> bool
where
    I: IntoIterator<Item = Vec<u64>>,
    J: IntoIterator<Item = Vec<u64>>,
    I::Item: PartialEq<J::Item>,
{
    a.into_iter().eq(b)
}
pub fn drive_vec_items() -> u64 {
    if vec_equal(VecIt::new(vec![vec![1]]), VecIt::new(vec![vec![1]])) { 100 } else { 21 }
}
"""

ORACLE = LIB + r"""
fn main() {
    println!("drive_user_equal value {}", drive_user_equal());
    println!("drive_user_divergent value {}", drive_user_divergent());
    println!("drive_user_wrap value {}", drive_user_wrap());
    println!("drive_user_cross value {}", drive_user_cross());
    println!("drive_two_level value {}", drive_two_level());
    println!("drive_panic_calm value {}", drive_panic_calm());
    println!("drive_heavy value {}", drive_heavy());
    println!("drive_flat_equal value {}", drive_flat_equal());
    println!("drive_flat_divergent value {}", drive_flat_divergent());
}
"""

COUNTERS = ["listed", "picked", "executed", "passed", "failed", "skipped", "refused"]


def parse_counters(output):
    counts = {}
    for token in output.replace("ok ", "").split():
        if "=" in token:
            name, _, value = token.partition("=")
            if name in COUNTERS and value.isdigit():
                counts[name] = int(value)
    return counts


class EqUserItemsTest(unittest.TestCase):
    def test_static_user_dispatch(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-equser-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        lib_src = work / "lib.rs"
        lib_src.write_text(LIB)
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-400:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] == "value":
                oracle[parts[0]] = int(parts[2])
        # The drives must discriminate: wrap/cross are true only under the
        # user semantics, divergent is false.
        self.assertEqual(oracle.get("drive_user_equal"), 100, oracle)
        self.assertEqual(oracle.get("drive_user_divergent"), 9, oracle)
        self.assertEqual(oracle.get("drive_user_wrap"), 100, oracle)
        self.assertEqual(oracle.get("drive_user_cross"), 100, oracle)
        self.assertEqual(oracle.get("drive_two_level"), 100, oracle)
        self.assertEqual(oracle.get("drive_panic_calm"), 100, oracle)
        self.assertEqual(oracle.get("drive_heavy"), 100, oracle)
        self.assertEqual(oracle.get("drive_flat_equal"), 100, oracle)
        self.assertEqual(oracle.get("drive_flat_divergent"), 27, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # Negative pin: std-typed items resolve to a non-local impl, so no
        # exact static dispatch exists and the drive stays refused.
        self.assertIn("TODO drive_vec_items", port, "non-local eq impl must stay refused")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "--db", str(work / "checkdb"), "port.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-400:] + check.stdout[-400:])

        for name, expected in sorted(oracle.items()):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {expected}u64\n}}\n'
            )
            db = work / f"db_{name}"
            db.mkdir()
            outcome = subprocess.run(
                [blood, "--db", str(db), "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            counts = parse_counters(outcome.stdout + outcome.stderr)
            self.assertEqual(
                counts,
                {"listed": counts.get("listed", 0), "picked": 1, "executed": 1, "passed": 1,
                 "failed": 0, "skipped": 0, "refused": 0},
                f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")

        # Panic exactness: drive_panic_fire panics in the Rust oracle and
        # the blood probe must fail at the same point rather than pass.
        self.assertNotIn("TODO drive_panic_fire", port, "drive_panic_fire stayed TODO")
        panic_probe = target / "probe_panic_fire.blood"
        panic_probe.write_text(
            'test "probe panic fire" {\n    assert baport.drive_panic_fire() == 100u64\n}\n'
        )
        pdb = work / "db_panic_fire"
        pdb.mkdir()
        outcome = subprocess.run(
            [blood, "--db", str(pdb), "test", "--engine", "native", panic_probe.name],
            capture_output=True, text=True, cwd=target, env=env,
        )
        counts = parse_counters(outcome.stdout + outcome.stderr)
        self.assertEqual(counts.get("executed"), 1, counts)
        self.assertEqual(counts.get("failed"), 1, counts)
        self.assertEqual(counts.get("passed", 0), 0, counts)


if __name__ == "__main__":
    unittest.main()
