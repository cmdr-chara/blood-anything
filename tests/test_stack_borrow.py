"""Differential verification of borrow-returning stack functions.

`peek`/`peek_mut` return views into the packed chain rows with the `from`
escape discipline: the test replays pushes, shared peeks, mutations through
the mutable view, pops and empty-stack borrows, comparing the complete
observable state against the real Rust module executed as an oracle.
"""
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL_SOURCE = pathlib.Path(
    __import__("os").environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/stack_using_singly_linked_list.rs"

ORACLE = r"""
// Oracle: drives the real stack module through operations exercising the
// borrow-returning functions and serializes observable state after each step.
use stackprobe::stack::Stack;

fn dump<T: Copy>(stack: &Stack<T>, out: &mut Vec<String>)
where
    T: std::fmt::Debug,
{
    let mut values = Vec::new();
    for v in stack.iter() {
        values.push(format!("{:?}", v));
    }
    out.push(format!("S{}", values.join(",")));
}

fn main() {
    let mut out: Vec<String> = Vec::new();
    let mut stack: Stack<u32> = Stack::new();
    // push sequence then peek shared — the borrow must observe the top
    for &v in &[3u32, 1, 4, 1, 5] {
        stack.push(v);
        let peeked = stack.peek().map(|x| *x);
        out.push(format!("P{peeked:?}"));
    }
    dump(&stack, &mut out);
    // peek_mut mutation must be observable through the stack afterwards
    if let Some(top) = stack.peek_mut() {
        *top = 99;
    }
    dump(&stack, &mut out);
    out.push(format!("K{:?}", stack.peek().map(|x| *x)));
    // a second peek_mut on an unchanged stack observes the mutation
    if let Some(top) = stack.peek_mut() {
        *top += 1;
    }
    dump(&stack, &mut out);
    // pop observes the mutated top, then peek follows the new top
    out.push(format!("R{:?}", stack.pop().map_err(|e| e.to_string())));
    out.push(format!("K{:?}", stack.peek().map(|x| *x)));
    // drain fully: pop until empty, then peek/peek_mut on empty
    while stack.pop().is_ok() {}
    out.push(format!("K{:?}", stack.peek().map(|x| *x)));
    out.push(format!("E{}", stack.peek_mut().is_some()));
    out.push(format!("R{}", stack.pop().is_err()));
    println!("{}", out.join("\n"));
}

"""

BLOOD_TEST = r"""
fn fmtpeek(view: Option<[u32]>) -> str {
    match view {
        .Some(v) => "Some(${v[0]})",
        .None => "None",
    }
}

fn dumpstack(stack: baport.Stack<u32>, mut acc: str) {
    let first = true
    let line: str = "S"
    let iter = stack__Stack_T__iter<u32>(stack)
    loop {
        match stack__Iter__a__T__next<u32>(mut iter) {
            .Some(v) => {
                if !first { line.push(",") }
                line.push("${v}")
                first = false
            },
            .None => { break },
        }
    }
    acc.push(line)
    acc.push("\n")
}

test "stackborrow" {
    let acc: str = ""
    let stack: Stack<u32> = stack__Stack_T__new<u32>()
    for v in [3u32, 1, 4, 1, 5] {
        stack__Stack_T__push<u32>(mut stack, v)
        acc.push("P${fmtpeek(stack__Stack_T__peek<u32>(stack))}\n")
    }
    dumpstack(stack, mut acc)
    match stack__Stack_T__peek_mut<u32>(mut stack) {
        .Some(top) => { top[0] = 99u32 },
        .None => {},
    }
    dumpstack(stack, mut acc)
    acc.push("K${fmtpeek(stack__Stack_T__peek<u32>(stack))}\n")
    match stack__Stack_T__peek_mut<u32>(mut stack) {
        .Some(top) => { top[0] = top[0] + 1u32 },
        .None => {},
    }
    dumpstack(stack, mut acc)
    match (try stack__Stack_T__pop<u32>(mut stack)) {
        .Ok(x) => { acc.push("ROk(${x})\n") },
        .Err(_) => { acc.push("RErr\n") },
    }
    acc.push("K${fmtpeek(stack__Stack_T__peek<u32>(stack))}\n")
    loop {
        match (try stack__Stack_T__pop<u32>(mut stack)) {
            .Ok(_) => {},
            .Err(_) => { break },
        }
    }
    acc.push("K${fmtpeek(stack__Stack_T__peek<u32>(stack))}\n")
    let hasmut = match stack__Stack_T__peek_mut<u32>(mut stack) { .Some(_) => true, .None => false }
    acc.push("E${hasmut}\n")
    let iserr = match (try stack__Stack_T__pop<u32>(mut stack)) { .Ok(_) => false, .Err(_) => true }
    acc.push("R${iserr}")
    let expected = "__EXPECTED__"
    assert acc == expected
}

"""


def blood_env():
    import os
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and REAL_SOURCE.exists(),
    "blood/cargo/pinned clone missing",
)
class StackBorrow(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def build_probe(self):
        probe = self.tmp / "probe"
        (probe / "src" / "bin").mkdir(parents=True)
        (probe / "Cargo.toml").write_text(
            '[package]\nname = "stackprobe"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (probe / "src" / "lib.rs").write_text("pub mod stack;\n")
        shutil.copy(REAL_SOURCE, probe / "src" / "stack.rs")
        (probe / "src" / "bin" / "oracle.rs").write_text(ORACLE)
        return probe

    def test_borrow_returns_match_rust(self):
        probe = self.build_probe()
        oracle = subprocess.run(
            ["cargo", "run", "--bin", "oracle", "--quiet"],
            cwd=probe, capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr[-400:])
        expected = oracle.stdout.strip().replace("\n", "\\n")

        out = self.tmp / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        subprocess.run(
            ["python3", "ba.py", "translate", str(probe / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, check=True,
        )
        work = self.tmp / "bloodwork"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        test = BLOOD_TEST.replace("__EXPECTED__", expected)
        # strip the placeholder main wrapper lines if present
        (work / "port.blood").write_text((out / "port.blood").read_text() + test)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", work / "native-db", "port.blood"],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn("executed=1 passed=1", run.stdout, run.stdout[-600:] + run.stderr[-300:])
        # the oracle lines must be embedded so the assertion is non-vacuous
        self.assertIn("S5,1,4,1,3", (work / "port.blood").read_text())


if __name__ == "__main__":
    unittest.main()
