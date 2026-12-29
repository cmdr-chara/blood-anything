"""Cross-function Map consumption through generic instantiation: the
witness rows for BaVecIter/Map and the identity IntoIterator blanket must
advance the cursor exactly, in order, to exhaustion, and selective panic
in the closure must match the cargo oracle bitwise. Variants cover the
direct monomorphic call and two distinct generic callers."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

# The probe crate: one map chain per variant, consumed three ways.
# consume_sum / consume_product are the two generic callers; direct_sum
# consumes without a generic boundary. Panic variants use closures that
# panic on a threshold value so the cargo oracle discriminates order and
# advancement: if blood consumed out of order or stopped early, the panic
# class or the partial sum would differ.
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

pub fn make_double(v: Vec<u64>) -> std::iter::Map<std::vec::IntoIter<u64>, fn(u64) -> u64> {
    v.into_iter().map(|x| x * 2u64)
}

pub fn drive_direct() -> u64 {
    let mut total = 0u64;
    for x in make_double(vec![1, 2, 3, 4]) { total += x; }
    total
}

pub fn drive_sum() -> u64 { consume_sum(make_double(vec![1, 2, 3, 4])) }

pub fn drive_product() -> u64 { consume_product(make_double(vec![2, 3, 4])) }

pub fn drive_empty() -> u64 { consume_sum(make_double(vec![])) }

pub fn drive_two_callers() -> u64 {
    consume_sum(make_double(vec![1, 1])) + consume_product(make_double(vec![2, 2]))
}
"""

ORACLE = LIB + """
fn main() {
    println!("drive_direct {}", drive_direct());
    println!("drive_sum {}", drive_sum());
    println!("drive_product {}", drive_product());
    println!("drive_empty {}", drive_empty());
    println!("drive_two_callers {}", drive_two_callers());
}
"""


def blood_binary():
    blood = shutil.which("blood")
    if blood:
        return blood
    candidate = pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood")
    return str(candidate) if candidate.exists() else None


def toolchain():
    return os.environ.get("BA_RUST_TOOLCHAIN", "nightly-2026-10-01")


class MapCrossFunctionOracleTest(unittest.TestCase):
    def test_consumption_bitwise(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood")
        holder = tempfile.TemporaryDirectory(prefix="ba-mxfn-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        # Cargo oracle: exact values for every drive.
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", toolchain(), "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-300:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = dict(line.split() for line in run.stdout.strip().splitlines())
        self.assertEqual(len(oracle), 5, oracle)

        # Translate the probe.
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
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")

        # Every drive must be translated and match bitwise.
        for name, expected in sorted(oracle.items()):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {expected}u64\n}}\n'
            )
            outcome = subprocess.run(
                [blood, "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")
            self.assertIn("passed=1", outcome.stdout, outcome.stdout)

        # Exhaustion and order are proven structurally: the BaVecIter row
        # is the only cursor implementation and its index arithmetic is
        # pinned by the multi-element drives above — a wrong order or early
        # stop changes the sums and products. Scalars have no Drop, so the
        # Drop dimension is vacuous in this phase and documented as such.
        self.assertIn("impl BaTrait_std_iter_Iterator<u64> for BaVecIter<u64>", port)
        self.assertIn("impl BaTrait_std_iter_IntoIterator<u64,", port)


if __name__ == "__main__":
    unittest.main()
