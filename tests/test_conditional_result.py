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
class ConditionalResult(unittest.TestCase):
    def test_fail_channel_scrutinee_evaluates_once(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "results.rs"
            source.write_text(r"""
#[derive(Clone, Copy)]
pub struct ErrCode(pub u32);

pub fn fail_or_value(n: u32, fail: u32) -> Result<u32, ErrCode> {
    if fail != 0 { Err(ErrCode(n + 40)) } else { Ok(n + 1) }
}

pub fn conditional(n: u32) -> u32 {
    let fail = n % 2;
    let mut effects = 0u32;
    if let Ok(value) = {
        effects += 1;
        fail_or_value(n, fail)
    } {
        effects * 100 + value
    } else {
        effects * 100 + 90
    }
}

pub fn positive_error_pattern(n: u32) -> u32 {
    let fail = n % 2;
    if let Err(error) = fail_or_value(n, fail) {
        error.0
    } else {
        7
    }
}

pub fn nested_loop(n: u32) -> u32 {
    let mut left = n % 5;
    let mut count = 0u32;
    while let Ok(Some(())) = fail_or_value(left, 0).map(|v| if v == 1 { None } else { left -= 1; Some(()) }) {
        count += 1;
    }
    count
}

pub fn value_result_condition(n: u32) -> u32 {
    let input = if n % 2 == 0 { Ok::<u32, ErrCode>(n) } else { Err::<u32, ErrCode>(ErrCode(n + 20)) };
    if let Ok(value) = input {
        value + 2
    } else {
        30
    }
}

pub fn wildcard_condition(n: u32) -> u32 {
    let fail = n % 2;
    if let Ok(_) = fail_or_value(n, fail) { 4 } else { 5 }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 160)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "conditional",
                "positive_error_pattern",
                "nested_loop",
                "value_result_condition",
                "wildcard_condition",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertIn('"diagnostics":[]', check.stdout.replace(" ", ""))
            (port / "conditional_test.blood").write_text("""namespace baport
test "conditional result literals" {
    assert conditional(0) == 101
    assert conditional(1) == 190
    assert positive_error_pattern(0) == 7
    assert positive_error_pattern(1) == 41
    assert nested_loop(0) == 0
    assert nested_loop(3) == 3
    assert value_result_condition(0) == 2
    assert value_result_condition(1) == 30
    assert wildcard_condition(0) == 4
    assert wildcard_condition(1) == 5
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "conditional_test.blood"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
