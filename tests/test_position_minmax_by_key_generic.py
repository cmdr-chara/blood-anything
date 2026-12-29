"""Mandatory differential tests for the generic direct position_minmax_by_key: the body is generic over the iterator I and is exercised directly through concrete vec into_iter callers. Fused
direct consumption of the map adapter: the key closure is applied inside the
inlined consumer loop without ever being stored, the enumerate count mutates
through a real machine local, and ties, exhaustion parity, ordering and
two-level callers all agree bitwise with the cargo oracle. Capturing keys
and non-Copy key types refuse soundly and are pinned as negatives.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = '''
use itertools::Itertools;

pub fn gmk_direct<I: Iterator<Item = u64>>(iter: I) -> i64 {
    match iter.position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gmk_concrete(v: Vec<u64>) -> i64 {
    gmk_direct(v.into_iter())
}

pub fn gmk_capture<I: Iterator<Item = u64>>(iter: I, shift: u64) -> i64 {
    match iter.position_minmax_by_key(|x| (x + shift) % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

fn gmk_middle(v: Vec<u64>) -> i64 {
    gmk_concrete(v)
}

pub fn gmk_two_level(v: Vec<u64>) -> i64 {
    gmk_middle(v)
}

fn gmk_seed(len: u32) -> Vec<u64> {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    v
}

pub fn gmk_len(len: u32) -> i64 {
    gmk_concrete(gmk_seed(len))
}


pub fn gmk_two_level_len(len: u32) -> i64 {
    gmk_two_level(gmk_seed(len))
}

pub fn gmk_ties() -> i64 {
    gmk_concrete(vec![105u64, 3, 9, 103, 9, 5, 109, 7])
}

pub fn gmk_u8_direct<I: Iterator<Item = u8>>(iter: I) -> i64 {
    match iter.position_minmax_by_key(|x| x % 7u8) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gmk_u8_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 3u8;
    for _ in 0..len {
        x = x.wrapping_mul(13).wrapping_add(5);
        v.push(x);
    }
    gmk_u8_direct(v.into_iter())
}

pub fn gmk_u16_direct<I: Iterator<Item = u16>>(iter: I) -> i64 {
    match iter.position_minmax_by_key(|x| x % 11u16) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gmk_u16_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 3u16;
    for _ in 0..len {
        x = x.wrapping_mul(97).wrapping_add(23);
        v.push(x);
    }
    gmk_u16_direct(v.into_iter())
}

pub fn gmk_panic_direct<I: Iterator<Item = u64>>(iter: I) -> i64 {
    match iter.position_minmax_by_key(|x| {
        if x == 13 { panic!("key panic") }
        x % 100
    }) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gmk_panic_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    gmk_panic_direct(v.into_iter())
}

pub fn gmk_even_odd(len: u32) -> i64 {
    let mut v = Vec::new();
    for i in 0..len {
        v.push(if i % 2 == 0 { (i as u64) * 3 } else { 500 - i as u64 });
    }
    gmk_concrete(v)
}

pub fn gmk_noncopy_capture(v: Vec<u64>, shift: String) -> i64 {
    match v.into_iter().position_minmax_by_key(|x| (x + shift.len() as u64) % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gmk_noncopy_key() -> i64 {
    let v = vec!["pear", "fig", "apple", "fig", "quince"];
    match v.into_iter().position_minmax_by_key(|s| s.to_string()) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 2, 3, 5, 8] {
        println!("len {} {}", len, fusetest::gmk_len(len));
        println!("tlv {} {}", len, fusetest::gmk_two_level_len(len));
        println!("evo {} {}", len, fusetest::gmk_even_odd(len));
        println!("uuu {} {}", len, fusetest::gmk_u8_len(len));
        println!("u16 {} {}", len, fusetest::gmk_u16_len(len));
    }
    println!("ties 0 {}", fusetest::gmk_ties());
}
'''


def blood_binary():
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    if not pathlib.Path(blood).exists():
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


def toolchain():
    return "nightly-2026-10-01"


class PositionMinmaxByKeyGenericTest(unittest.TestCase):
    def test_fused_consumption_differential(self):
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-pmmk-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        (work / "src" / "bin").mkdir(parents=True)
        checkout = None
        for candidate in (
            pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
            REPO.parent / "clones" / "itertools",
            pathlib.Path.home() / "repos" / "clones" / "itertools",
        ):
            if candidate is not None and (candidate / "Cargo.toml").is_file():
                checkout = candidate
                break
        if checkout is None:
            self.fail("pinned itertools checkout missing: set BA_ITERTOOLS_CHECKOUT")
        itcopy = pathlib.Path(holder.name) / "itertools"
        shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
        (work / "Cargo.toml").write_text(
            '[package]\nname = "fusetest"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[dependencies]\nitertools = { path = "../itertools" }\n\n[workspace]\n'
        )
        (work / "src" / "lib.rs").write_text(LIB)
        (work / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)

        oracle_run = subprocess.run(
            ["rustup", "run", toolchain(), "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=work, capture_output=True, text=True,
        )
        if oracle_run.returncode != 0:
            raise AssertionError(f"oracle build failed: {oracle_run.stderr[-400:]}")
        oracle = {}
        for line in oracle_run.stdout.strip().splitlines():
            prefix, length, value = line.split()
            oracle[(prefix, int(length))] = int(value)
        expected_keys = {
            (prefix, length)
            for prefix in ("len", "tlv", "evo", "uuu", "u16")
            for length in (0, 1, 2, 3, 5, 8)
        } | {("ties", 0)}
        self.assertEqual(set(oracle), expected_keys)
        self.assertEqual(len(oracle), 31)
        # Exhaustion parity and emptiness must be non-vacuous: length zero is
        # NoElements, length one is OneElement, and ties select first-min
        # last-max positions rather than any other consistent rule.
        self.assertEqual(oracle[("len", 0)], -1)
        self.assertTrue(1000 <= oracle[("len", 1)] < 2000)
        self.assertEqual(oracle[("ties", 0)], 1006)

        (work / "src" / "bin" / "oracle.rs").unlink()
        target = pathlib.Path(holder.name) / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(work / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"translation failed: {result.stderr[-400:]}")
        port = (target / "port.blood").read_text()

        self.assertNotIn("TODO gmk_direct", port)
        self.assertNotIn("TODO gmk_concrete", port)
        self.assertNotIn("TODO gmk_len", port)
        self.assertNotIn("TODO gmk_two_level", port)
        self.assertNotIn("TODO gmk_ties", port)
        self.assertNotIn("TODO gmk_even_odd", port)
        self.assertNotIn("TODO gmk_u16_direct", port)
        self.assertNotIn("TODO gmk_u16_len", port)
        # The key closure is applied inside the fused loop, never stored:
        # the modulo of the key appears in the emitted body.
        self.assertIn("% 100u64", port)
        # Capturing keys and non-Copy key types refuse soundly: the closure
        # capture cannot cross the consumption and String keys need rows the
        # witness cannot prove, so both stay honest TODOs rather than
        # emitting wrong code.
        self.assertIn("TODO gmk_noncopy_capture", port)
        self.assertIn("TODO gmk_noncopy_key", port)
        # A key whose body can panic inlines into the generic, but the
        # concrete seed cannot yet re-dispatch the method through the
        # panic-carrying closure: the generic row is present while the
        # concrete caller stays an honest TODO rather than dropping the
        # panic or misordering the effect.
        self.assertIn("pub fn gmk_panic_direct<", port)
        self.assertIn("TODO gmk_panic_len", port)
        self.assertNotIn("TODO gmk_u8_direct", port)
        self.assertNotIn("TODO gmk_u8_len", port)
        # Capture closures cannot cross the fused consumption even when the
        # captured data is Copy: the concrete seed of gmk_capture fails and
        # every capture caller stays an honest TODO rather than executing
        # wrong code. The variant-dependent rows are not pinned by name.

        tests = []
        for (prefix, length), value in sorted(oracle.items()):
            expr = "(0 - 1)" if value == -1 else str(value)
            if prefix == "len":
                tests.append(
                    f'test "len {length}" {{\n    assert gmk_len({length}) == {expr}\n}}'
                )
            elif prefix == "tlv":
                tests.append(
                    f'test "two level {length}" {{\n    assert gmk_two_level_len({length}) == {expr}\n}}'
                )
            elif prefix == "uuu":
                tests.append(
                    f'test "u8 {length}" {{\n    assert gmk_u8_len({length}) == {expr}\n}}'
                )
            elif prefix == "u16":
                tests.append(
                    f'test "u16 {length}" {{\n    assert gmk_u16_len({length}) == {expr}\n}}'
                )
            elif prefix == "evo":
                tests.append(
                    f'test "even odd {length}" {{\n    assert gmk_even_odd({length}) == {expr}\n}}'
                )
            elif prefix == "ties":
                tests.append(
                    f'test "ties" {{\n    assert gmk_ties() == {expr}\n}}'
                )
        self.assertEqual(len(tests), 31)
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests) + "\n")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-500:] + check.stdout[-500:])
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-500:] + native.stdout[-500:])
        summary = native.stdout.strip().splitlines()[-1]
        counters = {
            key: int(re.search(rf"{key}=(\d+)", summary).group(1))
            for key in ("listed", "picked", "executed", "passed", "failed", "skipped", "refused")
        }
        self.assertEqual(
            (counters["listed"], counters["picked"], counters["executed"], counters["passed"],
             counters["failed"], counters["skipped"], counters["refused"]),
            (0, 31, 31, 31, 0, 0, 0), summary)


if __name__ == "__main__":
    unittest.main()
