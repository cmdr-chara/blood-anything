import json
import os
from pathlib import Path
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
"""

ORACLE = """
fn main() {
    for start in [0, 1, 3, 9] {
        for case in ["run", "wrapper", "field", "specialized", "caller"] {
            let mut s = State {data: 5u32, n: start};
            let v = Count { bias: 13 };
            let result = match case {
                "run" | "specialized" => run(&mut s, v),
                "wrapper" => wrapper(Loan(&mut s), v),
                "field" => field(Loan(&mut s), v),
                "caller" => caller(&mut s, 13),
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
    def test_mutable_visitor_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("run", "wrapper", "field", "caller", "run__u32_Count",
                         "Count_consume___mut_State_u32_"):
                self.assertIsNone(todos[name], name)
            self.assertTrue(todos["guarded"])
            self.assertTrue(todos["indirect"])
            source.write_text(SOURCE + ORACLE)
            oracle = root / "oracle"
            subprocess.run(["rustc", f"+{NIGHTLY}", source, "-o", oracle], check=True)
            cases = subprocess.check_output([oracle], text=True).splitlines()
            self.assertEqual(len(cases), 20)
            tests = [WITNESS]
            for line in cases:
                name, start, outcome, end = line.split()
                call = {
                    "caller": "caller(mut s, 13)",
                    "specialized": "run__u32_Count(mut s, Count { bias: 13 })",
                }.get(name, f"{name}<u32, u32, Count>(mut s, move Count {{ bias: 13 }})")
                tests.append(f"""
test "{name} from {start}" {{
    let s = State<u32> {{ data: 5, n: {start} }}
    assert outcome(move (try {call})) == {outcome}
    assert s.n == {end}
}}
""")
            (port / "dispatch_test.blood").write_text("\n".join(tests))
            native = subprocess.run(
                ["blood", "test"], cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=20 passed=20 failed=0", output, output)
