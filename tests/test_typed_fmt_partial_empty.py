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
use std::fmt;

#[derive(Clone)]
pub struct Rec<'a> {
    pub level: u32,
    args: fmt::Arguments<'a>,
    pub line: Option<u32>,
    hidden: Option<*const u32>,
}

pub struct Bld<'a> { rec: Rec<'a> }

impl<'a> Rec<'a> {
    pub fn new() -> Rec<'a> {
        Rec { level: 3, args: format_args!(""), line: None, hidden: None }
    }
}

impl<'a> Bld<'a> {
    pub fn new() -> Bld<'a> { Bld { rec: Rec::new() } }
    pub fn level(&mut self, x: u32) -> &mut Bld<'a> { self.rec.level = x; self }
    pub fn line(&mut self, x: Option<u32>) -> &mut Bld<'a> { self.rec.line = x; self }
    pub fn build(&self) -> Rec<'a> { self.rec.clone() }
}

pub struct Gen<'a, T> { pub value: T, args: fmt::Arguments<'a> }
impl<'a, T> Gen<'a, T> {
    pub fn new(value: T) -> Gen<'a, T> { Gen { value, args: format_args!("") } }
}
pub fn make_gen<T>(value: T) -> Gen<'static, T> { Gen::new(value) }

pub fn nonempty<'a>() -> Rec<'a> {
    Rec { level: 1, args: format_args!("x"), line: None, hidden: None }
}
pub fn hole<'a>(x: &'a u32) -> u32 {
    let r = Rec { level: 1, args: format_args!("{}", x), line: None, hidden: None };
    r.level
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let mut b = Bld::new();
    b.level(2).line(Some(7));
    let r = b.build();
    assert_eq!(r.level, 2);
    assert_eq!(r.line, Some(7));
    assert_eq!(r.args.to_string(), "");
    assert_eq!(make_gen(5u64).value, 5);
    assert_eq!(hole(&9), 1);
}
'''

MANUAL = SOURCE.replace("#[derive(Clone)]\npub struct Rec", "pub struct Rec") + r'''
impl Clone for Rec<'_> {
    fn clone(&self) -> Self {
        if self.level == u32::MAX {
            std::process::abort();
        }
        Rec { level: self.level, args: format_args!(""), line: self.line, hidden: None }
    }
}
'''
ADVERSARIAL = r'''
use std::fmt;

pub struct Effect(());
impl Clone for Effect {
    fn clone(&self) -> Self {
        if std::hint::black_box(false) {
            std::process::abort();
        }
        Effect(())
    }
}

#[derive(Clone)]
pub struct HiddenRec<'a> {
    pub level: u32,
    hidden: (fmt::Arguments<'a>, Effect, Option<*const u32>),
}
pub struct HiddenBld<'a> { rec: HiddenRec<'a> }
impl<'a> HiddenRec<'a> {
    pub fn new() -> HiddenRec<'a> {
        HiddenRec { level: 1, hidden: (format_args!(""), Effect(()), None) }
    }
}
impl<'a> HiddenBld<'a> {
    pub fn new() -> HiddenBld<'a> { HiddenBld { rec: HiddenRec::new() } }
    pub fn build(&self) -> HiddenRec<'a> { self.rec.clone() }
}

pub fn ctor_effect<'a>() -> u32 {
    let mut n = 0u32;
    let _r = HiddenRec { level: 1, hidden: (format_args!(""), ({ n += 1; Effect })(()), None) };
    n
}
pub fn arg_effect<'a>() -> u32 {
    let mut n = 0u32;
    let _r = HiddenRec { level: 1, hidden: (format_args!(""), Effect({ n += 1; () }), None) };
    n
}

pub struct Fake<'a> {
    pub level: u32,
    args: fmt::Arguments<'a>,
}
pub struct FakeBld<'a> { rec: Fake<'a> }
impl<'a> Fake<'a> {
    pub fn new() -> Fake<'a> { Fake { level: 1, args: format_args!("") } }
}
#[automatically_derived]
impl Clone for Fake<'_> {
    fn clone(&self) -> Self {
        Fake { level: self.level + 1, args: format_args!("") }
    }
}
impl<'a> FakeBld<'a> {
    pub fn new() -> FakeBld<'a> { FakeBld { rec: Fake::new() } }
    pub fn build(&self) -> Fake<'a> { self.rec.clone() }
}

pub fn clone_elsewhere<'a>(x: &HiddenRec<'a>) -> HiddenRec<'a> { x.clone() }
'''

ADVERSARIAL_ORACLE = ADVERSARIAL + r'''
fn main() {
    assert_eq!(ctor_effect(), 1);
    assert_eq!(arg_effect(), 1);
    assert_eq!(Fake::new().clone().level, 2);
}
'''



@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedFmtPartialEmpty(unittest.TestCase):
    def translate(self, root: Path, name: str, source: str) -> Path:
        src = root / f"{name}.rs"
        src.write_text(source)
        port = root / f"{name}-port"
        subprocess.run([*CLI, src, port], check=True)
        return port

    def test_empty_weak_in_returned_view(self):
        source = r'''
#![allow(dead_code)]
use std::rc::{Rc, Weak};
type Link = Weak<Target>;
pub struct Target { pub count: i32 }
pub struct Record {
    pub tag: u32,
    pub link: Weak<Target>,
    pub text: String,
    pub enabled: bool,
}
impl Record {
    pub fn construct(tag: u32) -> Self {
        Self { tag, link: Weak::new(), text: "β\0x".to_string(), enabled: true }
    }
    pub fn link(&self) -> Option<Rc<Target>> {
        self.link.upgrade()
    }
}
pub fn build<T: Copy>(_extra: T, tag: u32) -> Record { Record::construct(tag) }
pub fn inner(tag: u32) -> Record { build(123u8, tag) }
pub fn outer(tag: u32) -> Record { inner(tag) }
pub fn guarded(tag: u32) -> Record {
    let mut x = Record::construct(tag);
    assert!(tag != 99);
    x.enabled = tag > 2;
    x
}
pub fn fallback(tag: u32) -> Record {
    Record { tag, link: Link::default(), text: "β\0x".to_string(), enabled: false }
}
pub fn linked(tag: u32, owner: &Rc<Target>) -> Record {
    Record { tag, link: Rc::downgrade(owner), text: String::new(), enabled:false }
}
pub fn traced(tag: u32) -> Record {
    Record { tag, link: { assert!(tag > 0); Weak::new() }, text: String::new(), enabled:false }
}
pub struct Imitation;
impl Imitation {
    pub fn new() -> Weak<Target> { panic!("called") }
}
pub fn fake() -> Record {
    Record { tag: 1, link: Imitation::new(), text: String::new(), enabled:false }
}
pub fn expired() -> Record {
    let owner = Rc::new(Target { count: 4 });
    linked(2, &owner)
}
pub struct Owned { pub n: u32, pub link: Weak<Target> }
impl Drop for Owned {
    fn drop(&mut self) { assert!(self.n > 0); }
}
pub fn owner(n: u32) -> Owned { Owned { n, link: Weak::new() } }
'''
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "empty_weak", source)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("Record_construct", "Record_link", "build", "inner", "outer", "guarded", "fallback"):
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ("linked", "traced", "fake", "expired", "owner"):
                self.assertTrue(items[name]["todo"], name)
            self.assertTrue(items["Record_link"]["needs"][0].startswith("BaGetWeak"))
            instance, = [f for f in report["instances"] if f["rust"] == "build"]
            self.assertIsNone(instance["todo"])
            package = port / "package.blood"
            package.write_text(package.read_text().replace(
                "\n}", '\n    ffi: Ffi { symbols: ["construct"] }\n}'))
            (port / "bridge.blood").write_text(r'''namespace baport
@export("construct")
pub fn construct(mode: u32, tag: u32) -> u64 {
    let r = if mode == 0u32 { Record_construct(tag) }
        else if mode == 1u32 { build<u8>(move 123u8, tag) }
        else if mode == 2u32 { SPECIALIZED(123u8, tag) }
        else if mode == 3u32 { inner(tag) }
        else if mode == 4u32 { outer(tag) }
        else if mode == 5u32 { guarded(tag) }
        else { fallback(tag) }
    assert r.text == "β\u{0}x"
    r.tag.to_u64() * 2u64 + (if r.enabled { 1u64 } else { 0u64 })
}
'''.replace("SPECIALIZED", instance["name"]))
            subprocess.run(["blood", "build", "baport", "--db", root / "abi.db", "--release",
                            "--emit", "staticlib", "-o", root / "libempty.a"],
                           cwd=port, check=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            host = root / "host.rs"
            host.write_text(source + r'''
#[link(name = "empty", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn construct(mode: u32, tag: u32) -> u64;
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    let target = Rc::new(Target { count: 5 });
    let linked = linked(0, &target);
    for mode in 0..7 {
        for tag in [0, 1, 2, 3, 99, 100, u32::MAX] {
            let expected = std::panic::catch_unwind(|| match mode {
                0 => Record::construct(tag),
                1 | 2 => build(123u8, tag),
                3 => inner(tag),
                4 => outer(tag),
                5 => guarded(tag),
                _ => fallback(tag),
            });
            let code = unsafe { construct(mode, tag) };
            assert_eq!(unsafe { blood_last_trap_code() } != 0, expected.is_err());
            if let Ok(value) = expected {
                assert!(value.link().is_none());
                assert!(Weak::ptr_eq(&value.link, &Weak::new()));
                assert_eq!(value.text.as_bytes(), "β\0x".as_bytes());
                let restored = Record {
                    tag: (code >> 1) as u32,
                    enabled: code & 1 != 0,
                    link: Weak::new(),
                    text: "β\0x".to_owned(),
                };
                assert_eq!(value.tag, restored.tag);
                assert_eq!(value.enabled, restored.enabled);
                assert!(Weak::ptr_eq(&value.link, &restored.link));
                assert!(!Weak::ptr_eq(&restored.link, &linked.link));
            }
            assert_eq!(Rc::weak_count(&target), 1);
            assert!(Rc::ptr_eq(&linked.link().unwrap(), &target));
        }
    }
    drop(target);
    assert!(linked.link().is_none());
    assert!(!Weak::ptr_eq(&linked.link, &Weak::new()));
    assert!(std::panic::catch_unwind(fake).is_err());
    assert!(std::panic::catch_unwind(|| traced(0)).is_err());
    assert!(std::panic::catch_unwind(|| drop(owner(0))).is_err());
    unsafe { blood_thread_leave() };
}
''')
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition", "2024", host, "-L",
                            root, "-o", root / "host"], check=True)
            subprocess.run([root / "host"], check=True)

    def test_empty_format_args_state_and_derived_clone(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = self.translate(root, "partial", SOURCE)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "Rec__a__new",
                "Bld__a__new",
                "Bld__a__level",
                "Bld__a__line",
                "Bld__a__build",
                "Gen__a__T__new",
                "make_gen",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNone(items["nonempty"]["todo"])
            self.assertIsNotNone(items["hole"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            (port / "behavior.blood").write_text('''namespace baport

test "empty format args state and derived clone" {
    let b = Bld__a__new()
    let ignored_level = Bld__a__level(mut b, 2u32)
    let ignored_line = Bld__a__line(mut b, Option<u32>.Some(7u32))
    let r = Bld__a__build(b)
    assert r.level == 2u32
    assert r.line == Option<u32>.Some(7u32)
    let direct_generic = make_gen<u64>(move 5u64)
    assert direct_generic.value == 5u64
    let nonempty_rec = nonempty()
    assert (nonempty_rec.args.literal) == Option<str>.Some("x")
    assert (nonempty_rec.args.text) == "x"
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

    def test_handwritten_clone_is_not_erased(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "manual", MANUAL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["Rec_____clone"]["todo"])
            self.assertIsNotNone(items["Bld__a__build"]["todo"])
            self.assertNotIn("(this.rec).clone()", (port / "port.blood").read_text())
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "manual-check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


    def test_adversarial_clone_and_constructor_effects_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "adversarial-oracle.rs"
            oracle.write_text(ADVERSARIAL_ORACLE)
            binary = root / "adversarial-oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = self.translate(root, "adversarial", ADVERSARIAL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["HiddenRec__a__new"]["todo"])
            self.assertIsNone(items["HiddenBld__a__new"]["todo"])
            self.assertIsNotNone(items["HiddenBld__a__build"]["todo"])
            self.assertIsNotNone(items["clone_elsewhere"]["todo"])
            self.assertIn("construction of omitted partial field", items["ctor_effect"]["todo"])
            self.assertIn("construction of omitted partial field", items["arg_effect"]["todo"])
            self.assertIsNone(items["Fake__a__new"]["todo"])
            self.assertIsNone(items["FakeBld__a__new"]["todo"])
            self.assertIsNotNone(items["FakeBld__a__build"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "adversarial-check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
