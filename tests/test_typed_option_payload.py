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
class TypedOptionPayload(unittest.TestCase):
    def test_shared_fallback_for_fixed_float_array(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fixture.rs"
            source.write_text("""
pub struct Dispatch;
impl Dispatch {
    pub fn choose(&self, value: Option<[f32; 2]>, fallback: &dyn Fn() -> [f32; 2]) -> [f32; 2] {
        value.unwrap_or_else(fallback)
    }
    pub fn forward(&self, value: Option<[f32; 2]>, fallback: &dyn Fn() -> [f32; 2]) -> [f32; 2] {
        self.choose(value, fallback)
    }
    pub fn fixed(&self, value: Option<[f32; 2]>) -> [f32; 2] {
        self.forward(value, &|| [0.5, 1.0])
    }
    pub fn captured(&self, value: Option<[f32; 2]>, x: f32) -> [f32; 2] {
        self.forward(value, &|| [x, 1.0])
    }
    pub fn repeated(&self, value: Option<[f32; 2]>, fallback: &dyn Fn() -> [f32; 2]) -> [f32; 2] {
        let _ = self.choose(value, fallback);
        self.choose(value, fallback)
    }
    pub fn string(&self, value: Option<String>, fallback: &dyn Fn() -> String) -> String {
        value.unwrap_or_else(fallback)
    }
    pub fn mutated(&self, value: Option<[f32; 2]>, fallback: &mut dyn FnMut() -> [f32; 2]) -> [f32; 2] {
        value.unwrap_or_else(fallback)
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {"Dispatch::captured", "Dispatch::repeated", "Dispatch::string", "Dispatch::mutated"})
            (port / "payload_test.blood").write_text("""namespace baport

test "fallback invoked only for None" {
    let calls = 0u32
    let first = Dispatch_forward(Dispatch {}, .Some([1.0f32, 2.0f32]), { () -> [f32; 2] => { calls += 1u32; [0.0f32, 0.0f32] } })
    assert first[1] == 2.0f32 && calls == 0u32
    let next = Dispatch_choose(Dispatch {}, .None, { () -> [f32; 2] => { calls += 1u32; [0.5f32, 2.0f32] } })
    assert next[0] == 0.5f32 && calls == 1u32
    assert Dispatch_fixed(Dispatch {}, .None)[0] == 0.5f32
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "payload.db", "payload_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_copy_borrowed_vector_in_option(self):
        source = self.root / "borrowed.rs"
        source.write_text("""
pub fn pick(rows: &[Option<Vec<u32>>], i: usize) -> u32 {
    rows[i].as_ref().unwrap()[0]
}
pub fn read(v: Option<&Vec<u32>>) -> u32 {
    v.unwrap()[0] + v.unwrap()[1]
}
pub fn probe(x: u8) -> u32 {
    let rows = [None, Some(vec![x as u32, 7])];
    read(rows[1].as_ref()) + pick(&rows, 1)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges", "--count", "32")
        self.assertIsNone(items["read"]["todo"])
        self.assertIsNone(items["pick"]["todo"])
        self.assertIn("probe", report["verified_symbols"])

    def test_lazy_default_and_named_mapper(self):
        source = self.root / "lazy.rs"
        source.write_text("""
pub fn mapped(n: u32) -> u32 {
    let mut calls = 0u32;
    let input = if n == 0 { None } else { Some(n) };
    let value = input.map_or_else(
        || { calls += 1; 42 },
        |x| 100 / x,
    );
    1000 * calls + value
}
pub fn count(n: u32) -> u32 {
    let mut calls = 0u32;
    let input = if n == 0 { None } else { Some(vec![n, n, n]) };
    let result = input.as_ref().map_or({ calls += 1; 5 }, Vec::len);
    calls * 10 + result as u32
}
pub fn reject(x: Option<u32>) -> u32 {
    x.map_or_else({ panic!("eager"); || 1 }, |v| v)
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges", "--count", "64")
        self.assertEqual(set(report["verified_symbols"]), {"mapped", "count"})
        self.assertTrue(items["reject"]["todo"])

    def test_result_default_moves_and_evaluates_once(self):
        source = self.root / "defaults.rs"
        source.write_text(r"""
#[derive(Default)]
pub struct Pair { x: u32, y: bool }
pub struct Hard(u32);
impl Default for Hard { fn default() -> Self { Self(77) } }
pub struct Resource;
impl Drop for Resource { fn drop(&mut self) { panic!() } }
pub fn reject(x: Result<Hard, u8>) -> u32 { x.unwrap_or_default().0 }
pub fn drop_error(x: Result<u32, Resource>) -> u32 { x.unwrap_or_default() }
pub fn take(x: Result<Pair, u8>) -> u32 { x.unwrap_or_default().x }
pub fn strings(x: Result<String, u8>) -> String { x.unwrap_or_default() }
pub fn items<T>(x: Result<Vec<T>, u8>) -> Vec<T> { x.unwrap_or_default() }
fn make(n: &mut u32) -> Result<u32, u8> {
    *n += 1;
    if *n % 2 == 1 { Ok(71) } else { Err(2) }
}
pub fn probe(n: u32) -> u32 {
    let mut x = n % 100;
    let value = make(&mut x).unwrap_or_default();
    x * 100 + value
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges", "--count", "64")
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 64)
        for name in ("take", "strings", "items"):
            self.assertIsNone(items[name]["todo"])
        for name in ("reject", "drop_error"):
            self.assertTrue(items[name]["todo"])
        (port / "defaults_test.blood").write_text(r"""namespace baport
test "result default" {
    assert take(.Err(2)) == 0
    assert take(.Ok(Pair { x: 123, y: true })) == 123
    assert strings(.Err(2)) == ""
    assert strings(.Ok("abc")) == "abc"
    assert items<str>(.Err(2)).len() == 0
    assert items<str>(.Ok(["abc"]))[0] == "abc"
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "test.db"],
                       cwd=port, check=True)

    def test_shared_unwrap(self):
        source = self.root / "unwrap.rs"
        source.write_text("""
struct Event { code: u32, label: String }

fn selected<T: Copy>(item: Option<&T>) -> T {
    *item.unwrap()
}

pub fn lookup(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("café") };
    let option = Some(&row);
    let a = option.unwrap();
    let b = option.expect("present");
    let c = Option::unwrap(option);
    a.code + b.code + c.label.len() as u32 + row.label.len() as u32
}

pub fn mixed(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some((70000, &row));
    let first = item.unwrap();
    first.0 + first.1.code + item.unwrap().1.label.len() as u32 + row.code
}

pub fn nested(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("abc") };
    let item = Some(Some(&row));
    item.unwrap().unwrap().code + item.unwrap().is_some() as u32 + row.code
}

pub fn text(n: u32) -> u32 {
    let s = if n & 1 == 0 { "café" } else { "abc" };
    let option = Some(s);
    let x = option.unwrap();
    let y = Option::unwrap(option);
    (x.len() + y.len() + s.len()) as u32
}

pub fn effect(n: u32) -> u32 {
    let mut count = 0;
    let row = Event { code: n & 31, label: String::from("abc") };
    let x = ({ count += 1; Some(&row) }).unwrap();
    count * 100000 + x.code + selected(Some(&row.code))
}

pub fn owned(n: u32) -> u32 {
    let row = Event { code: n & 31, label: String::from("xyz") };
    let item = Some((String::from("ok"), &row));
    let pair = item.unwrap();
    pair.0.len() as u32 + pair.1.code + row.label.len() as u32
}

pub fn projected(n: u32) -> u32 {
    let x = Some(Event { code: n & 63, label: String::from("café") });
    let y = x.as_ref().unwrap();
    let z = x.as_ref().expect("present");
    y.code + z.label.len() as u32 + x.unwrap().code
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["lookup", "mixed", "nested", "text", "effect", "owned", "projected"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic shared unwrap" {
    let item: Option<u16> = .Some(900u16)
    assert selected(item) == 900
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_lend_optional_slice_to_call(self):
        source = self.root / "slice.rs"
        source.write_text("""
fn byte(input: &[u8]) -> u32 { input[0] as u32 }
fn keep(input: &[u8]) -> &[u8] { input }
pub fn escape(item: Option<&[u8]>) -> &[u8] { keep(item.unwrap()) }
pub fn repeat(data: &[u8]) -> u32 {
    let mut previous = None;
    let mut result = 0;
    for piece in data.chunks(2) {
        if previous.is_some() {
            result += byte(previous.unwrap());
            result += byte(Option::unwrap(previous));
        }
        previous = Some(piece);
    }
    result + byte(previous.expect("nonempty"))
}
pub fn probe(x: u8, y: u8) -> u32 { repeat(&[x, 2, y, 3, 255]) }
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges", "--count", "32")
        self.assertIsNone(items["repeat"]["todo"])
        self.assertIsNotNone(items["escape"]["todo"])
        self.assertIn("probe", report["verified_symbols"])
        with (port / "port.blood").open("a") as module:
            module.write("""
test "lend a slice twice" { assert repeat([1u8, 2u8, 4u8, 3u8, 255u8]) == 265 }
test "missing previous slice" { assert repeat([]) == 0 }
""")
        for name, passed in (("lend a slice twice", 1), ("missing previous slice", 0)):
            result = subprocess.run(
                ["blood", "test", "--db", self.root / f"native-{passed}.db", "--engine", "native", "-k", name],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode == 0, bool(passed), output)
            self.assertIn(f"listed=0 picked=1 executed=1 passed={passed} failed={1-passed} skipped=0 refused=0", output)
            if not passed:
                self.assertIn("assertion_failed", output)

    def test_reject_unsafe_unwrap(self):
        source = self.root / "invalid.rs"
        source.write_text("""
use std::cell::{Cell, RefCell};

fn cell(o: Option<&Cell<u32>>) -> u32 { o.unwrap().get() }
fn mutable(o: Option<&mut u32>) { *o.expect("present") = 1; }
fn nested(o: Option<Option<&mut u32>>) -> bool { o.unwrap().is_some() }
fn interior(o: Option<(u32, &RefCell<u32>)>) -> u32 { o.unwrap().0 }
fn slice(o: Option<(u32, &[u8])>) -> u32 { Option::unwrap(o).0 }
fn identity(o: Option<&u32>, p: &u32) -> bool { std::ptr::eq(o.unwrap(), p) }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["cell", "mutable", "nested", "interior", "slice"]:
            self.assertEqual(items[name]["todo"], "non-Copy or borrowed Option payload", name)
        self.assertIsNotNone(items["identity"]["todo"])

    def test_shared_opaque_error_projection(self):
        source = self.root / "borrow.rs"
        source.write_text("""
use std::error::Error;
type Cause = Box<dyn Error + Send + Sync>;
pub struct Fault { primary: Option<Cause>, other: Option<Cause> }
pub fn cause(owner: &Fault) -> Option<&(dyn Error + 'static)> {
    match &owner.primary { Some(e) => Some(&**e), None => None }
}
pub fn side_effect(owner: &Fault) -> Option<&(dyn Error + 'static)> {
    match &owner.primary { Some(e) => { println!("hit"); Some(&**e) }, None => None }
}
pub fn guarded(owner: &Fault) -> Option<&(dyn Error + 'static)> {
    match &owner.primary { Some(e) if owner.other.is_none() => Some(&**e), _ => None }
}
""")
        port = self.root / "port"
        _, items = self.translate(source, port)
        self.assertIsNone(items["cause"]["todo"])
        for name in ("side_effect", "guarded"):
            self.assertIsNotNone(items[name]["todo"])
        (port / "cause_test.blood").write_text("""namespace baport
test "optional cause" {
    let item = Fault { primary: .Some(BaOpaqueError { handle: 7 }), other: .None }
    let result = cause(item)
    assert match result { .Some(e) => e.handle == 7, _ => false }
    let blank = Fault { primary: .None, other: .Some(BaOpaqueError { handle: 1 }) }
    assert match cause(blank) { .None => true, _ => false }
}
""")
        run = subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "native"],
                             cwd=port, text=True, capture_output=True)
        self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout)
        (port / "escape.blood").write_text("""namespace baport
pub fn escape() -> Option<view BaOpaqueError> {
    let local = Fault { primary: .Some(BaOpaqueError { handle: 9 }), other: .None }
    cause(local)
}
""")
        rejected = subprocess.run(["blood", "check", "--db", self.root / "escape"],
                                  cwd=port, text=True, capture_output=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("view_escapes", rejected.stderr + rejected.stdout)

    def test_absent_opaque_error_field(self):
        source = self.root / "opaque.rs"
        source.write_text("""
use std::error::Error;
pub struct Failure { code: i32, cause: Option<Box<dyn Error + Send + Sync>> }
pub fn simple(code: i32) -> Failure { Failure { code, cause: None } }
pub fn nested(code: i32) -> Failure {
    Failure { code, cause: Some(std::io::Error::other("inner").into()) }
}
pub fn wrap(cause: Box<dyn Error + Send + Sync>) -> Failure {
    Failure { code: 7, cause: Some(cause) }
}
""")
        output = self.root / "port"
        _, items = self.translate(source, output)
        self.assertIsNone(items["simple"]["todo"])
        self.assertIsNotNone(items["nested"]["todo"])
        self.assertIsNotNone(items["wrap"]["todo"])
        (output / "opaque_test.blood").write_text("""namespace baport
test "absent opaque cause" {
    let failure = simple(42)
    assert failure.code == 42
    assert match failure.cause { .None => true, _ => false }
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "native"],
                       cwd=output, check=True)

    def test_display_opaque_cause_and_match_writes(self):
        source = self.root / "failure.rs"
        source.write_text(r'''
use std::{fmt, error::Error};
type Cause = Box<dyn Error + Send + Sync>;
#[derive(Debug)]
pub struct Failure { code: u32, cause: Option<Cause> }
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            0 => f.write_str("empty"),
            n => { write!(f, "code={n}") }
        }?;
        if let Some(err) = &self.cause {
            write!(f, "/{err}/{err}")?;
        }
        Ok(())
    }
}
pub fn inner(failure: &Failure) -> String { format!("{failure}") }
pub fn outer(failure: &Failure) -> String { inner(failure) }
pub fn inspect(failure: &Failure) -> String { format!("{failure:?}") }
pub struct Rejected(pub bool);
impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            true => f.write_str("ok"),
            false => Err(fmt::Error),
        }?;
        f.write_str("tail")
    }
}
pub struct Padded(pub Cause);
impl fmt::Display for Padded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:>12}", self.0)
    }
}
''')
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r'''
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Debug)]
struct Counter(AtomicUsize);
impl Error for Counter {}
impl fmt::Display for Counter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "é{}", self.0.fetch_add(1, Ordering::SeqCst))
    }
}
fn main() {
    let e = Failure { code: 37, cause: Some(Box::new(Counter(AtomicUsize::new(0)))) };
    println!("{}", Failure { code: 0, cause: None });
    println!("{e}");
    println!("{}", inner(&e));
    println!("{}", outer(&e));
    println!("{}", inspect(&e));
}
''')
        binary = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", oracle, "-o", binary], check=True)
        expected = subprocess.check_output([binary], text=True).splitlines()
        port = self.root / "port"
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run([*CLI, source, port], env=env, check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for fn in ["Failure_fmt", "inner", "outer"]:
            self.assertIsNone(items[fn]["todo"])
            self.assertEqual(items[fn]["needs"], ["BaOpaqueErrorDisplay"])
        self.assertIsNone(items["inspect"]["todo"])
        self.assertEqual(items["inspect"]["needs"], ["BaOpaqueErrorDebug"])
        for fn in ["Rejected_fmt", "Padded_fmt"]:
            self.assertIsNotNone(items[fn]["todo"])
        (port / "cause_test.blood").write_text(f'''namespace baport
priv layer Counter: BaOpaqueErrorDisplay {{
    let calls: std.sync.Mutex<u64> = std.sync.Mutex.new<u64>(0u64)
    fn render(error: BaOpaqueError) -> str {{
        assert error.handle == 17u64
        let text = "é".clone()
        calls.with(|mut count| {{
            std.text.push_u64(mut text, count)
            count += 1u64
        }})
        text
    }}
}}
priv layer DebugCounter: BaOpaqueErrorDebug {{
    fn render(error: BaOpaqueError) -> str {{
        assert error.handle == 17u64
        "Counter(6)".clone()
    }}
}}
test "each occurrence borrows the original cause" {{
    provide {{ Counter, DebugCounter }} {{
        let e = Failure {{ code: 37u32, cause: .Some(BaOpaqueError {{ handle: 17u64 }}) }}
        assert Failure_fmt(Failure {{ code: 0u32, cause: .None }}) == "{expected[0]}"
        assert Failure_fmt(e) == "{expected[1]}"
        assert inner(e) == "{expected[2]}"
        assert outer(e) == "{expected[3]}"
        assert inspect(e) == "{expected[4]}"
    }}
}}
''')
        subprocess.run(["blood", "check", "--all-errors", "--db", self.root / "check"],
                       cwd=port, env=env, check=True)
        run = subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "native"],
                             cwd=port, env=env, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                      run.stdout + run.stderr)

    def test_concrete_boxed_error_conversion(self):
        source = self.root / "cause.rs"
        source.write_text("""
use std::{error::Error, fmt};
type Cause = Box<dyn Error + Send + Sync>;
pub struct Failure { code: u32, cause: Option<Cause> }

#[derive(Debug, Clone, Copy)]
pub enum Fault { Invalid { offset: u32 } }
impl fmt::Display for Fault {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result { panic!() }
}
impl Error for Fault {}
pub fn pack(code: u32, err: impl Into<Cause>) -> Failure {
    Failure { code, cause: Some(err.into()) }
}
pub fn wrap(offset: u32) -> Failure { pack(7, Fault::Invalid { offset }) }
pub fn ordered(n: &mut u32) -> Failure {
    Failure {
        code: { *n += 1; *n },
        cause: Some(From::from({ *n *= 2; Fault::Invalid { offset: *n } })),
    }
}

#[derive(Clone, Copy)]
pub struct Manual;
impl Into<Cause> for Manual { fn into(self) -> Cause { panic!() } }
pub fn custom(e: Manual) -> Failure { Failure { code: 1, cause: Some(e.into()) } }
#[derive(Clone, Copy)]
pub struct Alter;
impl From<Alter> for Cause { fn from(_: Alter) -> Cause { panic!() } }
pub fn delegated(e: Alter) -> Failure { Failure { code: 1, cause: Some(e.into()) } }
#[derive(Clone, Copy)]
pub struct Shadow;
impl Shadow { fn into(self) -> Cause { panic!() } }
pub fn inherent(e: Shadow) -> Failure { Failure { code: 1, cause: Some(e.into()) } }
#[derive(Debug)]
pub struct Resource;
impl Drop for Resource { fn drop(&mut self) { panic!() } }
impl fmt::Display for Resource {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result { panic!() }
}
impl Error for Resource {}
pub fn resource(e: Resource) -> Failure { Failure { code: 1, cause: Some(e.into()) } }
#[derive(Debug, Clone, Copy)]
pub struct Borrowed(pub &'static u32);
impl fmt::Display for Borrowed {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result { panic!() }
}
impl Error for Borrowed {}
pub fn borrowed(e: Borrowed) -> Failure { Failure { code: 1, cause: Some(e.into()) } }
pub fn indirect(n: &mut u32, e: Fault) -> Failure {
    Failure { code: 1, cause: Some(({ *n += 1; Into::<Cause>::into })(e)) }
}
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        for name in ["wrap", "ordered"]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertIn("pack__Fault", [i["name"] for i in report["instances"] if not i["todo"]])
        for name in ["pack", "custom", "delegated", "inherent", "resource", "borrowed", "indirect"]:
            self.assertIsNotNone(items[name]["todo"], name)
        (output / "cause_test.blood").write_text("""namespace baport
fn offset(move failure: Failure, code: u32) -> u32 {
    assert failure.code == code
    match failure.cause {
        .Some(.AsFault { value: .Invalid { offset: n } }) => n,
        _ => assert false
    }
}
test "concrete causes preserve the value and operand order" {
    let n = 5u32
    assert offset(move ordered(mut n), 6) == 12
    assert n == 12
    assert offset(move wrap(35), 7) == 35
    assert offset(move pack__Fault(4, .Invalid { offset: 42 }), 4) == 42
}
""")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", self.root / "check"],
                       cwd=output, env=env, check=True)
        native = subprocess.check_output(
            ["blood", "test", "--json", "--engine", "native", "--db", self.root / "native"],
            cwd=output, env=env, text=True,
        )
        results = json.loads(native)
        self.assertEqual(results["executed"], 1)
        self.assertEqual(results["passed"], 1)

    def test_boxed_external_error_keeps_owned_bytes_and_position(self):
        source = self.root / "encoding.rs"
        source.write_text("""
type Cause = Box<dyn std::error::Error + Send + Sync>;
pub struct Failure { code: u32, cause: Option<Cause> }
pub fn pack(code: u32, err: impl Into<Cause>) -> Failure {
    Failure { code, cause: Some(err.into()) }
}
pub fn decode(bytes: Vec<u8>) -> Result<String, Failure> {
    String::from_utf8(bytes).map_err(|e| pack(7, e))
}
pub fn forward(bytes: Vec<u8>) -> Result<String, Failure> { decode(bytes) }
pub fn indirect(bytes: Vec<u8>) -> Result<String, Failure> { forward(bytes) }
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        for name in ("decode", "forward", "indirect"):
            self.assertIsNone(items[name]["todo"], name)
        self.assertIsNotNone(items["pack"]["todo"])
        instance, = [i["name"] for i in report["instances"] if not i["todo"]]
        error = instance.removeprefix("pack__")
        self.assertTrue(error.endswith("__FromUtf8Error"))
        (output / "encoding_test.blood").write_text("""namespace baport
priv fn verify(move failure: Failure, truncated: bool) {
    assert failure.code == 7
    match failure.cause {
        .Some(.AsExt_ERROR { value: e }) => {
            assert e.bytes.len() == 3
            assert e.bytes[0] == 97 && e.bytes[1] == 225
            assert e.bytes[2] == (if truncated { 128u8 } else { 32u8 })
            assert e.error.valid_up_to == 1
            assert match e.error.error_len { .None => truncated, .Some(n) => !truncated && n == 1 }
        },
        _ => assert false
    }
}
test "conversion retains invalid and incomplete sequences" {
    let valid: Vec<u8> = [195u8, 169u8]
    assert match (try decode(move valid)) { .Ok(s) => s == "é", .Err(_) => false }
    let short: Vec<u8> = [97u8, 225u8, 128u8]
    match (try indirect(move short)) {
        .Ok(_) => assert false,
        .Err(e) => verify(move e.value, true)
    }
    let bad: Vec<u8> = [97u8, 225u8, 32u8]
    let detail = Ext_ERROR { bytes: bad, error: Ext_UTF8 { valid_up_to: 1, error_len: .Some(1) } }
    verify(move pack__ERROR(7, move detail), false)
}
""".replace("Ext_ERROR", "Ext_" + error).replace("pack__ERROR", instance)
           .replace("Ext_UTF8", re.search(r"error: (Ext_\w+__Utf8Error)", (output / "port.blood").read_text())[1]))
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--json", "--db", self.root / "native"],
            cwd=output, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
        )
        self.assertEqual(json.loads(result)["executed"], 1)

    def test_standard_boxed_text_owns_its_message(self):
        source = self.root / "message.rs"
        source.write_text("""
type Cause = Box<dyn std::error::Error + Send + Sync>;
pub struct Failure { cause: Option<Cause> }
pub fn pack(err: impl Into<Cause>) -> Failure {
    Failure { cause: Some(err.into()) }
}
pub fn wrap(msg: String) -> Failure { pack(msg) }
pub fn forward(msg: &str) -> Failure { pack(msg) }
pub fn nested(msg: &str) -> Failure { forward(msg) }
pub fn direct(msg: &str) -> Failure { Failure { cause: Some(From::from(msg)) } }
pub fn literal() -> Failure { pack("test") }
mod shadow {
    use super::{Cause, Failure};
    #[derive(Clone, Copy)]
    pub struct String(pub u32);
    impl From<String> for Cause {
        fn from(_: String) -> Cause { panic!() }
    }
    pub fn custom(msg: String) -> Failure { Failure { cause: Some(msg.into()) } }
}
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        for name in ["wrap", "forward", "nested", "direct", "literal"]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertIsNotNone(items["pack"]["todo"])
        self.assertIsNotNone(next(f for f in report["functions"] if f["rust"] == "shadow::custom")["todo"])
        (output / "message_test.blood").write_text("""namespace baport
priv fn message(move failure: Failure) -> str {
    match failure.cause {
        .Some(.Asstr { value: s }) => s,
        _ => assert false
    }
}
test "boxed text survives mutation of the source" {
    let text = "caffè".clone()
    let failure = nested(text)
    text.push("!")
    assert message(move failure) == "caffè"
    assert message(move forward(text)) == "caffè!"
    assert message(move direct(text)) == "caffè!"
    assert message(move wrap(move text)) == "caffè!"
    assert message(move pack___str("")) == ""
    assert message(move pack__std__string__String(move "owned".clone())) == "owned"
    assert message(move literal()) == "test"
}
""")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--db", self.root / "check"], cwd=output, env=env, check=True)
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native"],
            cwd=output, env=env, text=True,
        )
        self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native)

    def test_owned_boxed_error_after_match(self):
        source = self.root / "select.rs"
        source.write_text("""
use std::{error::Error,fmt};
type Cause = Box<dyn Error + Send + Sync>;
pub struct Failure { code: u32, cause: Option<Cause> }
pub fn pack(code: u32, err: impl Into<Cause>) -> Failure {
    Failure { code, cause: Some(err.into()) }
}
#[derive(Debug)]
pub enum Problem { Text(String), Index(u32) }
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{:?}", self) }
}
impl Error for Problem {}
pub fn wrap(msg: String) -> Failure { pack(22, Problem::Text(msg)) }
pub fn forward(msg: String) -> Failure { wrap(msg) }
pub fn choose<T>(value: T, branch: u32, n: &mut u32) -> Result<T, Failure> {
    let result = match branch {
        0 => { *n += 1; Ok(value) },
        1 => { *n += 2; Err(pack(7, Problem::Index(*n))) },
        _ => { *n += 3; Err(forward(String::from("é"))) },
    }?;
    *n += 4;
    Ok(result)
}
pub fn run(value: u32, branch: u32, n: &mut u32) -> Result<u32, Failure> {
    choose(value, branch, n)
}
pub fn relay(value: u32, branch: u32, n: &mut u32) -> Result<u32, Failure> {
    run(value, branch, n)
}
#[derive(Debug)]
pub struct Change(String);
impl Clone for Change { fn clone(&self) -> Self { panic!() } }
impl fmt::Display for Change {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result { panic!() }
}
impl Error for Change {}
pub fn observed(x: Change) -> Failure { pack(1, x) }
pub fn two<A: Into<Cause>, B>(a: A, _: B) -> Failure { pack(2, a) }
pub fn other(a: Problem, b: Problem) -> Failure { two(a, b) }

fn main() {
    for branch in [0, 1, 2] {
        let mut n = 10;
        let result = relay(31, branch, &mut n);
        match result {
            Ok(v) => println!("{} ok {}", n, v),
            Err(f) => {
                let cause = f.cause.unwrap().downcast::<Problem>().unwrap();
                match *cause {
                    Problem::Index(i) => println!("{} index {} {}", n, f.code, i),
                    Problem::Text(t) => println!("{} text {} {}", n, f.code, t),
                }
            }
        }
    }
}
""")
        oracle = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, source, "-o", oracle], check=True)
        cases = subprocess.check_output([oracle], text=True).splitlines()
        self.assertEqual(len(cases), 3)
        output = self.root / "port"
        report, items = self.translate(source, output)
        for name in ["wrap", "forward", "choose", "run", "relay"]:
            self.assertIsNone(items[name]["todo"], name)
        for name in ["pack", "observed", "other"]:
            self.assertIsNotNone(items[name]["todo"], name)
        instances = {i["name"] for i in report["instances"] if not i["todo"]}
        self.assertTrue({"pack__Problem", "choose__u32"} <= instances)
        self.assertFalse(any(name.startswith("two__") for name in instances))
        tests = ["namespace baport"]
        for branch, row in enumerate(cases):
            count, kind, *values = row.split()
            if kind == "ok":
                pattern = f".Ok({values[0]})"
            else:
                code, payload = values
                if kind == "text":
                    payload = json.dumps(payload, ensure_ascii=False)
                pattern = ".Err(e)"
            for callee in ["choose<u32>", "choose__u32", "run", "relay"]:
                arg = "move 31u32" if callee == "choose<u32>" else "31u32"
                tests.extend([
                    f'test "{callee} branch {branch}" {{',
                    "let n = 10u32",
                    f"let result = try {callee}({arg}, {branch}, mut n)",
                    f"assert n == {count}",
                    f"match result {{ {pattern} => {{",
                ])
                if kind != "ok":
                    tests.extend([
                        f"assert e.value.code == {code}",
                        "match e.value.cause {",
                        f".Some(.AsProblem {{ value: .{kind.title()} {{ field0: v }} }}) => {{ assert v == {payload} }},",
                        "_ => { assert false } }",
                    ])
                tests.append("}, _ => { assert false } } }")
        (output / "select_test.blood").write_text("\n".join(tests))
        native = subprocess.check_output(
            ["blood", "test", "--json", "--engine", "native", "--db", self.root / "native"],
            cwd=output, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
        )
        result = json.loads(native)
        for key in ["picked", "executed", "passed"]:
            self.assertEqual(result[key], 12)
        for key in ["listed", "failed", "skipped", "refused"]:
            self.assertEqual(result[key], 0)

    def test_io_errors(self):
        source = self.root / "io.rs"
        source.write_text("""
use std::io;
enum Failure { Io(io::Error), Missing(String), Invalid(&'static str) }
fn eof() -> io::Error { io::Error::new(io::ErrorKind::UnexpectedEof, "end") }
fn checked(n: u32) -> Result<u32, Failure> {
    let source = if n & 1 == 0 { Some(n & 31) } else { None };
    source.ok_or_else(|| Failure::Missing(String::from("missing")))
}
fn data(n: u32) -> io::Result<u32> {
    let bytes = [11u8, 23u8];
    let value = *bytes.get((n & 3) as usize).ok_or_else(eof)?;
    Ok(value as u32)
}
pub fn eager(n: u32) -> u32 {
    let mut log = 1u32;
    let option = if n & 1 == 0 { Some(n & 31) } else { None };
    let result = ({ log += 1; option }).ok_or({ log *= 3; Failure::Invalid("bad") });
    let value = match result { Ok(v) => v, Err(e) => match e { Failure::Invalid(m) => m.len() as u32, _ => 99 } };
    log * 100 + value
}
pub fn lazy(n: u32) -> u32 {
    let mut log = 1u32;
    let option = if n & 1 == 0 { Some(17) } else { None };
    let result = ({ log += 1; option }).ok_or_else(|| {
        log *= 3;
        Failure::Missing(String::from("four"))
    });
    let value = match result { Ok(v) => v, Err(e) => match e { Failure::Missing(m) => m.len() as u32, _ => 99 } };
    log * 100 + value
}
pub fn wrapped(n: u32) -> u32 {
    match checked(n) { Ok(v) => v, Err(e) => match e { Failure::Missing(s) => s.len() as u32, _ => 99 } }
}
pub fn bytes(n: u32) -> u32 {
    match data(n) { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::UnexpectedEof { 70 } else { 80 } }
}
pub fn kind(n: u32) -> u32 {
    let o = if n & 1 == 0 { Some(2) } else { None };
    let r = o.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad"));
    match r { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::InvalidData { 70 } else { 80 } }
}
pub fn eager_kind(n: u32) -> u32 {
    let o = if n & 1 == 0 { Some(72) } else { None };
    match o.ok_or(io::Error::other("bad")) { Ok(v) => v, Err(e) => if e.kind() == io::ErrorKind::Other { 70 } else { 80 } }
}
fn required<T: Copy>(item: Option<T>) -> io::Result<T> {
    item.ok_or_else(eof)
}
pub fn generic(n: u32) -> u32 {
    let option = if n & 1 == 0 { Some(n & 15) } else { None };
    match required(option) { Ok(v) => v, Err(_) => 70000 }
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["eager", "lazy", "wrapped", "bytes", "kind", "eager_kind", "generic"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        for path in port.glob("*.blood"):
            if path.is_file():
                self.assertNotIn("assert false", path.read_text())
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic ok_or_else" {
    let good: Option<u16> = .Some(900u16)
    let bad: Option<u16> = .None
    assert required(good)? == 900
    let missing = match (try required(bad)) {
        .Ok(_) => false,
        .Err(e) => e.value.kind == BaIoErrorKind.UnexpectedEof
    }
    assert missing
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_move_only_ok_or_else_payloads(self):
        source = self.root / "move_only.rs"
        source.write_text("""
pub struct Value(pub Vec<u8>);
pub struct Error(pub Vec<u8>);
pub struct DropError(pub Vec<u8>);
impl Drop for DropError {
    fn drop(&mut self) { std::io::Write::write_all(&mut std::io::stderr(), b"drop").ok(); }
}

fn convert<T>(item: Option<T>, code: u8) -> Result<T, Error> {
    item.ok_or_else(|| Error(vec![code]))
}

pub fn direct(n: u32) -> u32 {
    let item = if n & 1 == 0 { Some(Value(vec![n as u8, 2])) } else { None };
    match convert(item, 9) {
        Ok(v) => v.0.len() as u32,
        Err(e) => e.0.len() as u32 + 100,
    }
}
pub fn eager_allowed(item: Option<u32>, error: Error) -> Result<u32, Error> {
    item.ok_or(error)
}
pub fn eager_drop_blocked(item: Option<u32>, error: DropError) -> Result<u32, DropError> {
    item.ok_or(error)
}
pub fn lazy_effect(n: u32) -> u32 {
    let mut log = 1u32;
    let item = if n & 1 == 0 { Some(Value(vec![7])) } else { None };
    let result = ({ log += 1; item }).ok_or_else(|| {
        log *= 3;
        Error(vec![9, log as u8])
    });
    let value = match result {
        Ok(v) => v.0[0] as u32,
        Err(e) => e.0.len() as u32,
    };
    log * 100 + value
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertIsNone(items["direct"]["todo"])
        self.assertIsNone(items["lazy_effect"]["todo"])
        self.assertIsNone(items["eager_allowed"]["todo"])
        self.assertIsNotNone(items["eager_drop_blocked"]["todo"])
        self.assertCountEqual(report["verified_symbols"], ["direct", "lazy_effect"])
        with (port / "module.blood").open("a") as module:
            module.write("""
test "generic move-only ok_or_else" {
    let good: Option<u16> = .Some(900u16)
    let bad: Option<u16> = .None
    assert convert(good, 3u8)? == 900
    let correct = match (try convert(bad, 4u8)) {
        .Ok(_) => false,
        .Err(e) => e.value.field0.len() == 1 && e.value.field0[0] == 4u8
    }
    assert correct
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        native = subprocess.run(
            ["blood", "test", "generic move-only ok_or_else", "--engine", "native", "--db", self.root / "move-only.db", "--json"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        native_data = json.loads(native.stdout)
        self.assertEqual(native_data["executed"], 1)
        self.assertEqual(native_data["passed"], 1)

    def test_eager_error_constructor_and_cached_tuple_key(self):
        source = self.root / "eager.rs"
        source.write_text("""
use std::io;
enum Failure { Io(io::Error), Invalid(u32) }
struct Code(u32);
fn invalid(code: u32) -> Failure { Failure::Invalid(code) }
impl From<Code> for Failure {
    fn from(value: Code) -> Self { invalid(value.0) }
}
fn select(values: Vec<u32>, count: &mut u32) -> Result<u32, Failure> {
    values.into_iter().rev().max_by_key(|v| (*v % 3, *v % 2))
        .ok_or(Code({ *count += 1; *count }).into())
}
pub fn probe(n: u32) -> u32 {
    let values = if n == 0 { vec![] } else { vec![n, 5, 11, 2] };
    let mut count = 40;
    let value = match select(values, &mut count) {
        Ok(v) => v,
        Err(e) => match e { Failure::Invalid(v) => v, _ => 0 },
    };
    value ^ count
}
fn passthrough(e: io::Error) -> Failure { Failure::Io(e) }
fn escape(e: io::Error, flag: bool) -> Failure {
    Failure::Invalid(if flag { return Failure::Io(e) } else { 0 })
}
fn labelled(e: io::Error, flag: bool) -> Failure {
    'out: { if flag { break 'out Failure::Io(e); } Failure::Invalid(0) }
}
fn opaque(o: Option<u32>, e: io::Error) -> Result<u32, Failure> {
    o.ok_or(passthrough(e))
}
fn early(o: Option<u32>, e: io::Error, flag: bool) -> Result<u32, Failure> {
    o.ok_or(escape(e, flag))
}
fn jump(o: Option<u32>, e: io::Error, flag: bool) -> Result<u32, Failure> {
    o.ok_or(labelled(e, flag))
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        for name in ["opaque", "early", "jump"]:
            self.assertEqual(items[name]["todo"], "non-cloneable or borrowed ok_or", name)
        self.assertIsNone(items["select"]["todo"])
        self.assertIn("probe", report["verified_symbols"])

    def test_reject_opaque_errors_and_mutable_payloads(self):
        source = self.root / "invalid_io.rs"
        source.write_text("""
use std::io;
enum Failure { Io(io::Error), Invalid(&'static str) }
fn eager_input(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or(e) }
fn eager_enum(o: Option<u32>, e: io::Error) -> Result<u32, Failure> { o.ok_or(Failure::Io(e)) }
fn eager_unknown(o: Option<u32>, e: Failure) -> Result<u32, Failure> { o.ok_or(e) }
fn moved(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or_else(move || e) }
fn borrowed(o: Option<&mut u32>) -> io::Result<&mut u32> { o.ok_or_else(|| io::Error::other("bad")) }
fn custom(o: Option<u32>, e: io::Error) -> io::Result<u32> { o.ok_or(io::Error::other(e)) }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 6)
        for name in ["eager_input", "eager_enum", "eager_unknown", "moved", "borrowed"]:
            self.assertEqual(items[name]["todo"], "non-cloneable or borrowed ok_or", name)
        self.assertEqual(items["custom"]["todo"], "non-text io error payload")

    def test_take_slot(self):
        source = self.root / "slot.rs"
        source.write_text("""
struct Arena { slots: Vec<Option<Event>>, free: Vec<usize> }
struct Event { number: u32, name: String }
impl Arena {
    fn remove(&mut self, id: usize) -> Option<Event> {
        let c = self.slots.get_mut(id).and_then(|s| s.take());
        if c.is_some() { self.free.push(id); }
        c
    }
}
pub fn remove(n: u32) -> u32 {
    let mut a = Arena { slots: Vec::new(), free: Vec::new() };
    a.slots.push(Some(Event { number: n & 31, name: String::from("café") }));
    a.slots.push(None);
    let i = (n & 3) as usize;
    let v = match a.remove(i) { Some(x) => x.number + x.name.len() as u32, None => 99 };
    let twice = a.remove(i).is_some();
    v + 100 * a.free.len() as u32 + 1000 * a.slots[0].is_some() as u32 + 10000 * twice as u32
}
pub fn indexed(n: u32) -> u32 {
    let mut a = [Some(75000u32), None, Some(n & 31)];
    let mut count = 0u32;
    let hit = a.get_mut({ count += 1; (n & 3) as usize }).and_then(Option::take);
    count * 100000 + hit.unwrap_or(99) + 100 * a[0].is_some() as u32 + 1000 * a[2].is_some() as u32
}
fn pop<T: Copy>(a: &mut [Option<T>], i: usize) -> Option<T> {
    a.get_mut(i).and_then(|slot| slot.take())
}
pub fn borrowed(n: u32) -> u32 {
    let mut a = [Some(41), None];
    let i = (n & 3) as usize;
    pop(&mut a, i).unwrap_or(15) + 100 * a[0].is_some() as u32
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port, "--verify", "--edges")
        self.assertEqual({name: f["todo"] for name, f in items.items() if f["todo"]}, {})
        symbols = ["remove", "indexed", "borrowed"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 32 * len(symbols))
        module = port / "module.blood"
        self.assertNotIn("assert false", module.read_text())
        with module.open("a") as out:
            out.write("""
test "take mutates only the selected slot" {
    let slots: [Option<u16>; 2] = [Option<u16>.Some(900u16), Option<u16>.Some(27u16)]
    assert !pop(mut slots, 2).is_some()
    assert pop(mut slots, 1) == Option<u16>.Some(27u16)
    assert !pop(mut slots, 1).is_some()
    assert slots[0] == Option<u16>.Some(900u16)
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_reject_other_mutable_callbacks(self):
        source = self.root / "invalid_slot.rs"
        source.write_text("""
struct Slot(Option<u32>);
impl Slot {
    fn take(&mut self) -> Option<u32> { self.0 }
}
fn custom(a: &mut [Slot]) -> Option<u32> { a.get_mut(0).and_then(|s| s.take()) }
fn other(a: &mut [Option<u32>], b: &mut Option<u32>) -> Option<u32> {
    a.get_mut(0).and_then(|_| b.take())
}
fn effect(a: &mut [Option<u32>], log: &mut u32) -> Option<u32> {
    a.get_mut(0).and_then(|s| { *log += 1; s.take() })
}
fn escaped<'a>(a: &mut [Option<&'a mut u32>]) -> Option<&'a mut u32> {
    a.get_mut(0).and_then(Option::take)
}
fn nested(a: &mut [Option<u32>]) -> Option<u32> {
    a.get_mut(0..1).and_then(|s| s[0].take())
}
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 5)
        for name in ["custom", "other", "effect", "nested"]:
            self.assertEqual(items[name]["todo"], "borrowed Option callback", name)
        self.assertIsNotNone(items["escaped"]["todo"])

    def test_empty_slice_fallback(self):
        source = self.root / "fallback.rs"
        source.write_text("""
fn tail<T: Copy>(a: &[T], start: usize) -> usize {
    a.get(start..).unwrap_or(&[]).len()
}
pub fn rest(n: u32) -> u32 {
    let a = [1u8, 3, 5];
    tail(&a, (n & 7) as usize) as u32
}
pub fn ordered(n: u32) -> u32 {
    let a = [42u32, 41, 43];
    let mut count = 0;
    let s = a.get({count += 1; (n & 7) as usize}..).unwrap_or(&[]);
    count * 100 + if s.is_empty() { 5 } else { s[0] }
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["rest", "ordered"])
        self.assertEqual(report["verified_samples"], 64)
        with (port / "module.blood").open("a") as out:
            out.write("""
test "generic empty slice fallback" {
    let a: [u16; 3] = [1u16, 2u16, 3u16]
    assert tail(a, 1) == 2
    assert tail(a, 3) == 0
    assert tail(a, 4) == 0
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_empty_slice_cannot_escape(self):
        source = self.root / "escape.rs"
        source.write_text("""
fn escape(a: &[u32]) -> &[u32] { a.get(3..).unwrap_or(&[]) }
fn store<'a>(a: &'a [u32], out: &mut &'a [u32]) { *out = a.get(3..).unwrap_or(&[]); }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["blocked"], 2)
        for name in ["escape", "store"]:
            self.assertIsNotNone(items[name]["todo"], name)

    def test_recursive_phantom_id(self):
        source = self.root / "marker.rs"
        source.write_text("""
use std::marker::PhantomData;
struct Id<T> { raw: u32, marker: PhantomData<fn() -> T> }
impl<T> Copy for Id<T> {}
impl<T> Clone for Id<T> { fn clone(&self) -> Self { *self } }
struct Node { next: Option<Id<Node>> }
fn last(nodes: &[Id<Node>]) -> u32 {
    let id = *nodes.last().unwrap();
    id.raw
}
pub fn run(n: u32) -> u32 {
    let item: Id<Node> = Id { raw: n & 31, marker: PhantomData };
    let o = Some(&item);
    let x = o.expect("exists");
    x.raw + o.unwrap().raw + last(&[item]) + item.raw
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertEqual(report["verified_samples"], 32)
        with (port / "module.blood").open("a") as out:
            out.write("""
test "recursive marker reused after extraction" {
    let id: Id<BaMarker_Node> = Id<BaMarker_Node> { raw: 81234, marker: () }
    assert last([id]) == 81234
    assert Id_T__clone(id).raw == id.raw
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_phantom_specialization_keeps_stored_arguments(self):
        source = self.root / "arena.rs"
        source.write_text("""
use std::marker::PhantomData;
pub struct Key<T> { index: u32, tag: PhantomData<fn() -> T> }
impl<T> Copy for Key<T> {}
impl<T> Clone for Key<T> { fn clone(&self) -> Self { *self } }
impl<T> Key<T> {
    fn new(index: u32) -> Self { Key { index, tag: PhantomData } }
    fn read(self) -> u32 { self.index }
}
pub struct Arena<T> { data: Vec<T>, free: Vec<u32> }
impl<T> Arena<T> {
    fn insert(&mut self, element: T) -> Key<T> {
        if let Some(index) = self.free.pop() {
            self.data[index as usize] = element;
            Key::new(index)
        } else {
            self.data.push(element);
            Key::new((self.data.len() - 1) as u32)
        }
    }
    fn release(&mut self, key: Key<T>) {
        assert!(!self.free.contains(&key.index));
        self.free.push(key.index)
    }
}
pub struct A { payload: Vec<u32>, other: Option<Key<A>> }
pub struct B { payload: Vec<u32> }
fn transfer<T, U>(src: &mut Arena<T>, dst: &mut Arena<U>, key: Key<T>, data: U) -> Option<Key<U>> {
    src.release(key);
    Some(dst.insert(data))
}
pub fn probe(value: u8) -> u32 {
    let mut a = Arena { data: vec![], free: vec![] };
    let mut b = Arena { data: vec![], free: vec![] };
    let first = a.insert(A { payload: vec![1], other: None });
    let second = a.insert(A { payload: vec![2], other: Some(first) });
    let chosen = if value % 2 == 0 { first } else { second };
    let third = transfer(&mut a, &mut b, chosen, B { payload: vec![value as u32] }).unwrap();
    let fourth = a.insert(A { payload: vec![8], other: Some(chosen) });
    let v = b.data[third.read() as usize].payload[0];
    v + 1000 * a.data[0].payload[0] + 100 * a.data[1].payload[0] + fourth.read()
}

pub struct Bad { n: std::cell::Cell<u32> }
pub struct Dropping(u32);
impl Drop for Dropping { fn drop(&mut self) { panic!("observed") } }
pub fn bad(a: &mut Arena<Bad>, b: Bad) -> Key<Bad> { a.insert(b) }
pub fn dropping(a: &mut Arena<Dropping>, b: Dropping) -> Key<Dropping> { a.insert(b) }
""")
        report, items = self.translate(
            source, self.root / "port", "--verify", "--edges", "--count", "256"
        )
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 256)
        self.assertIsNone(items["transfer"]["todo"])
        self.assertIsNone(items["probe"]["todo"])
        self.assertIsNotNone(items["bad"]["todo"])
        self.assertIsNotNone(items["dropping"]["todo"])
        concrete = {item["name"] for item in report["instances"] if not item["todo"]}
        self.assertTrue({"transfer__A_B", "Arena_T__insert__A", "Arena_T__insert__B",
                         "Arena_T__release__A"} <= concrete)

        port = self.root / "port"
        with (port / "module.blood").open("a") as out:
            out.write("""
test "generic transfer and slot reuse" {
    let a = Arena<u32> { data: [], free: [] }
    let b = Arena<u8> { data: [], free: [] }
    let original = Arena_T__insert<u32>(mut a, 77u32)
    let k = transfer<u32, u8>(mut a, mut b, original, 8u8)
    assert match k { .Some(id) => Key_T__read<u8>(id) == 0, .None => false }
    assert a.free.len() == 1 && b.data[0] == 8
    let again = Arena_T__insert<u32>(mut a, 11u32)
    assert Key_T__read<u32>(again) == 0 && a.data.len() == 1 && a.data[0] == 11
}
""")
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port, check=True, capture_output=True, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
        )
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_phantom_marker_does_not_hide_fields_or_drop(self):
        source = self.root / "marker_reject.rs"
        source.write_text("""
use std::{cell::Cell, marker::PhantomData, rc::Rc, sync::Arc};
struct Node { next: Option<Box<Node>> }
struct State<T> { raw: Cell<u32>, marker: PhantomData<T> }
struct Guard<T> { raw: u32, marker: PhantomData<T> }
impl<T> Drop for Guard<T> { fn drop(&mut self) { println!("dropped"); } }
fn cell(o: Option<&State<Node>>) -> u32 { o.unwrap().raw.get() }
fn guard(o: Option<&Guard<Node>>) -> u32 { o.unwrap().raw }
fn shared(o: Option<Rc<u32>>) -> Rc<u32> { o.unwrap() }
fn atomic(o: Option<Arc<u32>>) -> Arc<u32> { o.unwrap() }
pub fn baseline(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        for name in ["cell", "guard", "shared", "atomic"]:
            self.assertIsNotNone(items[name]["todo"], name)

    def test_split_first_shared_slice(self):
        source = self.root / "parts.rs"
        source.write_text("""
use std::io;
fn read(data: &[u8], failures: &mut u32) -> io::Result<u32> {
    let (&b, rest) = data.split_first().ok_or_else(|| {
        *failures += 1;
        io::Error::other("short")
    })?;
    Ok(b as u32 + rest.len() as u32 * 100)
}
fn first<T: Copy>(data: &[T], default: T) -> T {
    match data.split_first() { Some((v, _)) => *v, None => default }
}
pub fn parse(n: u32) -> u32 {
    let bytes = [11u8, 21, 31];
    let mut failures = 0u32;
    let result = read(&bytes[(n & 3) as usize..], &mut failures);
    let output = match result { Ok(v) => v, Err(_) => 900 };
    output + failures * 1000
}
pub fn ordered(n: u32) -> u32 {
    let a = [4u32, 5, 70000];
    let mut calls = 0u32;
    let pair = ({ calls += 1; &a[(n & 3) as usize..] }).split_first();
    let v = match pair {
        Some((head, rest)) => *head + first(rest, 92),
        None => 700,
    };
    calls * 100000 + v + a[0]
}
pub fn single(n: u32) -> u32 {
    let a = [n, 2, 3];
    let count = a.split_first().is_some() as u32;
    count + a[1]
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["parse", "ordered", "single"])
        self.assertEqual(report["verified_samples"], 96)
        for file in ["port.blood", "module.blood"]:
            self.assertNotIn("assert false", (port / file).read_text())
        with (port / "module.blood").open("a") as out:
            out.write("""
test "first and empty tail" {
    let a: [u16; 2] = [722u16, 1u16]
    assert first(a, 42u16) == 722
    assert first(a[1..], 42u16) == 1
    assert first(a[2..], 42u16) == 42
    assert parse(2) == 31
    assert parse(3) == 1900
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_split_first_rejects_escaping_and_observable_borrows(self):
        self.check_rejected_split("split_first")

    def test_split_last_rejects_escaping_and_observable_borrows(self):
        self.check_rejected_split("split_last")

    def check_rejected_split(self, method):
        source = self.root / "parts_reject.rs"
        source.write_text("""
use std::cell::Cell;
struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { println!("dropped"); } }
fn cells(a: &[Cell<u32>]) -> bool { a.split_first().is_some() }
fn drops(a: &[Guard]) -> bool { a.split_first().is_some() }
fn escape(a: &[u8]) -> Option<(&u8, &[u8])> { a.split_first() }
fn cursor(data: &mut &[u8]) -> Option<u8> {
    let (&b, rest) = data.split_first()?;
    *data = rest;
    Some(b)
}
fn mutate(a: &mut [u8]) -> bool { a.split_first_mut().is_some() }
fn identity(a: &[u8]) -> bool {
    match a.split_first() { Some((v, _)) => std::ptr::eq(v, &a[0]), None => false }
}
pub fn baseline(n: u32) -> u32 { n }
""".replace("split_first", method))
        _, items = self.translate(source, self.root / "port")
        for name in ["escape", "cursor"]:
            self.assertEqual(items[name]["todo"], f"escaping {method} view")
        for name in ["cells", "drops", "mutate", "identity"]:
            self.assertIsNotNone(items[name]["todo"], name)

    def test_split_last_order_bounds_and_error(self):
        source = self.root / "last.rs"
        source.write_text("""
fn end<T: Copy>(a: &[T], default: T) -> T {
    match a.split_last() { Some((v, _)) => *v, None => default }
}
fn read(a: &[u32], effects: &mut u32) -> Result<u32, u32> {
    let (&last, prefix) = ({ *effects += 1; a }).split_last().ok_or_else(|| {
        *effects = *effects * 10 + 2;
        901u32
    })?;
    Ok(last + 100 * prefix.len() as u32 + end(prefix, 83))
}
pub fn checked(n: u32) -> u32 {
    let a = [1u32, 4, 70001];
    let mut trace = 0u32;
    let val = match read(&a[..(n & 3) as usize], &mut trace) { Ok(v) => v, Err(e) => e };
    trace * 100000 + val + a[1]
}
pub fn back(n: u32) -> u32 {
    let a = [1u32, 4, 70001];
    let mut effects = 0u32;
    let s = &a[(n & 3) as usize..];
    let result = ({effects += 1; s}).split_last().ok_or({ effects *= 3; 99u32 });
    let value = match result {
        Ok((v, prefix)) => *v + end(prefix, 75),
        Err(error) => error,
    };
    effects * 100000 + value
}
pub fn reuse(n: u32) -> u32 {
    let mut v = Vec::new();
    v.push(501u32);
    v.push(n & 31);
    let score = match v.split_last() { Some((x, rest)) => *x + rest[0], None => 0 };
    v[0] += 1;
    score + v[0]
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["checked", "back", "reuse"])
        self.assertEqual(report["verified_samples"], 96)
        for file in ["port.blood", "module.blood"]:
            self.assertNotIn("assert false", (port / file).read_text())
        with (port / "module.blood").open("a") as out:
            out.write("""
test "last and empty prefix" {
    let a: [u16; 2] = [713u16, 911u16]
    assert end(a, 51u16) == 911
    assert end(a[0..1], 51u16) == 713
    assert end(a[0..0], 51u16) == 51
    assert checked(0) == 1200905
    assert checked(1) == 100088
    assert checked(3) == 170209
    assert back(3) == 300099
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_split_at_checked_bounds_and_evaluation(self):
        source = self.root / "mid.rs"
        source.write_text("""
fn lengths<T: Copy>(a: &[T], i: usize) -> usize {
    match a.split_at_checked(i) { Some((l, r)) => l.len() * 100 + r.len(), None => 777 }
}
fn region(code_units: &[u8], region_len: usize) -> Result<u32, u32> {
    let Some((head, tail)) = code_units.split_at_checked(region_len) else {
        return Err(711);
    };
    let first = if head.is_empty() { 0 } else { head[0] as u32 };
    let second = if tail.is_empty() { 0 } else { tail[0] as u32 };
    Ok(first * 1000 + second)
}
pub fn parse(n: u32) -> u32 {
    let a = [11u8, 21, 31];
    let i = if n & 4 != 0 { usize::MAX } else { (n & 3) as usize };
    let value = match region(&a, i) { Ok(score) => score, Err(e) => e };
    value + lengths(&a, i) as u32
}
fn checked(a: &[u32], n: u32, trace: &mut u32) -> Result<u32, u32> {
    let (left, right) = ({ *trace += 1; a }).split_at_checked({
        *trace = *trace * 10 + 2;
        if n & 8 != 0 { return Err(900); }
        (n & 7) as usize
    }).ok_or_else(|| { *trace = *trace * 10 + 3; 901u32 })?;
    Ok(left.len() as u32 * 100 + right.len() as u32)
}
pub fn ordered(n: u32) -> u32 {
    let mut trace = 0u32;
    let a = [14u32, 34, 44];
    let result = match checked(&a, n, &mut trace) { Ok(v) => v, Err(e) => e };
    trace * 1000 + result
}
pub fn rebind(n: u32) -> u32 {
    let a = [71000u32, 11000, 93];
    let b = [17u32, 35, 41];
    let mut data = &a[..];
    let pair = data.split_at_checked({ data = &b[..]; (n & 3) as usize });
    let value = match pair {
        Some((left, right)) => if left.len() > 0 { left[0] } else { right[0] },
        None => 90,
    };
    value + data[0]
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["parse", "ordered", "rebind"])
        self.assertEqual(report["verified_samples"], 96)
        for file in ["port.blood", "module.blood"]:
            self.assertNotIn("assert false", (port / file).read_text())
        with (port / "module.blood").open("a") as out:
            out.write("""
test "immutable split boundaries" {
    let a: [u16; 3] = [12u16, 15u16, 18u16]
    assert lengths(a, 0) == 3
    assert lengths(a, 1) == 102
    assert lengths(a, 3) == 300
    assert lengths(a, 4) == 777
    assert lengths(a, 18446744073709551615u64) == 777
    assert lengths(a[0..0], 0) == 0
    assert lengths(a[0..0], 1) == 777
    assert parse(1) == 11123
    assert ordered(3) == 12300
    assert ordered(4) == 123901
    assert ordered(8) == 12900
    assert rebind(0) == 71017
    assert rebind(3) == 71017
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=port, check=True)

    def test_split_at_checked_rejects_mutable_or_escaping_views(self):
        source = self.root / "mid_reject.rs"
        source.write_text("""
use std::cell::Cell;
struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { println!("dropped"); } }
fn cells(a: &[Cell<u32>]) -> bool { a.split_at_checked(1).is_some() }
fn drops(a: &[Guard]) -> bool { a.split_at_checked(1).is_some() }
fn escape(a: &[u8]) -> Option<(&[u8], &[u8])> { a.split_at_checked(1) }
fn store<'a>(a: &'a [u8], out: &mut &'a [u8]) {
    if let Some((_, tail)) = a.split_at_checked(1) { *out = tail; }
}
fn mutable(a: &mut [u8]) -> bool { a.split_at_checked(1).is_some() }
fn mutate(a: &mut [u8]) -> bool { a.split_at_mut_checked(1).is_some() }
fn nested(a: &[&u8]) -> bool { a.split_at_checked(1).is_some() }
fn text(a: &str) -> bool { a.split_at_checked(1).is_some() }
fn identity(a: &[u8]) -> bool {
    match a.split_at_checked(1) { Some((v, _)) => std::ptr::eq(v, &a[..1]), None => false }
}
pub fn baseline(n: u32) -> u32 { n }
""")
        _, items = self.translate(source, self.root / "port")
        for name in ["escape", "store"]:
            self.assertEqual(items[name]["todo"], "escaping split_at_checked view")
        self.assertEqual(items["mutable"]["todo"], "mutable split_at_checked receiver")
        for name in ["cells", "drops", "mutate", "nested", "text", "identity"]:
            self.assertIsNotNone(items[name]["todo"], name)
