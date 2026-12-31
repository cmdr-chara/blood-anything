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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
NIGHTLY = "nightly-2026-10-01"

SOURCE = """
pub struct State<T> { pub data:T, pub n:u32 }
pub struct Loan<'a,T>(pub &'a mut State<T>);
pub trait Reader { type Failure; fn read(self) -> Result<u32, Self::Failure>; }
impl<T> Reader for &mut State<T> {
    type Failure = u32;
    fn read(self) -> Result<u32,u32> {
        self.n += 1;
        if self.n == 4 { Err(self.n) } else { Ok(self.n) }
    }
}
impl<T> Reader for Loan<'_,T> {
    type Failure = u32;
    fn read(self) -> Result<u32,u32> {
        self.0.n += 2;
        self.0.read()
    }
}
pub trait Visitor {
    type Output;
    fn consume<D: Reader>(self, d: D) -> Result<Self::Output,D::Failure>;
}
#[derive(Copy,Clone)]
pub struct Count { pub bias:u32 }
impl Visitor for Count {
    type Output=u32;
    fn consume<D: Reader>(self, d: D) -> Result<u32,D::Failure> {
        Ok(d.read()? + self.bias)
    }
}
pub fn run<T,V:Visitor>(s:&mut State<T>, v:V) -> Result<V::Output,u32> {
    if s.n == 9 { return Err(42); }
    v.consume(s)
}
pub fn wrapper<T,V:Visitor>(s:Loan<T>, v:V) -> Result<V::Output,u32> {
    v.consume(s)
}
pub fn field<T,V:Visitor>(s:Loan<T>, v:V) -> Result<V::Output,u32> {
    v.consume(s.0)
}
pub fn caller(s:&mut State<u32>, n:u32) -> Result<u32,u32> {
    run(s, Count{bias:n})
}

pub struct Guard<'a, T>(&'a mut State<T>);
impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) { self.0.n += 7; }
}
impl<T> Reader for Guard<'_, T> {
    type Failure = u32;
    fn read(self) -> Result<u32, u32> { self.0.read() }
}
pub fn guarded<T, V: Visitor>(s: Guard<T>, v: V) -> Result<V::Output, u32> {
    v.consume(s)
}
pub fn indirect<T, V: Visitor>(s: &mut State<T>, v: V) -> Result<V::Output, u32> {
    run(s, v)
}
pub fn changed<V: Visitor>(s: &mut State<u32>, v: V) -> Result<V::Output, u32> {
    run(s, v)
}
pub struct Outer<'a,T> { inner: &'a mut State<T> }
pub struct Inner<'a,T> { inner: &'a mut State<T> }
impl<'a,T> Outer<'a,T> {
    fn new(s: &'a mut State<T>) -> Self { Self { inner: s } }
    fn effect(s: &'a mut State<T>) -> Self { s.n += 5; Self { inner: s } }
}
impl<'a,T> Inner<'a,T> {
    fn new(s: &'a mut State<T>) -> Self { Self { inner: s } }
}
impl<T> Reader for Outer<'_,T> {
    type Failure = u32;
    fn read(self) -> Result<u32, u32> { self.inner.read() }
}
impl<T> Reader for Inner<'_,T> {
    type Failure = u32;
    fn read(self) -> Result<u32, u32> { self.inner.n += 2; self.inner.read() }
}
pub fn effect<T,V:Visitor>(s:&mut State<T>, v:V) -> Result<V::Output,u32> {
    v.consume(Outer::effect(s))
}
pub fn choose<T,V:Visitor>(s:&mut State<T>, v:V, outer:bool) -> Result<V::Output,u32> {
    if outer {
        let result = v.consume(Outer::new(s));
        s.n += 10;
        result
    } else {
        v.consume(Inner::new(s))
    }
}
pub fn forward<T,V:Visitor>(s:&mut State<T>, v:V, outer:bool) -> Result<V::Output,u32> {
    choose(s, v, outer)
}
pub struct Cursor<'a,T> { state: &'a mut State<T>, ready: bool }
pub fn advance<T,V:Visitor>(c:&mut Cursor<T>, v:V) -> Result<Option<V::Output>,u32> {
    if !c.ready { return Ok(None); }
    c.ready = false;
    Ok(Some(v.consume(&mut *c.state)?))
}
pub fn use_cursor(c:&mut Cursor<u32>, n:u32) -> Result<Option<u32>,u32> {
    advance(c, Count { bias: n })
}
pub fn redirect<'a,T>(c:&mut Cursor<'a,T>, other:&'a mut State<T>) {
    c.state = other;
}
pub fn leak<T>(state:&mut State<T>) -> Cursor<'_, T> {
    Cursor { state, ready: true }
}
pub struct Pair<'a,T> { pub left: &'a mut State<T>, pub right: &'a mut State<T>, pub ready: bool }
pub fn pair<T,V:Visitor>(p:&mut Pair<T>, v:V) -> Result<V::Output,u32> {
    v.consume(&mut *p.left)
}
pub struct GuardedCursor<'a,T> { state: &'a mut State<T>, ready: bool }
impl<T> Drop for GuardedCursor<'_,T> {
    fn drop(&mut self) { if self.ready { self.state.n += 1; } }
}
pub fn guarded_cursor<T,V:Visitor>(c:&mut GuardedCursor<T>, v:V) -> Result<V::Output,u32> {
    v.consume(&mut *c.state)
}
pub fn swap<'a,T>(c:&mut Cursor<'a,T>, other:&mut Cursor<'a,T>) {
    core::mem::swap(&mut c.state, &mut other.state);
}
"""

ORACLE = """
fn main() {
    for start in [0, 1, 3, 9] {
        let mut state = State { data: 5u32, n: start };
        let mut cursor = leak(&mut state);
        assert!(cursor.ready);
        cursor.ready = false;
        cursor.state.n += cursor.state.data;
        println!("leak {start} {} {}", cursor.ready, state.n);
        for case in ["advance", "advance_specialized", "use_cursor"] {
            let mut state = State { data: 5u32, n: start };
            let mut c = Cursor { state: &mut state, ready: start != 9 };
            let result = if case == "use_cursor" { use_cursor(&mut c, 13) }
                         else { advance(&mut c, Count { bias: 13 }) };
            assert!(!c.ready);
            let outcome = result.map(|x| x.unwrap_or(0)).unwrap_or_else(|e| 1000 + e);
            println!("{case} {start} {outcome} {}", state.n);
        }
        for case in ["run", "changed", "wrapper", "field", "specialized", "caller", "indirect",
                     "outer", "inner", "forward_outer", "forward_inner"] {
            let mut s = State {data: 5u32, n: start};
            let v = Count { bias: 13 };
            let result = match case {
                "run" | "specialized" => run(&mut s, v),
                "changed" => changed(&mut s, v),
                "wrapper" => wrapper(Loan(&mut s), v),
                "field" => field(Loan(&mut s), v),
                "caller" => caller(&mut s, 13),
                "indirect" => indirect(&mut s, v),
                "outer" => choose(&mut s, v, true),
                "inner" => choose(&mut s, v, false),
                "forward_outer" => forward(&mut s, v, true),
                "forward_inner" => forward(&mut s, v, false),
                _ => unreachable!(),
            };
            let outcome = result.unwrap_or_else(|err| 1000 + err);
            println!("{case} {start} {outcome} {}", s.n);
        }
    }
}
"""

WITNESS = """
namespace baport

fn outcome(move result: std.Result<u32, BaError0>) -> u32 {
    match result { .Ok(value) => value, .Err(error) => 1000 + error.value }
}

impl BaLoan_run_consume<State<u32>, std.Result<u32, u32>> for Count {
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {
        Count_consume___mut_State_u32_(visitor, mut input)
    }
}

impl BaLoan_advance_consume<State<u32>, std.Result<u32, u32>> for Count {
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {
        Count_consume___mut_State_u32_(visitor, mut input)
    }
}

impl BaLoan_field_consume<State<u32>, std.Result<u32, u32>> for Count {
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {
        Count_consume___mut_State_u32_(visitor, mut input)
    }
}

impl BaLoan_wrapper_consume<State<u32>, std.Result<u32, u32>> for Count {
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {
        match (try Loan_____T__read<u32>(mut input)) {
            .Ok(n) => .Ok(n + visitor.bias),
            .Err(e) => .Err(e.value)
        }
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup") and NIGHTLY in
    subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires native Blood and pinned rustc-dev",
)
class LoanOperations(unittest.TestCase):
    def test_returned_visitor_loan_must_be_the_input(self):
        source = SOURCE + """
pub fn same<T, V: Visitor>(s: Loan<T>, v: V) -> Result<(V::Output, Loan<T>), u32> {
    let value = match v.consume(&mut *s.0) {
        Ok(x) => x,
        Err(e) => return Err(e),
    };
    Ok((value, s))
}
pub fn early<T, V: Visitor>(s: Loan<T>, v: V) -> Result<(V::Output, Loan<T>), u32> {
    let value = match v.consume(&mut *s.0) {
        Ok(x) => x,
        Err(e) => return Err(e),
    };
    if s.0.n == 1 { return Ok((value, Loan(s.0))); }
    Ok((value, s))
}
pub fn stored<T, V: Visitor>(s: Loan<T>, v: V) -> Result<(V::Output, Loan<T>), u32> {
    let value = match v.consume(&mut *s.0) {
        Ok(x) => x,
        Err(e) => return Err(e),
    };
    let saved = Ok((value, s));
    saved
}
pub fn forward_pair<T, V: Visitor>(s: Loan<T>, v: V) -> Result<V::Output, u32> {
    same(s, v).map(|p| p.0)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path, port = root / "source.rs", root / "port"
            path.write_text(source)
            subprocess.run([*CLI, path, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["same"])
            for name in ("early", "stored", "forward_pair"):
                self.assertTrue(todos[name], name)
            subprocess.run(["blood", "check", "--db", root / "db"], cwd=port, check=True)

    def test_cursor_constructor_requires_inert_state(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE + """
impl<'a,T> Cursor<'a,T> {
    fn clean(state: &'a mut State<T>) -> Self { Self { ready: false, state } }
    fn computed(state: &'a mut State<T>) -> Self { Self { ready: state.n != 0, state } }
    fn changed(state: &'a mut State<T>) -> Self {
        state.n += 1;
        Self { state, ready: true }
    }
}
impl<T> Reader for Cursor<'_,T> {
    type Failure = u32;
    fn read(self) -> Result<u32,u32> { self.state.read() }
}

pub fn probe_clean<T,V:Visitor>(s:&mut State<T>, v:V) -> Result<V::Output,u32> {
    v.consume(Cursor::clean(s))
}

pub fn probe_computed<T,V:Visitor>(s:&mut State<T>, v:V) -> Result<V::Output,u32> {
    v.consume(Cursor::computed(s))
}

pub fn probe_changed<T,V:Visitor>(s:&mut State<T>, v:V) -> Result<V::Output,u32> {
    v.consume(Cursor::changed(s))
}
""")
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["probe_clean"])
            self.assertTrue(todos["probe_computed"])
            self.assertTrue(todos["probe_changed"])
            code = (port / "port.blood").read_text()
            self.assertRegex(code, r"BaLoan_probe_clean_consume_\d+\.invoke\(move v, mut s, false\)")
            subprocess.run(["blood", "check", "--db", root / "db"], cwd=port, check=True)

    def test_mutable_visitor_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("run", "wrapper", "field", "caller", "indirect", "choose", "forward", "run__u32_Count",
                         "Count_consume___mut_State_u32_", "advance", "advance__u32_Count", "use_cursor"):
                self.assertIsNone(todos[name], (name, todos[name]))
            self.assertIsNone(todos["leak"])
            for name in ("redirect", "pair", "guarded_cursor", "swap"):
                self.assertTrue(todos[name], name)
            self.assertTrue(todos["guarded"])
            self.assertIsNone(todos["changed"])
            self.assertTrue(todos["effect"])
            source.write_text(SOURCE + ORACLE)
            oracle = root / "oracle"
            subprocess.run(["rustc", f"+{NIGHTLY}", source, "-o", oracle], check=True)
            cases = subprocess.check_output([oracle], text=True).splitlines()
            self.assertEqual(len(cases), 60)
            tests = [WITNESS]
            code = (port / "port.blood").read_text()
            outer, inner = re.findall(r"(BaLoan_choose_consume_\d+)\.invoke", code)
            self.assertNotEqual(outer, inner)
            tests.append(f"""
impl {outer}<State<u32>, std.Result<u32, u32>> for Count {{
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {{
        Count_consume___mut_State_u32_(visitor, mut input)
    }}
}}
impl {inner}<State<u32>, std.Result<u32, u32>> for Count {{
    fn invoke(move visitor: Count, mut input: State<u32>) -> std.Result<u32, u32> {{
        match (try Inner_____T__read<u32>(mut input)) {{
            .Ok(n) => .Ok(n + visitor.bias),
            .Err(e) => .Err(e.value)
        }}
    }}
}}
""")
            for line in cases:
                name, start, outcome, end = line.split()
                if name == "leak":
                    tests.append(f"""
test "returned cursor from {start}" {{
    let owner = [State<u32> {{ data: 5, n: {start} }}]
    let cursor = leak<u32>(mut owner)
    assert cursor.ready
    cursor.ready = false
    cursor.state[0].n += cursor.state[0].data
    assert cursor.ready == {outcome}
    assert owner[0].n == {end}
}}
""")
                    continue
                if name in ("advance", "advance_specialized", "use_cursor"):
                    call = {
                        "advance": "advance<u32, u32, Count>(mut c, move Count { bias: 13 })",
                        "advance_specialized": "advance__u32_Count(mut c, Count { bias: 13 })",
                        "use_cursor": "use_cursor(mut c, 13)",
                    }[name]
                    tests.append(f"""
test "{name} from {start}" {{
    let s = State<u32> {{ data: 5, n: {start} }}
    let c = CursorView<u32> {{ state: s, ready: {str(start != '9').lower()} }}
    let value: u32 = match (try {call}) {{
        .Ok(.Some(n)) => n, .Ok(.None) => 0, .Err(e) => 1000 + e.value
    }}
    assert value == {outcome}
    assert c.state.n == {end}
    assert !c.ready
}}
""")
                    continue
                call = {
                    "caller": "caller(mut s, 13)",
                    "changed": "changed<u32, Count>(mut s, move Count { bias: 13 })",
                    "specialized": "run__u32_Count(mut s, Count { bias: 13 })",
                }.get(name, f"{name}<u32, u32, Count>(mut s, move Count {{ bias: 13 }})")
                if name.endswith(("outer", "inner")):
                    target = "forward" if name.startswith("forward") else "choose"
                    flag = "true" if name.endswith("outer") else "false"
                    call = f"{target}<u32, u32, Count>(mut s, move Count {{ bias: 13 }}, {flag})"
                tests.append(f"""
test "{name} from {start}" {{
    let s = State<u32> {{ data: 5, n: {start} }}
    assert outcome(move (try {call})) == {outcome}
    assert s.n == {end}
}}
""")
            (port / "dispatch_test.blood").write_text("\n".join(tests))
            native = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=60 passed=60 failed=0", output, output)
