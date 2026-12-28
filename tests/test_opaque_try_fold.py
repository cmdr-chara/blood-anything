import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


STANDALONE = r"""
pub struct WS<I> { pub iter: I }
pub fn ws<I>(iter: I) -> WS<I> { WS { iter } }
impl<I, A> Iterator for WS<I>
where I: Iterator<Item = Option<A>> {
    type Item = A;
    fn next(&mut self) -> Option<A> {
        match self.iter.next() { None | Some(None) => None, Some(elt) => elt }
    }
    fn fold<B, F>(mut self, acc: B, mut f: F) -> B
    where F: FnMut(B, A) -> B {
        let res = self.iter.try_fold(acc, |acc, item| match item {
            Some(item) => Ok(f(acc, item)),
            None => Err(acc),
        });
        match res { Ok(val) => val, Err(val) => val }
    }
}

#[derive(Clone, Copy)]
pub struct OptWheel { pub index: u64, pub end: u64, pub none_at: u64 }
impl Iterator for OptWheel {
    type Item = Option<u64>;
    fn next(&mut self) -> Option<Option<u64>> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            if at == self.none_at { Some(None) } else { Some(Some(at + 1)) }
        }
    }
}

pub fn fold_direct<I, A, B, F>(iter: I, acc: B, f: F) -> B
where I: Iterator<Item = Option<A>>, F: FnMut(B, A) -> B {
    ws(iter).fold(acc, f)
}

pub fn hit() -> u64 {
    fold_direct(OptWheel { index: 0, end: 4, none_at: 2 }, 0u64, |a, x| a * 100 + x)
}
pub fn full() -> u64 {
    fold_direct(OptWheel { index: 0, end: 3, none_at: 9 }, 0u64, |a, x| a * 100 + x)
}
pub fn empty() -> u64 {
    fold_direct(OptWheel { index: 0, end: 0, none_at: 9 }, 7u64, |a, x| a * 100 + x)
}
pub fn first() -> u64 {
    fold_direct(OptWheel { index: 0, end: 3, none_at: 0 }, 9u64, |a, x| a * 100 + x)
}

pub fn drive<I: Iterator<Item=Option<u64>>>(it: &mut I) -> u64 {
    let value = it.try_fold(7u64, |acc, x| match x {
        Some(n) => Ok(acc + n),
        None => Err(acc + 100),
    });
    match value { Ok(n) => n, Err(n) => n + 200 }
}
pub fn drive_wheel(it: &mut OptWheel) -> u64 { drive(it) }

pub fn flow<I: Iterator<Item=Option<u64>>>(it: &mut I) -> u64 {
    use std::ops::ControlFlow::{Break, Continue};
    let value = it.try_fold(7u64, |acc, x| match x {
        Some(n) => Continue(acc + n),
        None => Break(acc + 100),
    });
    match value { Continue(n) => n, Break(n) => n + 200 }
}
pub fn flow_wheel(it: &mut OptWheel) -> u64 { flow(it) }
"""

ORACLE_TAIL = r"""
fn main() {
    println!("hit:{}", hit());
    println!("full:{}", full());
    println!("empty:{}", empty());
    println!("first:{}", first());
    for (end, none_at) in [(0, 0), (4, 0), (4, 2), (4, 4)] {
        let mut it = OptWheel { index: 0, end, none_at };
        let answer = drive_wheel(&mut it);
        let mut other = OptWheel { index: 0, end, none_at };
        assert_eq!(flow_wheel(&mut other), answer);
        assert_eq!(other.index, it.index);
        println!("{end} {none_at} {answer} {}", it.index);
    }
}
"""

OVERRIDE = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct WS<I> { pub iter: I }
pub fn ws<I>(iter: I) -> WS<I> { WS { iter } }
impl<I, A> Iterator for WS<I>
where I: Iterator<Item = Option<A>> {
    type Item = A;
    fn next(&mut self) -> Option<A> {
        match self.iter.next() { None | Some(None) => None, Some(elt) => elt }
    }
    fn fold<B, F>(mut self, acc: B, mut f: F) -> B
    where F: FnMut(B, A) -> B {
        let res = self.iter.try_fold(acc, |acc, item| match item {
            Some(item) => Ok(f(acc, item)),
            None => Err(acc),
        });
        match res { Ok(val) => val, Err(val) => val }
    }
}

#[derive(Clone, Copy)]
pub struct Jump(pub u32);
impl Iterator for Jump {
    type Item = Option<u32>;
    fn next(&mut self) -> Option<Option<u32>> {
        self.0 += 1;
        if self.0 > 4 { None } else { Some(Some(self.0)) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, Option<u32>) -> R,
        R: Try<Output = B>,
    {
        self.0 += 42;
        f(init, Some(self.0))
    }
}

#[derive(Clone, Copy)]
pub struct Step(pub u32, pub u32);
impl Iterator for Step {
    type Item = Option<u32>;
    fn next(&mut self) -> Option<Option<u32>> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(Some(self.0)) }
    }
}

pub fn fold_direct<I, A, B, F>(iter: I, acc: B, f: F) -> B
where I: Iterator<Item = Option<A>>, F: FnMut(B, A) -> B {
    ws(iter).fold(acc, f)
}
pub fn step_state() -> u32 {
    ws(Step(0, 3)).fold(0u32, |a, x| a * 100 + x)
}
pub fn jump_forwarded() -> u32 {
    fold_direct(Jump(0), 0u32, |a, x| a + x)
}
pub fn jump_fold_state() -> u32 {
    ws(Jump(0)).fold(0u32, |a, x| a + x)
}
"""

OVERRIDE_ORACLE = r"""
fn main() {
    println!("step:{}", step_state());
    println!("jump:{}", jump_fold_state());
    assert_eq!(jump_forwarded(), jump_fold_state());
}
"""

REAL_ORACLE = r"""
use itertools::Itertools;

struct Opts { index: u64, end: u64, none_at: u64 }
impl Iterator for Opts {
    type Item = Option<u64>;
    fn next(&mut self) -> Option<Option<u64>> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            if at == self.none_at { Some(None) } else { Some(Some(at + 1)) }
        }
    }
}

fn main() {
    let r = Opts { index: 0, end: 4, none_at: 2 }
        .while_some()
        .fold(0u64, |a, x| a * 100 + x);
    println!("hit:{r}");
    let r = Opts { index: 0, end: 3, none_at: 9 }.while_some().fold(0u64, |a, x| a * 100 + x);
    println!("full:{r}");
    let r = Opts { index: 0, end: 0, none_at: 9 }.while_some().fold(7u64, |a, x| a * 100 + x);
    println!("empty:{r}");
    let r = Opts { index: 0, end: 4, none_at: 0 }.while_some().fold(9u64, |a, x| a * 100 + x);
    println!("first:{r}");
    let append = |acc: u64, item: Option<u64>| acc * 10 + item.unwrap_or(9);
    for left in 0..=4 {
        for right in 0..=4 {
            for consumed in 0..=left.min(1) {
                let a = Opts { index: 0, end: left, none_at: 1 };
                let b = Opts { index: 4, end: 4 + right, none_at: 8 };
                let mut it = a.interleave_shortest(b);
                if consumed == 1 { it.next(); }
                println!("mix {left} {right} {consumed} {}", it.fold(3, append));
                let a = Opts { index: 0, end: left, none_at: 1 };
                let b = Opts { index: 4, end: 4 + right, none_at: 8 };
                let mut it = a.interleave(b);
                if consumed == 1 { it.next(); }
                println!("interleave {left} {right} {consumed} {}", it.fold(3, append));
            }
        }
    }
    for end in 0..=4 {
        for limit in 0..=4 {
            for consumed in 0..=end.min(1) {
                let a = Opts { index: 0, end, none_at: 2 };
                let mut seen = 0;
                let mut it = a.take_while_inclusive(|_| {
                    seen += 1;
                    seen <= limit
                });
                if consumed == 1 { it.next(); }
                println!("take {end} {limit} {consumed} {}", it.fold(3, append));
                let mut it = Opts { index: consumed, end, none_at: limit };
                use itertools::FoldWhile::{Continue, Done};
                #[allow(deprecated)]
                let result = it.fold_while(3u64, |a, v| match v {
                    Some(n) => Continue(a * 10 + n),
                    None => Done(a + 100),
                });
                let (done, value) = match result {
                    Continue(n) => (false, n),
                    Done(n) => (true, n),
                };
                println!("flow {end} {limit} {consumed} {done} {value} {}", it.index);
            }
        }
    }
}
"""

CASES = [
    ("hit", 4, 2, 0),
    ("full", 3, 9, 0),
    ("empty", 0, 9, 7),
    ("first", 4, 0, 9),
]


def fold_cases(adapter, iterator, fold, results, callers=False):
    lines = []
    for label, end, stop, seed in CASES:
        answer = results[label]
        lines.append(f"""
test "fold {label}" {{
    let cursor = {iterator} {{ index: 0, end: {end}, none_at: {stop} }}
    let input = {adapter}<{iterator}> {{ iter: cursor }}
    let value = {fold}<{iterator}, u64, u64>(
        move input, move {seed}u64, {{ (a: u64, x: u64) -> u64 => a * 100 + x }}
    )
    assert value == {answer}u64
""")
        if callers:
            lines.append(f"    assert {label}() == {answer}u64")
        lines.append("}")
    return "\n".join(lines)


@unittest.skipUnless(installed(), "blood/rustup missing")
class OpaqueTryFold(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-tryfold-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-tryfold-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "tryfold_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_residual_and_cursor(self):
        lines = self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines()
        self.assertEqual(len(lines), 8)
        results = dict(line.split(":", 1) for line in lines[:4])
        tests = [fold_cases("WS", "OptWheel", "WS_I__fold", results, callers=True)]
        for line in lines[4:]:
            end, stop, answer, position = line.split()
            for method in [
                "drive<OptWheel>", "drive__OptWheel", "drive_wheel",
                "flow<OptWheel>", "flow__OptWheel", "flow_wheel",
            ]:
                tests.append(f"""
test "{method} end {end} stop {stop}" {{
    let cursor = OptWheel {{ index: 0, end: {end}, none_at: {stop} }}
    assert {method}(mut cursor) == {answer}u64
    assert cursor.index == {position}u64
}}
""")
        self.compare(self.translate(STANDALONE), "\n".join(tests), 28)

    def test_fuse_exhaustion_dispatch(self):
        source = r"""
pub struct Plain(pub bool);
pub struct Marked(pub bool);
impl Iterator for Plain {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        assert!(!self.0);
        self.0 = true;
        None
    }
}
impl Iterator for Marked {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        assert!(!self.0);
        self.0 = true;
        None
    }
}
impl std::iter::FusedIterator for Marked {}
pub fn consume<I: Iterator<Item=u64>>(mut it: std::iter::Fuse<I>) -> u64 {
    let result: Result<u64, u64> = it.try_fold(3, |a, x| Ok(a + x));
    match result {
        Ok(a) => a + it.next().unwrap_or(10),
        Err(a) => a,
    }
}
pub fn relay<I: Iterator<Item=u64>>(it: std::iter::Fuse<I>) -> u64 { consume(it) }
pub fn plain() -> u64 { relay(Plain(false).fuse()) }
pub fn direct() -> u64 { consume(Marked(false).fuse()) }
pub fn indirect() -> u64 { relay(Marked(false).fuse()) }
"""
        expected = self.rust_oracle(source, r"""
fn main() {
    assert!(std::panic::catch_unwind(direct).is_err());
    assert!(std::panic::catch_unwind(indirect).is_err());
    println!("{}", plain());
}
""").strip()
        port = self.translate(source)
        functions = json.loads((port / "translation.json").read_text())["functions"]
        blocked = {f["rust"] for f in functions if f["todo"]}
        self.assertIn("direct", blocked)
        self.assertIn("indirect", blocked)
        self.compare(port, f"""
test "generic exhausted fuse" {{
    let it = Ext_std__iter__Fuse<Plain> {{ iter: .Some(Plain {{ field0: false }}) }}
    assert consume<Plain>(move it) == {expected}u64
}}
test "forwarded exhausted fuse" {{ assert plain() == {expected}u64 }}
""", 2)

    def test_override_rejected(self):
        oracle = self.rust_oracle(OVERRIDE, OVERRIDE_ORACLE)
        self.assertIn("jump:42", oracle)
        out = self.translate(OVERRIDE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIn(
            items["jump_fold_state"]["todo"],
            {"concrete trait witness", "iterator try_fold witness"},
        )
        self.assertTrue(items["jump_forwarded"]["todo"])
        self.assertIsNone(items["step_state"]["todo"])
        self.assertIn("step:10203", oracle)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_while_some_fold_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=CHECKOUT, text=True)
            self.assertEqual(head.strip(), pins["rust-itertools/itertools"])
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="wsfold-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            output = oracle_run.stdout.splitlines()
            self.assertEqual(len(output), 184)
            rows = dict(line.split(":", 1) for line in output[:4])
            self.assertEqual(rows, {
                "hit": "102",
                "full": "10203",
                "empty": "7",
                "first": "9",
            })

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<adaptors::WhileSome<I> as std::iter::Iterator>::fold"]["todo"])
            self.assertIsNone(items["Itertools::fold_while"]["todo"])

            cases = fold_cases("WhileSome", "Opts", "adaptors__WhileSome_I__fold", rows)
            for line in output[4:]:
                cases += adapter_case(line)
            self.compare(port, REAL_WITNESS + cases, len(output))


def adapter_case(line):
    if line.startswith("flow "):
        _, length, stop, consumed, done, answer, index = line.split()
        variant = "Done" if done == "true" else "Continue"
        return f"""
test "fold while {length} {stop} {consumed}" {{
    let it = Opts {{ index: {consumed}, end: {length}, none_at: {stop} }}
    let result = fold_while<Option<u64>, Opts, u64>(mut it, move 3u64,
        {{ (a: u64, move x: Option<u64>) -> FoldWhile<u64> =>
            match x {{
                .Some(n) => FoldWhile<u64>.Continue {{ field0: a * 10 + n }},
                .None => FoldWhile<u64>.Done {{ field0: a + 100 }}
            }}
        }})
    assert match result {{ .{variant} {{ field0: n }} => n == {answer}u64, _ => false }}
    assert it.index == {index}u64
}}
"""
    kind, length, bound, consumed, answer = line.split()
    if kind == "interleave":
        setup = f"""
    let it = Interleave<Opts, Opts> {{
        i: Ext_std__iter__Fuse<Opts> {{ iter: .Some(Opts {{ index: 0, end: {length}, none_at: 1 }}) }},
        j: Ext_std__iter__Fuse<Opts> {{ iter: .Some(Opts {{ index: 4, end: {4 + int(bound)}, none_at: 8 }}) }},
        next_coming_from_j: false
    }}"""
        if consumed == "1":
            setup += """
    let first = adaptors__Interleave_I__J__next<Option<u64>, Opts, Opts>(mut it)
    assert first.is_some()"""
        method = "adaptors__Interleave_I__J__fold<Option<u64>, Opts, Opts, u64>"
    elif kind == "mix":
        flag = str(consumed == "1").lower()
        setup = f"""
    let it = InterleaveShortest<Opts, Opts> {{
        i: Opts {{ index: {consumed}, end: {length}, none_at: 1 }},
        j: Opts {{ index: 4, end: {4 + int(bound)}, none_at: 8 }},
        next_coming_from_j: {flag}
    }}"""
        method = "adaptors__InterleaveShortest_I__J__fold<Option<u64>, Opts, Opts, u64>"
    else:
        assert kind == "take"
        done = str(int(consumed) > int(bound)).lower()
        setup = f"""
    let it = TakeWhileInclusive<Opts, Limit> {{
        iter: Opts {{ index: {consumed}, end: {length}, none_at: 2 }},
        predicate: Limit {{ seen: {consumed}, limit: {bound} }},
        done: {done}
    }}"""
        method = "take_while_inclusive__TakeWhileInclusive_I__F__fold<Option<u64>, Opts, Limit, u64>"
    transfer = "move " if kind == "interleave" else ""
    return f"""
test "{kind} {length} {bound} {consumed}" {{{setup}
    let result = {method}(move it, move 3u64, {{ ({transfer}a: u64, move x: Option<u64>) -> u64 =>
        a * 10u64 + match x {{ .Some(n) => n, .None => 9u64 }}
    }})
    assert result == {answer}u64
}}
"""


REAL_WITNESS = r"""
@derive(Copy)
pub struct Opts { pub index: u64, pub end: u64, pub none_at: u64 }

impl BaTrait_Itertools<Option<u64>> for Opts { }

impl BaIteratorFold<Option<u64>, u64> for Opts {
    fn fold(move iter: Self, move init: u64, f: (move u64, move Option<u64>) -> u64) -> u64 {
        let cursor = iter
        let acc = init
        loop {
            match BaTrait_std_iter_Iterator.next(mut cursor) {
                .Some(item) => acc = f(move acc, move item),
                .None => break,
            }
        }
        acc
    }
}

@derive(Copy)
pub struct Limit { pub seen: u64, pub limit: u64 }
impl BaFnMutR<Option<u64>, bool> for Limit {
    fn invoke(mut this: Self, arg0: Option<u64>) -> bool {
        this.seen += 1
        this.seen <= this.limit
    }
}

impl BaTrait_std_iter_Iterator<Option<u64>> for Opts {
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: Option<u64>) -> Option<u64> { arg0 }
    fn item_cmp(arg0: Option<u64>, arg1: Option<u64>) -> Ext_std__cmp__Ordering { Ext_std__cmp__Ordering.Equal }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<Option<u64>> { [] }
    fn item_eq(arg0: Option<u64>, arg1: Option<u64>) -> bool { arg0 == arg1 }
    fn item_lt(arg0: Option<u64>, arg1: Option<u64>) -> bool { false }
    fn item_ne(arg0: Option<u64>, arg1: Option<u64>) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<Option<u64>> { Option<Option<u64>>.None }
    fn next(mut arg0: Self) -> Option<Option<u64>> {
        if arg0.index >= arg0.end { Option<Option<u64>>.None } else {
            let at = arg0.index
            arg0.index += 1
            if at == arg0.none_at { Option<Option<u64>>.Some(Option<u64>.None) } else { Option<Option<u64>>.Some(Option<u64>.Some(at + 1)) }
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<Option<u64>> {
        let advanced = arg0.index + arg1
        if advanced < arg0.end { arg0.index = advanced } else { arg0.index = arg0.end }
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.index
        (n, Option<u64>.Some(n))
    }
}

"""
