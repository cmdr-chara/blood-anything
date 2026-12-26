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


def translate(root: Path, name: str, source: str) -> Path:
    src = root / f"{name}.rs"
    src.write_text(source)
    port = root / f"{name}-port"
    subprocess.run([*CLI, src, port], check=True)
    return port


def items(port: Path):
    report = json.loads((port / "translation.json").read_text())
    return {item["name"]: item for item in report["functions"]}


ENUM_SOURCE = r'''
#[derive(Clone, Copy)]
pub enum FirstEmpty { A, B(*const u32) }
#[derive(Clone, Copy)]
pub enum LaterEmpty { B(*const u32), A }
pub struct FirstS { hidden: FirstEmpty, pub x: u32 }
pub struct LaterS { hidden: LaterEmpty, pub x: u32 }
pub fn make_first(x: u32) -> FirstS { FirstS { hidden: FirstEmpty::A, x } }
pub fn make_later(x: u32) -> LaterS { LaterS { hidden: LaterEmpty::A, x } }
'''

OBSERVED_ENUM_SOURCE = r'''
#[derive(Clone, Copy)]
pub enum Hidden { B(*const u32), A }
pub struct S { hidden: Hidden, pub x: u32 }
pub fn make_a(x: u32) -> S { S { hidden: Hidden::A, x } }
pub fn observe(s: &S) -> bool { matches!(s.hidden, Hidden::A) }
pub fn useit() -> bool { observe(&make_a(1)) }
'''

COPY_CLONE_SOURCE = r'''
use std::sync::atomic::{AtomicUsize, Ordering};
static CLONES: AtomicUsize = AtomicUsize::new(0);

#[derive(Copy)]
pub struct EvilEffect(pub u32);
impl Clone for EvilEffect {
    fn clone(&self) -> Self {
        CLONES.fetch_add(1, Ordering::SeqCst);
        EvilEffect(self.0)
    }
}
#[derive(Copy)]
pub struct EvilChange(pub u32);
impl Clone for EvilChange {
    fn clone(&self) -> Self { EvilChange(self.0 + 1) }
}
#[derive(Clone)]
pub struct EffectS { pub x: EvilEffect, hidden: Option<*const u32> }
#[derive(Clone)]
pub struct ChangeS { pub x: EvilChange, hidden: Option<*const u32> }
pub fn make_effect(x: u32) -> EffectS { EffectS { x: EvilEffect(x), hidden: None } }
pub fn make_change(x: u32) -> ChangeS { ChangeS { x: EvilChange(x), hidden: None } }
pub fn clone_effect_x(s: &EffectS) -> u32 { s.clone().x.0 }
pub fn clone_change_x(s: &ChangeS) -> u32 { s.clone().x.0 }
'''

COPY_CLONE_ORACLE = COPY_CLONE_SOURCE + r'''
fn main() {
    let effect = make_effect(1);
    assert_eq!(clone_effect_x(&effect), 1);
    assert_eq!(CLONES.load(Ordering::SeqCst), 1);
    let change = make_change(1);
    assert_eq!(clone_change_x(&change), 2);
}
'''

LOAN_SOURCE = r'''
pub struct Owner { pub x: u32, pub child: String }
pub fn whole<'a>(o: &'a mut Owner) -> &'a mut Owner { o.x += 1; o }
pub fn discard_owner(o: &mut Owner) { whole(o); }
pub fn direct_alias_write(o: &mut Owner) { whole(o).x += 2; }
pub fn useit() -> (u32, String) { let mut o = Owner { x: 1, child: "a".into() }; discard_owner(&mut o); (o.x, o.child) }
pub fn useit2() -> u32 { let mut o = Owner { x: 1, child: "a".into() }; direct_alias_write(&mut o); o.x }
pub struct Dropper { pub x: u32 }
impl Drop for Dropper { fn drop(&mut self) { self.x += 1; } }
pub struct DropOwner { pub child: Dropper }
pub fn drop_child<'a>(o: &'a mut DropOwner) -> &'a mut Dropper { o.child.x += 1; &mut o.child }
pub fn discard_drop(o: &mut DropOwner) { drop_child(o); }
'''

LOAN_ORACLE = LOAN_SOURCE + r'''
fn main() {
    assert_eq!(useit(), (2, "a".to_string()));
    assert_eq!(useit2(), 4);
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedPartialConstructorSoundness(unittest.TestCase):
    def check_clean(self, root: Path, port: Path):
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
            cwd=port,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertTrue(json.loads(checked.stdout)["ok"])
        self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

    def test_empty_constructor_rejects_nonzero_and_observed_tags(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = translate(root, "enum_empty", ENUM_SOURCE)
            found = items(port)
            self.assertIsNone(found["make_first"]["todo"])
            self.assertEqual(found["make_later"]["todo"], "construction of omitted partial field")
            self.check_clean(root, port)

            observed = translate(root, "enum_observed", OBSERVED_ENUM_SOURCE)
            found = items(observed)
            self.assertEqual(found["make_a"]["todo"], "construction of summarized partial field")
            self.assertIsNone(found["observe"]["todo"])
            self.assertEqual(found["useit"]["todo"], "blocked by make_a")
            self.check_clean(root, observed)

    def test_copy_manual_clone_with_effects_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(COPY_CLONE_ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = translate(root, "copy_clone", COPY_CLONE_SOURCE)
            found = items(port)
            self.assertIsNone(found["make_effect"]["todo"])
            self.assertIsNone(found["make_change"]["todo"])
            self.assertEqual(found["clone_effect_x"]["todo"], "clone of a type with a handwritten Clone impl")
            self.assertEqual(found["clone_change_x"]["todo"], "clone of a type with a handwritten Clone impl")
            self.check_clean(root, port)

    def test_discarded_loan_drop_glue_and_alias_writes_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(LOAN_ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = translate(root, "loans", LOAN_SOURCE)
            found = items(port)
            for name in ["whole", "discard_owner", "direct_alias_write", "useit", "useit2"]:
                self.assertIsNone(found[name]["todo"], (name, found[name]["todo"]))
            self.assertEqual(found["Dropper_drop"]["todo"], "unsupported item Dropper")
            self.assertEqual(found["drop_child"]["todo"], "unsupported item DropOwner")
            self.assertEqual(found["discard_drop"]["todo"], "unsupported item DropOwner")
            self.check_clean(root, port)

            (port / "behavior.blood").write_text('''namespace baport

test "discarded loan drop glue and alias writes match Rust" {
    assert useit() == (2u32, "a")
    assert useit2() == 4u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
