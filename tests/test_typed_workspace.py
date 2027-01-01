import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/blood-anything/scripts"

LOW = """
pub mod geom {
    #[derive(Clone, Copy)]
    pub struct Point { pub x: i32 }
    impl Point {
        pub fn inc(&mut self, v: i32) { self.x += v; }
        pub fn add_read(&mut self, v: i32) -> i32 { self.inc(v); self.x }
        pub fn read(&self) -> i32 { self.x }
    }
    thread_local! { static COUNT: std::cell::Cell<i64> = const { std::cell::Cell::new(3) }; }
    pub fn count() -> i64 { COUNT.with(|c| c.get()) }
    pub fn update(n: i64) { COUNT.with(|c| c.set(n)) }
    pub fn double(x: i32) -> i32 { x * 2 }
    pub fn mk(x: i32) -> Point { Point { x } }
    pub fn try_mk(x: i32) -> Result<Point, u32> { Ok(mk(checked(x)?)) }
    pub fn checked(x: i32) -> Result<i32, u32> {
        if x < 0 { Err(5) } else { Ok(x) }
    }
    pub fn ident<T>(x: T) -> T { x }
    pub fn text(value: impl Into<String>) -> String { value.into() }
    pub enum Fault {
        Diagnostic { message: String, class: &'static str },
        Other(i32),
        WithCause(std::rc::Rc<Fault>),
    }
    impl Fault {
        pub fn new(value: impl Into<String>) -> Self {
            Self::Diagnostic { message: value.into(), class: "runtime" }
        }
    }
    pub fn branch(early: bool, s: &str) -> Fault {
        if early { return Fault::new(s); }
        Fault::new(format!("late {s}"))
    }
    pub fn tagged<T: Copy>(_n: T, s: &str) -> Fault { branch(s.is_empty(), s) }
    pub fn specialized(s: &str) -> Fault { tagged(23u8, s) }
    pub fn validate(s: &str) -> Fault {
        assert!(!s.is_empty());
        Fault::new(s)
    }
    pub fn either(b: bool) -> Fault {
        if b { return Fault::Other(3); }
        Fault::new("diagnostic")
    }
    pub fn nested_return(b: bool) -> Fault {
        Fault::new(if b { return Fault::Other(4) } else { "text" })
    }
    #[allow(unconditional_recursion)]
    pub fn recurse() -> Fault { recurse() }
    pub fn retained(e: std::rc::Rc<Fault>) -> Fault { Fault::WithCause(e) }
    pub enum Drops { Message(String), Hidden(std::rc::Rc<()>) }
    impl Drop for Drops { fn drop(&mut self) { update(1337); } }
    pub fn drops(s: String) -> Drops { Drops::Message(s) }
    pub struct Counter { pub count: i32, pub hidden: std::rc::Rc<i32> }
    impl Counter {
        pub fn add(&mut self, n: i32) { self.count += n; }
    }
    pub struct Board { pub counter: Box<Counter> }
    pub fn current(b: &Board) -> i32 { b.counter.count }
    pub fn unhandled() -> usize { std::process::id() as usize }
}
"""

MID = """
use renamed::geom::*;
pub use renamed::geom::{Board, Counter};
pub use renamed::geom::Fault;
pub fn fault(s: &str) -> Fault { Fault::new(s) }
pub fn owned_fault(s: String) -> Fault { Fault::new(s) }
pub fn validate(s: &str) -> Fault { renamed::geom::validate(s) }
pub fn selected(b: bool, s: &str) -> Fault {
    if b { fault(s) } else { specialized(s) }
}
pub fn updated(n: i64) -> Fault { update(n); Fault::new("updated") }
pub fn wrong_variant(b: bool) -> Fault { either(b) }
pub fn bad_witness() -> Fault { Fault::new(Prefix) }
pub fn hidden_input(e: Fault) -> Fault { e }
pub fn discard(s: &str) -> i32 { let _ = fault(s); 3 }
pub fn tick(n: i64) -> i64 {
    let old = count();
    update(old + n);
    old
}
pub fn borrowed(s: &str) -> usize { text(s).len() + s.len() }
pub fn owned(s: String) -> String { text(s) }
pub struct Prefix;
impl From<Prefix> for String {
    fn from(_: Prefix) -> String { "custom".to_string() }
}
pub fn custom() -> String { text(Prefix) }
pub fn bump(c: &mut Counter) -> i32 { c.add(2); c.count }
pub fn nested(b: &mut Board) -> i32 { b.counter.add(3); current(b) }
pub fn nested_hidden(b: &Board) -> i32 { *b.counter.hidden }
pub fn hidden(c: &Counter) -> i32 { *c.hidden }
pub fn consume(c: Counter) -> i32 { c.count }
pub fn answer(x: i32) -> i32 {
    let mut p = mk(x);
    p.inc(3);
    double(p.read()) + ident(1)
}
pub fn point(x: i32) -> Point { Point { x } }
pub fn called(x: i32) -> Result<i32, u32> { Ok(try_mk(x)?.add_read(2)) }
pub fn wrong() -> usize { unhandled() }
"""

TOP = """
pub fn report(b: bool, s: &str) -> mid::Fault { mid::selected(b, s) }
pub fn validate(s: &str) -> mid::Fault { mid::validate(s) }
pub fn through(n: i64) -> mid::Fault { mid::updated(n) }
pub fn wrong_variant(b: bool) -> mid::Fault { mid::wrong_variant(b) }
pub fn advance(n: i64) -> i64 { mid::tick(n) }
pub fn again(c: &mut mid::Counter) -> i32 { mid::bump(c) + c.count }
pub use mid::nested;
pub fn double(x: i32) -> i32 { mid::answer(x) + mid::point(x).x }
pub fn forward(x: i32) -> Result<i32, u32> { mid::called(x) }
pub fn blocked() -> usize { mid::wrong() }
"""

ORACLE = r'''
fn main() {
    assert!(std::panic::catch_unwind(|| top::validate("")).is_err());
    println!("namespace baport\ntest \"linked workspace\" {{");
    println!("    provide {{ CounterLayer }} {{");
    for n in [6, -9, 0, 7] {
        println!("        assert ba_top.advance({n}i64) == {}i64", top::advance(n));
    }
    println!("    }}");
    for s in ["", "é", "猫", "one two"] {
        for (call, value) in [
            (format!("ba_low.geom__Fault_new<str>(move {s:?}.clone())"), mid::Fault::new(s)),
            (format!("ba_low.tagged<u8>(move 23u8, {s:?})"), mid::selected(false, s)),
            (format!("ba_low.tagged__u8(23u8, {s:?})"), mid::selected(false, s)),
            (format!("ba_mid.owned_fault(move {s:?}.clone())"), mid::owned_fault(s.to_string())),
            (format!("ba_top.report(true, {s:?})"), top::report(true, s)),
            (format!("ba_top.report(false, {s:?})"), top::report(false, s)),
        ] {
            let mid::Fault::Diagnostic { message, class } = value else { panic!() };
            println!("    assert (match {call} {{ .Diagnostic {{ message: m, class: c }} => m == {message:?} && c == {class:?} }})");
        }
    }
    let mid::Fault::Diagnostic { message, .. } = top::through(31) else { panic!() };
    println!("    provide {{ CounterLayer }} {{");
    println!("        assert (match ba_top.through(31i64) {{ .Diagnostic {{ message: m, class: _ }} => m == {message:?} }})");
    println!("        assert ba_low.count() == {}i64", mid::tick(0));
    println!("    }}");
    for s in ["", "é", "hello"] {
        println!("    assert ba_low.text<str>(move {s:?}.clone()) == {s:?}");
        println!("    assert ba_mid.borrowed({s:?}) == {}u64", mid::borrowed(s));
        println!("    assert ba_mid.owned(move {s:?}.clone()) == {:?}", mid::owned(s.to_string()));
    }
    for x in [-7, 0, 5] {
        let mut c = mid::Counter { count: x, hidden: std::rc::Rc::new(8) };
        println!("    let c{} = ba_low.CounterView {{ count: {x} }}", x + 7);
        println!("    assert ba_top.again(mut c{}) == {}", x + 7, top::again(&mut c));
        println!("    assert c{}.count == {}", x + 7, c.count);
        println!("    assert ba_top.double({x}) == {}", top::double(x));
        match top::forward(x) {
            Ok(v) => println!("    assert (match (try ba_top.forward({x})) {{ .Ok(v) => v == {v}, .Err(_) => false }})"),
            Err(e) => println!("    assert (match (try ba_top.forward({x})) {{ .Ok(_) => false, .Err(e) => e.value == {e} }})"),
        }
    }
    let mut b = mid::Board {
        counter: Box::new(mid::Counter { count: 1, hidden: std::rc::Rc::new(8) }),
    };
    println!("    let b = ba_low.BoardView {{ counter: ba_low.CounterView {{ count: 1 }} }}");
    println!("    assert ba_mid.nested(mut b) == {}", top::nested(&mut b));
    println!("    assert b.counter.count == {}", b.counter.count);
    println!("    assert ba_low.ident<i32>(move 10) == 10\n}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WorkspaceTranslation(unittest.TestCase):
    def test_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "Cargo.toml"
            manifest.write_text('[workspace]\nmembers = ["low", "mid", "top"]\nresolver = "2"\n')
            for name, code, dep in [
                ("low", LOW, ""),
                ("mid", MID, 'renamed = { path = "../low", package = "low" }'),
                ("top", TOP, 'mid = { path = "../mid" }'),
            ]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                    f'[dependencies]\n{dep}\n'
                )
                (package / "src/lib.rs").write_text(code)
            (root / "top/src/main.rs").write_text(ORACLE)
            (root / "low/build.rs").write_text("fn main() {}")
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "-p", "top"], cwd=root, text=True,
            )
            port = root / "out"
            subprocess.run(
                [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc", "--workspace", manifest, port],
                check=True, stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertIn('toolchain: "0.0.30"', (port / "package.blood").read_text())
            self.assertEqual(len(report["crates"]), 4)
            functions = {item["name"]: item for item in report["functions"]}
            self.assertEqual(functions["ba_low.mk"]["file"], "low/geom/mod.blood")
            self.assertIsNone(functions["ba_mid.answer"]["todo"])
            self.assertIsNone(functions["ba_mid.borrowed"]["todo"])
            self.assertIsNone(functions["ba_mid.owned"]["todo"])
            self.assertIsNone(functions["ba_mid.fault"]["todo"])
            self.assertIsNone(functions["ba_top.report"]["todo"])
            for name in ("ba_low.either", "ba_low.nested_return", "ba_low.recurse",
                         "ba_low.retained", "ba_low.drops", "ba_mid.wrong_variant",
                         "ba_mid.bad_witness", "ba_mid.hidden_input", "ba_mid.discard",
                         "ba_top.wrong_variant"):
                self.assertTrue(functions[name]["todo"], name)
            self.assertIsNone(functions["ba_top.double"]["todo"])
            self.assertIsNone(functions["ba_top.again"]["todo"])
            self.assertIsNone(functions["ba_mid.bump"]["todo"])
            self.assertIsNone(functions["ba_mid.nested"]["todo"])
            for name in ("ba_low.unhandled", "ba_mid.wrong", "ba_top.blocked",
                         "ba_mid.hidden", "ba_mid.consume", "ba_mid.nested_hidden", "ba_mid.custom"):
                self.assertTrue(functions[name]["todo"])
                self.assertNotIn(name, report["symbols"])
            self.assertIn("ba_low.Point", (port / "mid/mod.blood").read_text())
            service, = functions["ba_low.count"]["needs"]
            for name in ("ba_mid.tick", "ba_top.advance"):
                self.assertEqual(functions[name]["needs"], [f"ba_low.{service}"])
                self.assertIsNone(functions[name]["todo"])
            layer = f"""
layer CounterLayer: ba_low.{service} {{
    let state: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(3)
    fn get() -> i64 {{ state.load(.Acquire) }}
    fn set(value: i64) {{ state.store(value, .Release) }}
}}
"""
            (port / "linked_test.blood").write_text(oracle + layer)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native"],
                                    cwd=port, check=True, capture_output=True, text=True, env=env)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)
            trap = port / "variant_panic_test.blood"
            trap.write_text('test "invalid message" { let ignored = ba_top.validate("") }\n')
            result = subprocess.run(["blood", "test", "--engine", "native", "--db", root / "panic", trap],
                                    cwd=port, capture_output=True, text=True, env=env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("blood trap: assertion_failed", result.stdout + result.stderr)

    def test_rejected_body_fails_verification_without_rewriting_the_port(self):
        sys.path.insert(0, str(SCRIPTS))
        try:
            import cargo_workspace
        finally:
            sys.path.pop(0)
        good = dict(name="a.good", code="pub fn good() -> i32 { 1 }")
        bad = dict(name="a.bad", code="pub fn bad() -> i32 { true }")
        duplicate = dict(name="a.twice", code="pub fn twice(x: i32, x: i32) -> i32 { x }")
        caller = dict(name="b.user", code="pub fn user() -> i32 { a.bad() }", calls=["a.bad"])
        valid = dict(name="b.ok", code="pub fn ok() -> i32 { a.good() }", calls=["a.good"])
        groups = [("a/mod.blood", "a", [good, bad, duplicate]), ("b/mod.blood", "b", [caller, valid])]
        with tempfile.TemporaryDirectory() as tmp:
            port = Path(tmp) / "out"
            before = [block.copy() for _, _, blocks in groups for block in blocks]
            with self.assertRaisesRegex(ValueError, "syntax_error"):
                cargo_workspace.check_workspace(port, groups)
            self.assertEqual(before, [block for _, _, blocks in groups for block in blocks])
            groups[0][2].remove(duplicate)
            with self.assertRaisesRegex(ValueError, "type_mismatch"):
                cargo_workspace.check_workspace(port, groups)
            self.assertIn(bad["code"], (port / "a/mod.blood").read_text())
            self.assertIn(caller["code"], (port / "b/mod.blood").read_text())
            self.assertNotIn("todo", bad)
            self.assertNotIn("todo", caller)
            bad["code"] = "pub fn bad() -> i32 { 2 }"
            cargo_workspace.check_workspace(port, groups)
            subprocess.run(["blood", "check"], cwd=port, check=True)
