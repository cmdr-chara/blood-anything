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
class TypedPartialLoanTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output):
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(report["parser"], "rustc_driver")
        return report, {f["name"]: f for f in report["functions"]}

    def test_partial_mutable_receiver_copyout_loan(self):
        source = self.root / "partial_loan.rs"
        source.write_text(r'''
pub struct Hidden(String);
impl Drop for Hidden { fn drop(&mut self) {} }
pub struct Builder { visible: u32, hidden: Hidden }
impl Builder {
    pub fn get(&self) -> u32 { self.visible }
    pub fn set(&mut self, value: u32) -> &mut Builder {
        self.visible = value;
        self
    }
    pub fn chain(&mut self, value: u32) -> &mut Builder {
        self.set(value);
        self
    }
}
''')
        port = self.root / "port"
        report, items = self.translate(source, port)
        self.assertIsNone(items["Builder_set"]["todo"])
        self.assertIsNone(items["Builder_chain"]["todo"])
        self.assertEqual(items["Builder_set"]["mut_params"], [0])
        self.assertEqual(items["Builder_chain"]["mut_params"], [0])
        blood = (port / "port.blood").read_text()
        self.assertIn("pub fn Builder_set(mut this: BuilderView, value: u32) -> Vec<BuilderView>", blood)
        self.assertIn("[(this).clone()]", blood)

        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors"],
            cwd=port,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertTrue(json.loads(checked.stdout)["ok"])
        (port / "behavior.blood").write_text('''namespace baport

test "mutable partial receiver writes back and returns a copyout loan" {
    let b = BuilderView { visible: 1 }
    let loan = Builder_set(mut b, 9)
    assert b.visible == 9
    assert loan.len() == 1 && loan[0].visible == 9
}

test "nested mutable forwarder preserves the same projection" {
    let b = BuilderView { visible: 1 }
    let loan = Builder_chain(mut b, 4)
    assert b.visible == 4
    assert loan.len() == 1 && loan[0].visible == 4
}
''')
        db = self.root / "native" / "native.db"
        db.parent.mkdir()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(db)],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=2 passed=2", result.stdout + result.stderr)

    def test_unavailable_hidden_state_stays_blocked_in_copyout_loan(self):
        source = self.root / "partial_hidden.rs"
        source.write_text(r'''
pub struct Hidden(String);
impl Drop for Hidden { fn drop(&mut self) {} }
pub struct Builder { visible: u32, hidden: Hidden }
impl Builder {
    pub fn hidden_then_return(&mut self) -> &mut Builder {
        let _ = &self.hidden;
        self
    }
}
''')
        _, items = self.translate(source, self.root / "port")
        self.assertEqual(
            items["Builder_hidden_then_return"]["todo"],
            "unavailable field Builder.hidden",
        )

    def test_generic_copyout_loan_still_requires_a_projection(self):
        source = self.root / "partial_generic.rs"
        source.write_text(r'''
pub struct Hidden(String);
impl Drop for Hidden { fn drop(&mut self) {} }
pub struct Builder<T> { visible: T, hidden: Hidden }
impl<T: Copy> Builder<T> {
    pub fn set(&mut self, value: T) -> &mut Builder<T> {
        self.visible = value;
        self
    }
}
''')
        _, items = self.translate(source, self.root / "port")
        self.assertEqual(items["Builder_T__set"]["todo"], "mutable loan projection")
