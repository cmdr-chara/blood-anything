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
class ResultChannelCombinators(unittest.TestCase):
    def test_map_over_fallible_call_preserves_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""fn make<T>(x: T, fail: bool) -> Result<T, u32> {
    if fail { Err(9) } else { Ok(x) }
}
pub fn channel_identity<T>(x: T, fail: bool) -> Result<T, u32> {
    make(x, fail).map(Into::into)
}
fn tagged_state(state: &mut Vec<u64>, n: u64, fail: bool) -> Result<u64, u32> {
    state.push(1);
    if fail { state.push(2); Err(9) } else { Ok(n) }
}
pub fn channel_effect(state: &mut Vec<u64>, n: u64, fail: bool) -> Result<u64, u32> {
    tagged_state(state, n, fail).map(|x| {
        state.push(3);
        x + 10
    })
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["channel_identity"]["todo"])
            self.assertIsNone(items["channel_effect"]["todo"])

            (port / "direct_test.blood").write_text("""namespace baport

test "map over fallible call" {
    assert match (try channel_identity<u64>(7u64, false)) { .Ok(value) => value == 7, _ => false }
    assert match (try channel_identity<u64>(7u64, true)) { .Err(error) => error.value == 9, _ => false }
    let bad_log: Vec<u64> = []
    assert match (try channel_effect(mut bad_log, 5u64, true)) { .Err(error) => error.value == 9, _ => false }
    assert bad_log.len() == 2
    assert bad_log[0] == 1
    assert bad_log[1] == 2
    let good_log: Vec<u64> = []
    assert match (try channel_effect(mut good_log, 5u64, false)) { .Ok(value) => value == 15, _ => false }
    assert good_log.len() == 2
    assert good_log[0] == 1
    assert good_log[1] == 3
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let mut bad = Vec::new();
    let bad_error = channel_effect(&mut bad, 5, true).unwrap_err();
    let mut good = Vec::new();
    let good_value = channel_effect(&mut good, 5, false).unwrap();
    println!("{} {:?} {} {:?}", bad_error, bad, good_value, good);
    println!("{} {}", channel_identity(7u64, false).unwrap(), channel_identity(7u64, true).unwrap_err());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(output, "9 [1, 2] 15 [1, 3]\n7 9\n")


if __name__ == "__main__":
    unittest.main()
