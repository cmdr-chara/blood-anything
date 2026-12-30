"""Loop break values, including the real Cipolla loop in TheAlgorithms."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/blood-anything/scripts"
ALGORITHMS = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))
CLI = [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc"]

PROBE = r'''
pub fn scalar_break(seed: u64) -> u64 {
    let mut log = 0u64;
    let out = loop {
        log = log * 10 + 1;
        if seed % 2 == 0 {
            break { log = (log * 10 + 2) % 100000; seed % 1000 + 1 };
        }
        log = log * 10 + 3;
        break seed % 1000 + 2;
    };
    out * 100000 + log
}

pub fn vec_break(seed: u64) -> Vec<u64> {
    let mut x = vec![seed % 5];
    let out = loop {
        if seed % 2 == 0 {
            x.push(7);
            break x;
        }
        break vec![seed % 5 + 1, 9];
    };
    out
}

pub fn generic_break<T: Copy>(x: T, y: T, pick: bool) -> T {
    loop {
        if pick { break x; }
        break y;
    }
}

pub fn generic_break_u64(seed: u64) -> u64 {
    generic_break(seed % 5, seed % 5 + 10, seed % 2 == 0)
}

pub fn immediate_label(seed: u64) -> u64 {
    'outer: loop {
        if seed % 2 == 0 { break 'outer 7; }
        break 'outer 9;
    }
}

pub fn nested_inner(seed: u64) -> u64 {
    let outer = loop {
        let inner = loop {
            if seed % 2 == 0 { break 7u64; }
            break 8u64;
        };
        break inner + 1;
    };
    outer
}
'''

NEGATIVE = r'''
pub fn deep_label() -> u64 {
    'outer: loop {
        loop { break 'outer 3u64; }
    }
}
'''

CASES = [
    (1, 43, 42),
    (2, 23, 42),
    (17, 83, 42),
    (392203, 852167, 19260817),
    (404690348, 430183399, 998244353),
    (650927, 852167, 42),
    (0, 43, 42),
]


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


def blood_check(out, db):
    result = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", str(db)],
        cwd=out, capture_output=True, text=True, env=blood_env(), timeout=300,
    )
    if result.returncode != 0:
        raise AssertionError(result.stdout + result.stderr)
    return json.loads(result.stdout)


def blood_test(out, db, filename):
    return subprocess.run(
        ["blood", "test", "--engine", "native", "--db", str(db), filename],
        cwd=out, capture_output=True, text=True, env=blood_env(), timeout=300,
    )


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood/cargo missing")
class LoopBreakValues(unittest.TestCase):
    def test_break_values_verify_and_deep_label_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            out = root / "port"
            source.write_text(PROBE)
            result = subprocess.run(
                [*CLI, source, out, "--verify", "--edges", "--count", "40"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr[-500:])
            report = json.loads((out / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            verified = set(report.get("verified_symbols", []))
            for name in [
                "scalar_break",
                "vec_break",
                "generic_break",
                "generic_break_u64",
                "immediate_label",
                "nested_inner",
            ]:
                self.assertIsNone(items[name].get("todo"), f"{name}: {items[name].get('todo')}")
            for name in ["scalar_break", "generic_break_u64", "immediate_label", "nested_inner"]:
                self.assertIn(name, verified, f"{name} not verified against rust")

            (out / "break_generic_test.blood").write_text('''namespace baport

test "direct generic loop break values" {
    assert generic_break<u64>(3u64, 8u64, true) == 3u64
    assert generic_break<u64>(3u64, 8u64, false) == 8u64
    assert generic_break<i32>(3i32, 8i32, true) == 3i32
    assert generic_break<i32>(3i32, 8i32, false) == 8i32
    assert vec_break(0u64) == [0u64, 7u64]
    assert vec_break(2u64) == [2u64, 7u64]
    assert vec_break(3u64) == [4u64, 9u64]
    assert vec_break(5u64) == [1u64, 9u64]
}
''')
            env = blood_env()
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=out, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "break_generic_test.blood", "--engine", "native", "--db", root / "native-db"],
                cwd=out, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            negative_source = root / "negative.rs"
            negative_out = root / "negative-port"
            negative_source.write_text(NEGATIVE)
            negative = subprocess.run(
                [*CLI, negative_source, negative_out], capture_output=True, text=True,
            )
            self.assertEqual(negative.returncode, 0, negative.stderr[-500:])
            negative_report = json.loads((negative_out / "translation.json").read_text())
            negative_items = {f["name"]: f for f in negative_report["functions"]}
            self.assertIsNotNone(negative_items["deep_label"].get("todo"))

    def test_real_cipolla_matches_rust_for_seeded_inputs(self):
        if not (ALGORITHMS / "Cargo.toml").exists():
            self.skipTest("pinned TheAlgorithms clone missing")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "port"
            translated = subprocess.run(
                [sys.executable, "ba.py", "translate", str(ALGORITHMS / "Cargo.toml"), str(out), "--rustc"],
                cwd=SCRIPTS, capture_output=True, text=True,
                env=dict(os.environ, CARGO_NET_OFFLINE="true"), timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((out / "translation.json").read_text())
            todos = {f["rust"]: f.get("todo") for f in report["functions"]}
            self.assertIsNone(todos["math::quadratic_residue::cipolla"], todos["math::quadratic_residue::cipolla"])

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nthe_algorithms_rust={{ path="{ALGORITHMS.as_posix()}" }}\n'
            )
            lines = ["use the_algorithms_rust::math::cipolla;", "fn main() {"]
            for index, (a, p, seed) in enumerate(CASES):
                lines.append(
                    f'    match cipolla({a}u32, {p}u32, Some({seed}u64)) '
                    '{ Some((x, y)) => println!("case' + str(index) + ' some {} {}", x, y), None => println!("case' + str(index) + ' none") };'
                )
            for index, (a, p) in enumerate([(0, 43), (650927, 852167)]):
                lines.append(
                    f'    match cipolla({a}u32, {p}u32, None) '
                    '{ Some((x, y)) => println!("early' + str(index) + ' some {} {}", x, y), None => println!("early' + str(index) + ' none") };'
                )
            lines.append("}")
            (oracle / "src/main.rs").write_text("\n".join(lines))
            built = subprocess.run(
                ["cargo", "build", "--offline", "--quiet"], cwd=oracle,
                capture_output=True, text=True, env=dict(os.environ, CARGO_NET_OFFLINE="true"), timeout=600,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([oracle / "target/debug/oracle"], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = None if parts[1] == "none" else (int(parts[2]), int(parts[3]))

            assertions = []
            for index, (a, p, seed) in enumerate(CASES):
                expected = rows[f"case{index}"]
                call = f"cipolla({a}u32, {p}u32, Option<u64>.Some({seed}u64))"
                if expected is None:
                    assertions.append(f"        assert {call} == Option<(u32, u32)>.None")
                else:
                    x, y = expected
                    assertions.append(f"        assert {call} == Option<(u32, u32)>.Some(({x}u32, {y}u32))")
            for index, (a, p) in enumerate([(0, 43), (650927, 852167)]):
                expected = rows[f"early{index}"]
                call = f"cipolla({a}u32, {p}u32, Option<u64>.None)"
                if expected is None:
                    assertions.append(f"        assert {call} == Option<(u32, u32)>.None")
                else:
                    x, y = expected
                    assertions.append(f"        assert {call} == Option<(u32, u32)>.Some(({x}u32, {y}u32))")

            (out / "cipolla_test.blood").write_text("""namespace baport

layer FixedClock: BaClock {
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {
        .Ok(BaDuration { secs: 0u64, nanos: 0u32 })
    }
}

test "seeded cipolla matches rust" {
    provide { FixedClock } {
""" + "\n".join(assertions) + """
    }
}
""")
            self.assertEqual(blood_check(out, root / "cipolla-check-db")["diagnostics"], [])
            native = blood_test(out, root / "cipolla-native-db", "cipolla_test.blood")
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
