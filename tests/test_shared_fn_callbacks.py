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


SOURCE = r'''
pub struct Font {
    pub sdf: bool,
    pub height: u32,
}
impl Font {
    pub fn is_sdf(&self) -> bool { self.sdf }
    pub fn flag(&self) -> Option<u32> {
        if self.sdf { Some(self.height) } else { None }
    }
    pub fn height_ref(&self) -> &u32 { &self.height }
}
pub fn has_sdf(x: Option<&Font>) -> bool {
    x.is_some_and(Font::is_sdf)
}
pub fn flag(x: Option<&Font>) -> Option<u32> {
    x.and_then(Font::flag)
}
pub fn escape(x: Option<&Font>) -> Option<&u32> {
    x.map(Font::height_ref)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let sdf = Font { sdf: true, height: 21 };
    let plain = Font { sdf: false, height: 13 };
    assert!(has_sdf(Some(&sdf)));
    assert!(!has_sdf(Some(&plain)));
    assert!(!has_sdf(None));
    assert_eq!(flag(Some(&sdf)), Some(21));
    assert_eq!(flag(Some(&plain)), None);
    assert_eq!(flag(None), None);
    assert_eq!(escape(Some(&plain)), Some(&13));
}
'''

TEST = '''namespace baport
test "shared function callbacks" {
    assert has_sdf(Option<Font>.Some(Font { sdf: true, height: 21u32 }))
    assert !has_sdf(Option<Font>.Some(Font { sdf: false, height: 13u32 }))
    assert !has_sdf(Option<Font>.None)
    assert match flag(Option<Font>.Some(Font { sdf: true, height: 21u32 })) { .Some(v) => v == 21u32, .None => false }
    assert match flag(Option<Font>.Some(Font { sdf: false, height: 13u32 })) { .Some(_) => false, .None => true }
    assert match flag(Option<Font>.None) { .Some(_) => false, .None => true }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedFnCallbacks(unittest.TestCase):
    def test_shared_inputs_and_borrowed_output_guard(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["has_sdf"]["todo"])
            self.assertIsNone(items["flag"]["todo"])
            self.assertEqual(items["escape"]["todo"], "unsupported function callback")

            (port / "shared_fn_callbacks_test.blood").write_text(TEST)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "shared_fn_callbacks_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
