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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ResultCombinators(unittest.TestCase):
    def test_projection_and_constructor_map(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "results.rs"
            source.write_text(r"""
trait Seed {
    type Value;
}

struct Unit;
impl Seed for Unit {
    type Value = u32;
}

struct Pair;
impl Seed for Pair {
    type Value = (u32, u32);
}

pub fn wrap<T: Seed>(result: Result<T::Value, u32>) -> Result<Option<T::Value>, u32> {
    result.map(Some)
}

pub fn projection(n: u32) -> u32 {
    match wrap::<Unit>(if n % 2 == 0 { Ok(n) } else { Err(n + 40) }) {
        Ok(Some(value)) => value + 1,
        Ok(None) => 7,
        Err(error) => error,
    }
}

pub fn tuple_projection(n: u32) -> u32 {
    match wrap::<Pair>(Ok((n, n + 2))) {
        Ok(Some((left, right))) => left * 10 + right,
        Ok(None) => 7,
        Err(error) => error,
    }
}

fn wrap_effect(result: Result<u32, u32>, calls: &mut u32) -> Result<Option<u32>, u32> {
    result.map(|value| {
        *calls += 1;
        Some(value + 1)
    })
}

pub fn closure_still_runs_once(n: u32) -> u32 {
    let mut calls = 0;
    let input = if n % 2 == 0 { Ok(n) } else { Err(n) };
    let answer = match wrap_effect(input, &mut calls) {
        Ok(Some(value)) => value,
        Ok(None) => 8,
        Err(error) => error + 20,
    };
    calls * 100 + answer
}

fn wrap_mut<'a>(result: Result<&'a mut u32, u32>) -> Result<Option<&'a mut u32>, u32> {
    result.map(Some)
}

pub fn mutable_payload(n: u32) -> u32 {
    let mut value = n;
    match wrap_mut(Ok(&mut value)) {
        Ok(Some(inner)) => *inner,
        _ => 0,
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 96)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["wrap", "projection", "tuple_projection", "closure_still_runs_once"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertTrue(items["wrap_mut"]["todo"])
            self.assertTrue(items["mutable_payload"]["todo"])

            (port / "results_test.blood").write_text("""namespace baport
test "result constructor literals" {
    assert (try wrap<u32, Unit>(std.Result<u32, u32>.Ok(4u32))).ok() == Option<Option<u32>>.Some(Option<u32>.Some(4u32))
    assert (try wrap<(u32, u32), Pair>(std.Result<(u32, u32), u32>.Ok((2u32, 5u32)))).ok() == Option<Option<(u32, u32)>>.Some(Option<(u32, u32)>.Some((2u32, 5u32)))
    assert closure_still_runs_once(0) == 101
    assert closure_still_runs_once(1) == 21
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "blood-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
