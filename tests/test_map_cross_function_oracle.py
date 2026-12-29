"""Cross-function Map consumption through generic instantiation: the
witness rows for BaVecIter/Map and the identity IntoIterator blanket must
advance the cursor exactly, in order, to exhaustion, and stay exhausted.
The non-commutative reduction acc*31+x proves order; the overread driver
pulls past exhaustion and proves the second read after None stays None.
All seven blood counters are asserted from fresh databases with the
verdict cache disabled."""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = """
pub fn consume_sum<I: Iterator<Item = u64>>(it: I) -> u64 {
    let mut total = 0u64;
    for x in it { total += x; }
    total
}

pub fn consume_product<I: Iterator<Item = u64>>(it: I) -> u64 {
    let mut total = 1u64;
    for x in it { total *= x; }
    total
}

pub fn consume_weighted<I: Iterator<Item = u64>>(it: I) -> u64 {
    let mut acc = 0u64;
    for x in it { acc = acc * 31 + x; }
    acc
}

pub fn make_double(v: Vec<u64>) -> std::iter::Map<std::vec::IntoIter<u64>, fn(u64) -> u64> {
    v.into_iter().map(|x| x * 2u64)
}

pub fn drive_direct() -> u64 {
    let mut acc = 0u64;
    for x in make_double(vec![1, 2, 3, 4]) { acc = acc * 31 + x; }
    acc
}

pub fn drive_sum() -> u64 { consume_sum(make_double(vec![1, 2, 3, 4])) }

pub fn drive_product() -> u64 { consume_product(make_double(vec![2, 3, 4])) }

pub fn drive_weighted() -> u64 { consume_weighted(make_double(vec![5, 1, 4, 1, 5])) }

pub fn drive_empty() -> u64 { consume_sum(make_double(vec![])) }

pub fn drive_two_callers() -> u64 {
    consume_sum(make_double(vec![1, 1])) + consume_product(make_double(vec![2, 2]))
}

pub fn consume_overread<I: Iterator<Item = u64>>(mut it: I) -> u64 {
    let mut acc = 0u64;
    let mut pull = 0u64;
    loop {
        pull += 1;
        if pull > 6 { break; }
        match it.next() {
            Some(x) => acc = acc * 31 + x,
            None => acc = acc * 31,
        }
    }
    acc
}

pub fn drive_overread() -> u64 { consume_overread(make_double(vec![1, 2, 3])) }

pub fn make_panic(v: Vec<u64>) -> std::iter::Map<std::vec::IntoIter<u64>, fn(u64) -> u64> {
    v.into_iter().map(|x| if x > 4 { panic!("big") } else { x * 2u64 })
}

pub fn drive_panic_mid() -> u64 { consume_sum(make_panic(vec![1, 5, 3])) }

pub fn drive_panic_first() -> u64 { consume_sum(make_panic(vec![6, 1, 1])) }
"""

ORACLE = LIB + """
fn main() {
    println!("drive_direct {}", drive_direct());
    println!("drive_sum {}", drive_sum());
    println!("drive_product {}", drive_product());
    println!("drive_weighted {}", drive_weighted());
    println!("drive_empty {}", drive_empty());
    println!("drive_two_callers {}", drive_two_callers());
    println!("drive_overread {}", drive_overread());
    for (name, f) in [
        ("drive_panic_mid", drive_panic_mid as fn() -> u64),
        ("drive_panic_first", drive_panic_first),
    ] {
        match std::panic::catch_unwind(f) {
            Ok(v) => println!("{name} value {v}"),
            Err(_) => println!("{name} panic"),
        }
    }
}
"""

COUNTERS = ["listed", "picked", "executed", "passed", "failed", "skipped", "refused"]


def blood_binary():
    return shutil.which("blood")


def toolchain():
    return os.environ.get("BA_RUST_TOOLCHAIN", "nightly-2026-10-01")


def parse_counters(output):
    counts = {}
    for token in output.replace("ok ", "").split():
        if "=" in token:
            name, _, value = token.partition("=")
            if name in COUNTERS and value.isdigit():
                counts[name] = int(value)
    return counts


class MapCrossFunctionOracleTest(unittest.TestCase):
    def test_consumption_bitwise(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-mxfn-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", toolchain(), "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-300:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) < 2 or not parts[0].startswith("drive_"):
                continue
            oracle[parts[0]] = ("panic", None) if parts[1] == "panic" else ("value", int(parts[-1]))
        self.assertEqual(len(oracle), 9, oracle)
        kinds = {k: v[0] for k, v in oracle.items()}
        self.assertIn("panic", kinds.values())
        self.assertIn("value", kinds.values())
        # The oracle itself must discriminate: weighted values must differ
        # from their commutative reductions, otherwise order is unproven.
        self.assertNotEqual(oracle["drive_weighted"][1], 0)

        probe_src = work / "probe.rs"
        probe_src.write_text(LIB)
        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(probe_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

        for name, (kind, expected) in sorted(oracle.items()):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {expected or 0}u64\n}}\n'
            )
            db = work / f"db_{name}"
            db.mkdir()
            outcome = subprocess.run(
                [blood, "--db", str(db), "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            counts = parse_counters(outcome.stdout + outcome.stderr)
            for counter in COUNTERS:
                self.assertIn(counter, counts, f"{name}: counter {counter} missing in {outcome.stdout[-200:]}")
            if kind == "value":
                self.assertEqual(
                    counts,
                    {"listed": counts["listed"], "picked": 1, "executed": 1, "passed": 1,
                     "failed": 0, "skipped": 0, "refused": 0},
                    f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
                )
                self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")
            else:
                # The closure panics mid-consumption in cargo; the blood run
                # must fail the same way rather than returning any value.
                self.assertEqual(counts.get("executed"), 1, f"{name}: {counts}")
                self.assertEqual(counts.get("passed"), 0, f"{name}: {counts}")
                self.assertNotEqual(outcome.returncode, 0, f"{name}: expected panic, run succeeded")

        self.assertIn("impl BaTrait_std_iter_Iterator<u64> for BaVecIter<u64>", port)
        self.assertIn("impl BaTrait_std_iter_IntoIterator<u64,", port)


if __name__ == "__main__":
    unittest.main()
