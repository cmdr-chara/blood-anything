"""Global trait-object handles, atomic publication and dynamic forwarding."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LOG = Path(os.environ.get("BLOOD_ANYTHING_LOG", Path(__file__).resolve().parents[2] / "clones/log/Cargo.toml"))
ORACLE = r'''
use log::{Log, Metadata, Record, Level, LevelFilter, __private_api::GlobalLogger};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static EVENTS: AtomicUsize = AtomicUsize::new(0);
struct Sink(u64);
impl Log for Sink {
    fn enabled(&self, metadata: &Metadata) -> bool {
        assert_eq!(EVENTS.fetch_add(1, Relaxed), 0);
        self.0 == 91 && metadata.target() == "café"
    }
    fn log(&self, r: &Record) {
        assert_eq!(EVENTS.fetch_add(1, Relaxed), 1);
        assert_eq!(self.0, 91);
        assert_eq!(r.args().as_str(), Some("水"));
    }
    fn flush(&self) {
        assert_eq!(EVENTS.fetch_add(1, Relaxed), 2);
        assert_eq!(self.0, 91);
    }
}
fn exercise() -> bool {
    let m = Metadata::builder().level(Level::Warn).target("café").build();
    let r = Record::builder().metadata(m.clone()).args(format_args!("水")).build();
    let enabled = GlobalLogger.enabled(&m);
    GlobalLogger.log(&r);
    GlobalLogger.flush();
    enabled
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("levels") {
        println!("{:?}", log::max_level());
        for level in LevelFilter::iter() {
            log::set_max_level(level);
            println!("{:?}", log::max_level());
            unsafe { log::set_max_level_racy(LevelFilter::Off) }
            println!("{:?}", log::max_level());
        }
        return;
    }
    let before = exercise();
    assert_eq!(EVENTS.load(Relaxed), 0);
    let install = |sink: &'static Sink| {
        if std::env::args().nth(1).unwrap() == "racy" {
            unsafe { log::set_logger_racy(sink) }
        } else {
            log::set_logger(sink)
        }
    };
    assert!(install(&Sink(91)).is_ok());
    assert!(install(&Sink(13)).is_err());
    let after = exercise();
    println!("{before} {after} {}", EVENTS.load(Relaxed));
}
'''

BLOOD = r'''
namespace baport

service InspectEvents { fn calls() -> u64; }
layer State: StateService {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(StateServiceInitial())
    fn load(order: std.sync.Ordering) -> u64 { state.load(order) }
    fn store(value: u64, order: std.sync.Ordering) { state.store(value, order) }
    fn compare_exchange(expected: u64, desired: u64, success: std.sync.Ordering, failure: std.sync.Ordering) -> (u64, bool) {
        state.compare_exchange(expected, desired, success, failure)
    }
}
layer Filter: LevelService {
    let level: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(LevelServiceInitial())
    fn load(order: std.sync.Ordering) -> u64 {
        assert match order { .Relaxed => true, _ => false }
        level.load(order)
    }
    fn store(value: u64, order: std.sync.Ordering) {
        assert match order { .Relaxed => true, _ => false }
        level.store(value, order)
    }
    fn compare_exchange(expected: u64, desired: u64, success: std.sync.Ordering, failure: std.sync.Ordering) -> (u64, bool) {
        assert false
    }
}
// Model a second thread completing publication between two relaxed loads.
layer Contended: StateService {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(1)
    fn load(order: std.sync.Ordering) -> u64 {
        let old = state.load(order)
        if old == 1 { state.store(2, std.sync.Ordering.Release) }
        old
    }
    fn store(value: u64, order: std.sync.Ordering) { assert false }
    fn compare_exchange(expected: u64, desired: u64, success: std.sync.Ordering, failure: std.sync.Ordering) -> (u64, bool) {
        state.compare_exchange(expected, desired, success, failure)
    }
}
layer Registry: SlotService, EnabledService, LogService, FlushService, InspectEvents {
    let id: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    let events: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn get() -> DynLog {
        let token = id.load(std.sync.Ordering.Relaxed)
        if token == 0 { SlotServiceInitial() } else { DynLog.Host(token) }
    }
    fn set(value: DynLog) {
        match value { .Host(token) => id.store(token, std.sync.Ordering.Relaxed), _ => { assert false } }
    }
    fn enabled(token: u64, arg0: Metadata) -> bool {
        assert events.fetch_add(1, std.sync.Ordering.Relaxed) == 0
        (token == 91 && arg0.target == "café")
    }
    fn log(token: u64, arg0: Record) {
        assert events.fetch_add(1, std.sync.Ordering.Relaxed) == 1
        assert token == 91 && arg0.args.text == "水"
    }
    fn flush(token: u64) {
        assert events.fetch_add(1, std.sync.Ordering.Relaxed) == 2
        assert token == 91
    }
    fn calls() -> u64 { events.load(std.sync.Ordering.Relaxed) }
}

test "publication by another thread" {
    provide { Contended, Registry } {
        assert match (try set_logger_inner({ () -> DynLog => { assert false } })) { .Ok(_) => false, .Err(_) => true }
        assert StateService.load(std.sync.Ordering.Acquire) == 2
    }
}

test "registration via ENTRY" {
    provide { State, Registry, std.Unsafe } {
        let g = GlobalLogger {}
        let m = Metadata { level: .Warn, target: "café" }
        let r = Record { metadata: m.clone(), args: BaFmtArguments { text: "水", literal: .Some("水") }, module_path: .None, file: .None, line: .None }
        assert __private_api__GlobalLogger_enabled(g, m) == BEFORE
        __private_api__GlobalLogger_log(g, r)
        __private_api__GlobalLogger_flush(g)
        assert InspectEvents.calls() == 0
        assert match (try ENTRY) { .Ok(_) => true, .Err(_) => false }
        assert match (try set_logger_inner({ () -> DynLog => { assert false } })) { .Ok(_) => false, .Err(_) => true }
        assert match (try REPEAT) { .Ok(_) => false, .Err(_) => true }
        assert __private_api__GlobalLogger_enabled(g, m) == AFTER
        __private_api__GlobalLogger_log(g, r)
        __private_api__GlobalLogger_flush(g)
        assert InspectEvents.calls() == EVENTS
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StaticHandles(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, path):
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    @unittest.skipUnless(LOG.exists(), "requires the pinned log checkout")
    def test_logger(self):
        functions = self.translate(LOG)
        for name in ("set_logger", "set_logger_inner", "set_logger_racy", "logger",
                     "set_max_level", "set_max_level_racy", "max_level",
                     "__private_api__GlobalLogger_enabled", "__private_api__GlobalLogger_log",
                     "__private_api__GlobalLogger_flush"):
            self.assertIsNone(functions[name], name)
        rustc = ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021"]
        lib = self.root / "liblog.rlib"
        subprocess.run([*rustc, "--crate-name", "log", "--crate-type", "rlib",
                        LOG.parent / "src/lib.rs", "-o", lib], check=True)
        src = self.root / "main.rs"
        src.write_text(ORACLE)
        exe = self.root / "oracle"
        subprocess.run([*rustc, src, "--extern", f"log={lib}", "-o", exe], check=True)
        code = (self.port / "port.blood").read_text()
        state, slot = re.search(r"fn logger\(\).*?needs \{ (BaAtomicUsize\d+), (BaStaticDynLog\d+) \}", code).groups()
        template = BLOOD.replace("StateService", state).replace("SlotService", slot)
        level = re.search(r"fn max_level\(\).*?needs \{ (BaAtomicUsize\d+) \}", code)[1]
        self.assertNotEqual(state, level)
        template = template.replace("LevelService", level)
        for method in ("enabled", "log", "flush"):
            service = re.search(rf"pub service (BaHostDynLog\d+) \{{\s*fn {method}\(", code)[1]
            template = template.replace(method.capitalize() + "Service", service)
        layers, case = template.split('test "registration')
        tests = [layers]
        levels = subprocess.check_output([exe, "levels"], text=True).splitlines()
        self.assertEqual(len(levels), 13)
        tests.append('test "filter and publication have independent storage" {')
        tests.append('    provide { State, Registry, Filter, std.Unsafe } {')
        for i, expected in enumerate(levels):
            if i % 2:
                tests.append(f'        set_max_level(LevelFilter.{expected})')
            elif i:
                tests.append('        set_max_level_racy(LevelFilter.Off)')
            tests.append(f'        assert match max_level() {{ .{expected} => true, _ => false }}')
            tests.append('        assert match logger() { .AsNopLogger(_) => true, _ => false }')
        tests.append('    }\n}')
        for mode, entry in [
            ("safe", "set_logger(DynLog.Host(91))"),
            ("racy", "set_logger_racy(DynLog.Host(91))"),
            ("factory", "set_logger_inner({ () -> DynLog => DynLog.Host(91) })"),
        ]:
            before, after, events = subprocess.check_output([exe, mode], text=True).split()
            repeat = "set_logger_racy" if mode == "racy" else "set_logger"
            tests.append(('test "registration' + case).replace("via ENTRY", mode)
                         .replace("ENTRY", entry).replace("REPEAT", f"{repeat}(DynLog.Host(13))")
                         .replace("BEFORE", before).replace("AFTER", after).replace("EVENTS", events))
        (self.port / "registry_test.blood").write_text("\n".join(tests))
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--all-errors", "--db", self.root / "c.db"],
                       cwd=self.port, env=env, check=True)
        output = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                          self.root / "n.db"], cwd=self.port, env=env, text=True)
        self.assertIn("executed=5 passed=5 failed=0 skipped=0 refused=0", output)

    def test_reject_unsafe_operations_and_nonstatic_aliases(self):
        source = self.root / "input.rs"
        source.write_text(r'''
pub trait Read: Sync { fn read(&self) -> usize; }
struct Empty;
impl Read for Empty { fn read(&self) -> usize { 0 } }
static mut SLOT: &'static dyn Read = &Empty;
pub unsafe fn publish(item: &'static dyn Read) { SLOT = item; }
pub fn read() -> &'static dyn Read { unsafe { SLOT } }
pub fn transient(item: &dyn Read) -> &dyn Read { item }
static mut OTHER: usize = 0;
pub unsafe fn extra(item: &'static dyn Read) {
    SLOT = item;
    OTHER += 1;
}
pub unsafe fn raw(item: &'static dyn Read) {
    SLOT = item;
    let ptr = &raw mut OTHER;
    *ptr = 9;
}
''')
        functions = self.translate(source)
        self.assertIsNone(functions["publish"])
        self.assertIsNone(functions["read"])
        for name in ("extra", "raw", "transient"):
            self.assertIsNotNone(functions[name], name)

    def test_atomic_identity_and_ordering(self):
        source = self.root / "input.rs"
        source.write_text(r'''
use std::sync::atomic::{AtomicUsize, Ordering, Ordering::*};
static CELL: AtomicUsize = AtomicUsize::new(17);
pub fn get() -> usize { CELL.load(Acquire) }
pub fn change() -> bool { CELL.compare_exchange(17, 23, AcqRel, SeqCst).is_ok() }
pub fn alias() -> usize { let cell = &CELL; cell.load(Acquire) }
pub fn dynamic(order: Ordering) -> usize { CELL.load(order) }
pub unsafe fn extra(v: usize) { CELL.store(v, Release); CELL.store(v, Relaxed); }
pub unsafe fn replace(v: usize) { CELL.store(v, Release); }
''')
        functions = self.translate(source)
        for name in ("get", "replace", "change"):
            self.assertIsNone(functions[name], (name, functions[name]))
        for name in ("alias", "dynamic", "extra"):
            self.assertIsNotNone(functions[name], name)
        code = (self.port / "port.blood").read_text()
        self.assertEqual(code.count("pub service BaAtomicUsize"), 1)
        self.assertIn("Initial() -> u64 { 17u64 }", code)
        self.assertIn("std.sync.Ordering.AcqRel, std.sync.Ordering.SeqCst", code)
        self.assertIn(".load(std.sync.Ordering.Acquire)", code)
        self.assertIn(".store(v, std.sync.Ordering.Release)", code)

    def test_stateful_payload_is_not_copied(self):
        source = self.root / "input.rs"
        source.write_text(r'''
pub trait Read: Sync { fn read(&self) -> usize; }
struct Empty;
impl Read for Empty { fn read(&self) -> usize { 0 } }
struct Data(usize);
impl Read for Data { fn read(&self) -> usize { self.0 } }
static mut SLOT: &'static dyn Read = &Empty;
pub unsafe fn store(item: &'static dyn Read) { SLOT = item; }
pub fn read() -> &'static dyn Read { unsafe { SLOT } }
''')
        functions = self.translate(source)
        self.assertIsNotNone(functions["store"])
        self.assertIsNotNone(functions["read"])
