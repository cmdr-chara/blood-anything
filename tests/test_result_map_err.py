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
class ResultMapErr(unittest.TestCase):
    def test_error_mapping_once_with_affine_payloads(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub struct Payload(pub Vec<u32>);

fn wrap(error: u32) -> u32 {
    error + 100
}

pub fn function_callback(input: Result<u32, u32>) -> Result<u32, u32> {
    input.map_err(wrap)
}

pub fn map_err_direct<T>(input: Result<T, u32>) -> Result<T, u32> {
    input.map_err(|error| error + 1)
}

pub fn affine_payload(input: Result<Payload, Vec<u32>>) -> Result<Payload, Vec<u32>> {
    input.map_err(|mut error| {
        error.push(9);
        error
    })
}

pub fn borrowed_bytes<'a>(input: Result<u32, &'a [u8]>) -> Result<u32, Vec<u8>> {
    input.map_err(|error| error.to_vec())
}

pub fn root(n: u32) -> u32 {
    let mut calls = 0u32;
    let input: Result<u32, u32> = if n % 2 == 0 {
        Ok(n + 1)
    } else {
        Err(n + 2)
    };
    let mapped = input.map_err(|error| {
        calls += 1;
        error * 10
    });
    let value = match mapped {
        Ok(value) => value,
        Err(error) => error,
    };
    calls * 1000 + value + n
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["function_callback", "map_err_direct", "affine_payload", "root"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["borrowed_bytes"]["todo"], "borrowed Result combinator")

            (port / "map_err_test.blood").write_text("""namespace baport
test "result map err" {
    assert root(0) == 1
    assert root(1) == 1031
    assert root(2) == 5
    assert match (try function_callback(.Ok(3))) { .Ok(v) => v == 3, .Err(_) => false }
    assert match (try function_callback(.Err(3))) { .Ok(_) => false, .Err(e) => e.value == 103 }
    assert match (try map_err_direct<Vec<u32>>(.Ok([1, 2]))) { .Ok(v) => v.len() == 2 && v[1] == 2, .Err(_) => false }
    assert match (try map_err_direct<Vec<u32>>(.Err(4))) { .Ok(_) => false, .Err(e) => e.value == 5 }
    assert match (try affine_payload(.Ok(Payload { field0: [4] }))) { .Ok(p) => p.field0[0] == 4, .Err(_) => false }
    assert match (try affine_payload(.Err([4]))) { .Ok(_) => false, .Err(e) => e.value.len() == 2 && e.value[1] == 9 }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "map_err_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
