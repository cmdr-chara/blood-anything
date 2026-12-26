import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)

DEP = r'''
#[derive(Clone, Copy)]
pub struct SmallIndex(u32);
impl SmallIndex {
    pub const fn new_unchecked(index: usize) -> SmallIndex {
        SmallIndex(index as u32)
    }
    pub fn as_usize(&self) -> usize {
        self.0 as usize
    }
}
impl core::ops::Index<SmallIndex> for [bool] {
    type Output = bool;
    fn index(&self, index: SmallIndex) -> &bool {
        &self[index.as_usize()]
    }
}

pub struct PatternSet {
    len: usize,
    which: Box<[bool]>,
}
impl PatternSet {
    pub fn new(flags: Vec<bool>) -> PatternSet {
        PatternSet { len: 0, which: flags.into_boxed_slice() }
    }
    pub fn insert(&mut self, index: usize) {
        if !self.which[index] {
            self.len += 1;
            self.which[index] = true;
        }
    }
    #[inline(never)]
    pub fn bit(&self, at: usize) -> bool { self.which[at] }
    pub fn discard(&self, at: usize) -> bool {
        let _ = self.bit(at);
        true
    }
    pub fn capacity(&self) -> usize {
        self.which.len()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_full(&self) -> bool {
        self.len() == self.capacity()
    }
    pub fn contains(&self, index: SmallIndex) -> bool {
        index.as_usize() < self.capacity() && self.which[index]
    }
}

pub struct Group {
    pub ranges: Vec<(usize, usize)>,
}
pub struct CaptureState {
    pub group: std::sync::Arc<Group>,
    pub slots: Vec<Option<usize>>,
}
impl CaptureState {
    pub fn group_len(&self, pid: usize) -> Option<usize> {
        let (start, end) = self.group.ranges.get(pid)?;
        if end < start {
            return None;
        }
        Some(1 + ((end - start) / 2))
    }
    pub fn slot_pair(&self, index: usize) -> Option<(usize, usize)> {
        let slot_start = index.checked_mul(2)?;
        let start = self.slots.get(slot_start).copied()??;
        let end = self.slots.get(slot_start.checked_add(1)?).copied()??;
        Some((start, end))
    }
    pub fn mapped(start: Option<usize>) -> Option<(usize, usize)> {
        start.map(|start| (start, start + 1))
    }
    pub fn map_or_group_start(&self, pid: Option<usize>) -> usize {
        let start = pid.map_or(99, |pid| self.group.ranges[pid].0);
        start + self.slots.len()
    }
}

pub struct PropI {
    pub static_len: Option<usize>,
}
pub struct Prop(Box<PropI>);
impl Prop {
    pub fn new(static_len: Option<usize>) -> Prop {
        Prop(Box::new(PropI { static_len }))
    }
    pub fn static_len(&self) -> Option<usize> {
        self.0.static_len.map(|len| len.saturating_add(1))
    }
    pub fn as_ptr_probe(&self) -> usize {
        Box::as_ptr(&self.0) as usize
    }
    pub fn addr_probe(&self) -> usize {
        Box::as_ptr(&self.0).addr()
    }
    pub fn distinct_probe(&self, other: &Prop) -> bool {
        Box::as_ptr(&self.0) == Box::as_ptr(&other.0)
    }
    pub fn alias_probe(&self) -> bool {
        let first = Box::as_ptr(&self.0);
        let second = Box::as_ptr(&self.0);
        first == second
    }
}

pub struct Config {
    pub utf8: bool,
}
pub struct InfoI {
    pub config: Config,
    pub props: Vec<Prop>,
    pub props_union: Prop,
}
pub struct Info(std::sync::Arc<InfoI>);
impl Info {
    fn props(&self) -> &[Prop] {
        &self.0.props
    }
    pub fn pattern_len(&self) -> usize {
        self.props().len()
    }
    pub fn static_len(&self) -> Option<usize> {
        self.0.props_union.static_len()
    }
}

pub struct MetaI {
    pub info: Info,
}
pub trait Opaque {}
pub struct Meta {
    imp: std::sync::Arc<MetaI>,
    opaque: std::sync::Arc<dyn Opaque>,
}
impl Meta {
    pub fn make(props: Vec<Prop>) -> Meta {
        Meta::make_with_union(props, None)
    }
    pub fn make_with_union(props: Vec<Prop>, union_static: Option<usize>) -> Meta {
        struct Token;
        impl Opaque for Token {}
        let info = Info(std::sync::Arc::new(InfoI {
            config: Config { utf8: true },
            props_union: Prop::new(union_static),
            props,
        }));
        Meta {
            imp: std::sync::Arc::new(MetaI { info }),
            opaque: std::sync::Arc::new(Token),
        }
    }
    pub fn pattern_len(&self) -> usize {
        self.imp.info.pattern_len()
    }
    pub fn static_len(&self) -> Option<usize> {
        self.imp.info.static_len()
    }
    pub fn opaque_count(&self) -> usize {
        std::sync::Arc::strong_count(&self.opaque)
    }
}

pub struct DropCell(String);
impl Drop for DropCell {
    fn drop(&mut self) {}
}
pub struct DropBox {
    payload: Box<DropCell>,
}
impl DropBox {
    pub fn erase_is_unsound(&self) -> bool {
        true
    }
}
'''

APP = r'''
use depbox::{CaptureState, DropBox, Meta, PatternSet, Prop, SmallIndex};

pub fn capacity_probe(set: &PatternSet) -> usize {
    set.capacity()
}

pub fn full_probe(set: &PatternSet) -> bool {
    set.is_full()
}

pub fn contains_probe(set: &PatternSet, at: usize) -> bool {
    set.contains(SmallIndex::new_unchecked(at))
}

pub fn discard_probe(set: &PatternSet, at: usize) -> bool {
    set.discard(at)
}

pub fn capture_group_len(state: &CaptureState, pid: usize) -> Option<usize> {
    state.group_len(pid)
}

pub fn capture_slot_pair(state: &CaptureState, index: usize) -> Option<(usize, usize)> {
    state.slot_pair(index)
}

pub fn capture_mapped(start: Option<usize>) -> Option<(usize, usize)> {
    CaptureState::mapped(start)
}

pub fn capture_map_or_group_start(state: &CaptureState, pid: Option<usize>) -> usize {
    state.map_or_group_start(pid)
}

pub struct Set {
    meta: Meta,
    patterns: Vec<String>,
}
impl Set {
    pub fn new_for_test() -> Set {
        Set {
            meta: Meta::make(vec![Prop::new(None), Prop::new(Some(3))]),
            patterns: vec![],
        }
    }
    pub fn len(&self) -> usize {
        self.meta.pattern_len()
    }
    pub fn is_empty(&self) -> bool {
        self.meta.pattern_len() == 0
    }
    pub fn static_len(&self) -> Option<usize> {
        self.meta.static_len()
    }
}

pub fn meta_len_probe(set: &Set) -> usize {
    set.len()
}

pub fn meta_empty_probe(set: &Set) -> bool {
    set.is_empty()
}

pub fn meta_static_probe(set: &Set) -> Option<usize> {
    set.static_len()
}

pub fn meta_opaque_probe(set: &Set) -> usize {
    set.meta.opaque_count()
}

pub fn drop_probe(set: &DropBox) -> bool {
    set.erase_is_unsound()
}

pub fn box_as_ptr_probe(prop: &Prop) -> usize {
    prop.as_ptr_probe()
}

pub fn box_addr_probe(prop: &Prop) -> usize {
    prop.addr_probe()
}

pub fn box_distinct_probe(left: &Prop, right: &Prop) -> bool {
    left.distinct_probe(right)
}

pub fn box_alias_probe(prop: &Prop) -> bool {
    prop.alias_probe()
}
'''

ORACLE = r'''
use depbox::{CaptureState, Group, Meta, PatternSet, Prop, SmallIndex};
fn main() {
    let mut partial = PatternSet::new(vec![false; 3]);
    partial.insert(0);
    partial.insert(2);
    assert_eq!(partial.capacity(), 3);
    assert!(partial.discard(1));
    assert!(std::panic::catch_unwind(|| partial.discard(3)).is_err());
    assert!(!partial.is_full());
    assert!(partial.contains(SmallIndex::new_unchecked(0)));
    assert!(!partial.contains(SmallIndex::new_unchecked(1)));
    assert!(partial.contains(SmallIndex::new_unchecked(2)));
    assert!(!partial.contains(SmallIndex::new_unchecked(3)));
    let mut full = PatternSet::new(vec![false; 3]);
    full.insert(0);
    full.insert(1);
    full.insert(2);
    assert!(full.is_full());
    let empty = PatternSet::new(vec![]);
    assert_eq!(empty.capacity(), 0);
    assert!(empty.is_full());
    assert!(!empty.contains(SmallIndex::new_unchecked(0)));
    let state = CaptureState {
        group: std::sync::Arc::new(Group { ranges: vec![(0, 4), (2, 2)] }),
        slots: vec![Some(3), Some(8), None, Some(13)],
    };
    assert_eq!(state.group_len(0), Some(3));
    assert_eq!(state.group_len(1), Some(1));
    assert_eq!(state.group_len(2), None);
    assert_eq!(state.slot_pair(0), Some((3, 8)));
    assert_eq!(state.slot_pair(1), None);
    assert_eq!(state.slot_pair(2), None);
    assert_eq!(CaptureState::mapped(Some(4)), Some((4, 5)));
    assert_eq!(CaptureState::mapped(None), None);
    assert_eq!(state.map_or_group_start(Some(0)), 4);
    assert_eq!(state.map_or_group_start(None), 103);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        state.map_or_group_start(Some(9))
    }))
    .is_err());
    let meta = Meta::make(vec![Prop::new(None), Prop::new(Some(3))]);
    assert_eq!(meta.pattern_len(), 2);
    assert_eq!(meta.static_len(), None);
    let with_static = Meta::make_with_union(vec![Prop::new(Some(3))], Some(3));
    assert_eq!(with_static.static_len(), Some(4));
    let empty = Meta::make(vec![]);
    assert_eq!(empty.pattern_len(), 0);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedExternalBoxMir(unittest.TestCase):
    def test_boxed_slice_deref_and_drop_backed_box_negative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "depbox"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndepbox = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "capacity_probe",
                "full_probe",
                "contains_probe",
                "discard_probe",
                "capture_group_len",
                "capture_slot_pair",
                "capture_mapped",
                "capture_map_or_group_start",
                "meta_len_probe",
                "meta_empty_probe",
                "meta_static_probe",
            ):
                self.assertIsNone(items[name]["todo"])
            self.assertEqual(
                items["drop_probe"]["todo"],
                "external type depbox::DropBox: unsupported box std::boxed::Box<depbox::DropCell>",
            )
            self.assertIsNotNone(items["meta_opaque_probe"]["todo"])
            for name in (
                "box_as_ptr_probe",
                "box_addr_probe",
                "box_distinct_probe",
                "box_alias_probe",
            ):
                self.assertIsNotNone(items[name]["todo"], name)
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "external boxed slice metadata and reads" {
    let partial = Ext_depbox__PatternSet { len: 2u64, which: [true, false, true] }
    assert capacity_probe(partial) == 3u64
    assert !full_probe(partial)
    assert discard_probe(partial, 1u64)
    assert contains_probe(partial, 0u64)
    assert !contains_probe(partial, 1u64)
    assert contains_probe(partial, 2u64)
    assert !contains_probe(partial, 3u64)
    let full = Ext_depbox__PatternSet { len: 3u64, which: [true, true, true] }
    assert full_probe(full)
}

test "empty external boxed slice" {
    let empty = Ext_depbox__PatternSet { len: 0u64, which: [] }
    assert capacity_probe(empty) == 0u64
    assert full_probe(empty)
    assert !contains_probe(empty, 0u64)
}

test "option try map checked arithmetic and transparent arc" {
    let group = Ext_depbox__Group { ranges: [(0u64, 4u64), (2u64, 2u64)] }
    let state = Ext_depbox__CaptureState { group: group, slots: [Option<u64>.Some(3u64), Option<u64>.Some(8u64), Option<u64>.None, Option<u64>.Some(13u64)] }
    assert capture_group_len(state, 0u64) == Option<u64>.Some(3u64)
    assert capture_group_len(state, 1u64) == Option<u64>.Some(1u64)
    assert capture_group_len(state, 2u64) == Option<u64>.None
    assert capture_slot_pair(state, 0u64) == Option<(u64, u64)>.Some((3u64, 8u64))
    assert capture_slot_pair(state, 1u64) == Option<(u64, u64)>.None
    assert capture_slot_pair(state, 2u64) == Option<(u64, u64)>.None
    assert capture_mapped(Option<u64>.Some(4u64)) == Option<(u64, u64)>.Some((4u64, 5u64))
    assert capture_mapped(Option<u64>.None) == Option<(u64, u64)>.None
    assert capture_map_or_group_start(state, Option<u64>.Some(0u64)) == 4u64
    assert capture_map_or_group_start(state, Option<u64>.None) == 103u64
}

test "partial external meta through shared arc" {
    let prop0 = Ext_depbox__Prop { field0: std.Box.new(Ext_depbox__PropI { static_len: Option<u64>.None }) }
    let prop1 = Ext_depbox__Prop { field0: std.Box.new(Ext_depbox__PropI { static_len: Option<u64>.Some(3u64) }) }
    let union0 = Ext_depbox__Prop { field0: std.Box.new(Ext_depbox__PropI { static_len: Option<u64>.Some(3u64) }) }
    let union1 = Ext_depbox__Prop { field0: std.Box.new(Ext_depbox__PropI { static_len: Option<u64>.None }) }
    let info = Ext_depbox__Info { field0: Ext_depbox__InfoI { config: Ext_depbox__Config { utf8: true }, props: [prop0, prop1], props_union: union0 } }
    let meta = Ext_depbox__MetaView { imp: Ext_depbox__MetaI { info: info } }
    let set = SetView { meta: meta, patterns: [] }
    assert meta_len_probe(set) == 2u64
    assert meta_len_probe({ let effect = set; effect }) == 2u64
    assert !meta_empty_probe(set)
    assert meta_static_probe(set) == Option<u64>.Some(4u64)
    assert meta_static_probe({ let effect = set.clone(); effect }) == Option<u64>.Some(4u64)
    let empty_info = Ext_depbox__Info { field0: Ext_depbox__InfoI { config: Ext_depbox__Config { utf8: true }, props: [], props_union: union1 } }
    let empty = SetView { meta: Ext_depbox__MetaView { imp: Ext_depbox__MetaI { info: empty_info } }, patterns: [] }
    assert meta_len_probe(empty) == 0u64
    assert meta_empty_probe(empty)
    assert meta_static_probe(empty) == Option<u64>.None
}

test "mir literal and effect receivers" {
    let mapped = {
        let x: Option<u64> = Option<u64>.Some(6u64)
        capture_mapped(x)
    }
    assert mapped == Option<(u64, u64)>.Some((6u64, 7u64))
    let group = Ext_depbox__Group { ranges: [(0u64, 2u64)] }
    let state = Ext_depbox__CaptureState { group: group, slots: [Option<u64>.Some(1u64), Option<u64>.Some(2u64)] }
    assert capture_group_len(state, 0u64) == Option<u64>.Some(2u64)
    assert capture_slot_pair(state, 0u64) == Option<(u64, u64)>.Some((1u64, 2u64))
    assert capture_map_or_group_start({ let effect = state; effect }, Option<u64>.Some(0u64)) == 2u64
}
''')
            db = root / "native" / "native.db"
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
            self.assertIn("executed=5 passed=5", result.stdout + result.stderr)

            (port / "mapor_panic_test.blood").write_text("""namespace baport
test "map_or closure indexing keeps the bounds assert" {
    let group = Ext_depbox__Group { ranges: [(0u64, 4u64)] }
    let state = Ext_depbox__CaptureState { group: group, slots: [] }
    assert capture_map_or_group_start(state, Option<u64>.Some(9u64)) >= 0u64
}
""")
            mapor_trap = subprocess.run(
                ["blood", "test", "map_or closure indexing keeps the bounds assert", "--engine", "native",
                 "--db", str(root / "mapor-panic.db")],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(mapor_trap.returncode, 0)
            self.assertIn("blood trap:", mapor_trap.stdout + mapor_trap.stderr)

            (port / "panic_test.blood").write_text('''namespace baport
test "discarded index result still checks bounds" {
    let empty = Ext_depbox__PatternSet { len: 0u64, which: [] }
    assert discard_probe(empty, 0u64)
}
''')
            trap = subprocess.run(
                ["blood", "test", "discarded index result still checks bounds", "--engine", "native",
                 "--db", str(root / "panic.db")],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("blood trap:", trap.stdout + trap.stderr)
