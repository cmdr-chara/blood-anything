import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
pub struct Item(pub u32);
impl Clone for Item {
    fn clone(&self) -> Self { Item(self.0 + 1) }
    fn clone_from(&mut self, src: &Self) {
        self.0 += src.0 * 2;
        if src.0 == 99 { panic!("after mutation"); }
    }
}
pub enum Either { Left(Item), Right(Item) }
impl Either {
    pub fn duplicate(&self) -> Either {
        match self {
            Either::Left(s) => Either::Left(s.clone()),
            Either::Right(s) => Either::Right(s.clone()),
        }
    }
    pub fn update(&mut self, source: &Self) {
        match (self, source) {
            (Self::Left(d), Self::Left(s)) => d.clone_from(s),
            (Self::Right(d), Self::Right(s)) => d.clone_from(s),
            (slot, other) => *slot = other.duplicate(),
        }
    }
    pub fn bump(&mut self) {
        match *self {
            Self::Left(ref mut p) => bump_item(p, 2),
            Self::Right(ref mut p) => bump_item(p, 3),
        }
    }
    pub fn bump_escape<'a>(&'a mut self, slot: &mut Option<&'a mut Item>) {
        match *self {
            Self::Left(ref mut p) => no_capture(p, slot),
            Self::Right(ref mut p) => no_capture(p, slot),
        }
    }
}
pub fn bump_item(item: &mut Item, extra: u32) {
    item.0 += 1;
    item.0 += extra;
}
pub fn no_capture<'a>(_item: &'a mut Item, _slot: &mut Option<&'a mut Item>) {}
pub fn run(x: u32, y: u32) -> u32 {
    let mut a = Either::Left(Item(x));
    let b = Either::Left(Item(y));
    a.update(&b);
    match a { Either::Left(i) => i.0, _ => 0 }
}
pub fn relay<T: Clone>(dst: &mut T, src: &T) { dst.clone_from(src) }
pub fn call_relay(dst: &mut Vec<u8>, src: &Vec<u8>) { relay(dst, src); }
pub fn update_vec(dst: &mut Vec<u8>, src: &Vec<u8>, tick: &mut u32) {
    dst.clone_from({ *tick += 1; src });
}
pub fn guarded(dst: &mut Either, src: &Either) {
    match (dst, src) {
        (Either::Left(a), Either::Left(b)) if b.0 != 0 => a.clone_from(b),
        (slot, other) => *slot = other.duplicate(),
    }
}
pub fn escape<'a>(dst: &'a mut Either, src: &Either) -> Option<&'a mut Item> {
    match (dst, src) {
        (Either::Left(a), Either::Left(_)) => Some(a),
        _ => None,
    }
}
pub fn custom(dst: &mut Vec<Item>, src: &Vec<Item>) { dst.clone_from(src); }
pub fn read_alias(dst: &mut Either, src: &Either) {
    match (dst, src) {
        (Either::Left(a), Either::Left(b)) => a.clone_from(b),
        (slot, _other) => *slot = slot.duplicate(),
    }
}
pub enum Dropped { X(Item) }
impl Drop for Dropped { fn drop(&mut self) { panic!() } }
pub fn drop_pair(dst: &mut Dropped, src: &Dropped) {
    match (dst, src) { (Dropped::X(a), Dropped::X(b)) => a.clone_from(b) }
}
"""

ORACLE = """
fn main() {
    assert_eq!(run(3, 4), 11);
    let mut dst = Either::Left(Item(3));
    let src = Either::Right(Item(4));
    dst.update(&src);
    assert!(matches!(dst, Either::Right(Item(5))));
    dst.update(&src);
    assert!(matches!(dst, Either::Right(Item(13))));
    assert!(matches!(src, Either::Right(Item(4))));
    let mut item = Item(3);
    relay(&mut item, &Item(4));
    assert_eq!(item.0, 11);
    let mut number = 3u32;
    relay(&mut number, &7);
    assert_eq!(number, 7);
    let mut v = vec![5];
    let bytes = vec![8, 9];
    relay(&mut v, &bytes);
    assert_eq!(v, bytes);
    call_relay(&mut v, &vec![]);
    assert!(v.is_empty());
    let mut tick = 0;
    update_vec(&mut v, &bytes, &mut tick);
    v[0] = 1;
    assert_eq!((tick, v[1], bytes[0]), (1, 9, 8));
    assert!(std::panic::catch_unwind(|| run(3, 99)).is_err());
    let mut left = Either::Left(Item(3));
    left.bump();
    assert!(matches!(left, Either::Left(Item(6))));
    let mut right = Either::Right(Item(8));
    right.bump();
    assert!(matches!(right, Either::Right(Item(12))));
}
"""

BLOOD = """namespace baport
test "forward into old payload or replace whole destination" {
    assert run(3, 4) == 11
    let dst = Either.Left { field0: Item { field0: 3 } }
    let src = Either.Right { field0: Item { field0: 4 } }
    Either_update(mut dst, src)
    assert match dst { .Right { field0: i } => i.field0 == 5, _ => false }
    Either_update(mut dst, src)
    assert match dst { .Right { field0: i } => i.field0 == 13, _ => false }
    assert match src { .Right { field0: i } => i.field0 == 4, _ => false }
}
test "non-paired enum payload forwarded to function" {
    let left = Either.Left { field0: Item { field0: 3 } }
    Either_bump(mut left)
    assert match left { .Left { field0: item } => item.field0 == 6, _ => false }
    let right = Either.Right { field0: Item { field0: 8 } }
    Either_bump(mut right)
    assert match right { .Right { field0: item } => item.field0 == 12, _ => false }
}
test "generic custom clone_from and specialized vector" {
    let item = Item { field0: 3 }
    relay<Item>(mut item, Item { field0: 4 })
    assert item.field0 == 11
    let number = 3u32
    relay<u32>(mut number, 7)
    assert number == 7
    let v: Vec<u8> = [5]
    let bytes: Vec<u8> = [8, 9]
    relay__std__vec__Vec_u8_(mut v, bytes)
    assert v.len() == 2 && v[0] == 8 && v[1] == 9
    let empty: Vec<u8> = []
    call_relay(mut v, empty)
    assert v.len() == 0
    let tick = 0u32
    update_vec(mut v, bytes, mut tick)
    v[0] = 1
    assert tick == 1 && v[1] == 9 && bytes[0] == 8
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PairedEnumWriteback(unittest.TestCase):
    def test_forwarding_and_whole_replacement(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            source = root / "paired.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
            rust = subprocess.run([binary], check=True, capture_output=True, text=True)
            self.assertIn("after mutation", rust.stderr)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in (
                "Either_update", "Either_bump", "run", "relay", "relay__std__vec__Vec_u8_", "call_relay", "update_vec",
            ):
                self.assertIsNone(todos[name], name)
            for name in ("guarded", "escape", "custom", "read_alias", "drop_pair", "Either_bump_escape"):
                self.assertIsNotNone(todos[name], name)
            (port / "pair_test.blood").write_text(BLOOD)
            (port / "panic_test.blood").write_text("""namespace baport
test "forwarded mutation panics" { let result = run(3, 99) }
""")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port, env=env, text=True,
            )
            self.assertTrue(json.loads(check)["ok"], check)
            for case, passed, failed in (("pair", 3, 0), ("panic", 0, 1)):
                result = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / case, f"{case}_test.blood"],
                    cwd=port, env=env, text=True, capture_output=True,
                )
                log = result.stdout + result.stderr
                self.assertEqual(result.returncode == 0, failed == 0, log)
                if failed:
                    self.assertIn("blood trap: assertion_failed", log)
                self.assertIn(
                    f"listed=0 picked={passed + failed} executed={passed + failed} "
                    f"passed={passed} failed={failed} skipped=0 refused=0", log,
                )
