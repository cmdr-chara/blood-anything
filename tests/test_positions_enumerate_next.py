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
pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter.find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }

    pub fn fold_pos<B, G>(self, init: B, mut func: G) -> B
    where
        G: FnMut(B, usize) -> B,
    {
        let mut f = self.f;
        self.iter.fold(init, |mut acc, (count, val)| {
            if f(val) {
                acc = func(acc, count);
            }
            acc
        })
    }
}

#[derive(Clone, Copy)]
pub struct Wheel { pub index: u64, pub end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            Some(at + 1)
        }
    }
}

pub fn drive(end: u64) -> u64 {
    let mut p = Pos { iter: Wheel { index: 0, end }.enumerate(), f: |x: u64| x > 2 };
    let mut s = 0u64;
    for _ in 0..4 {
        match p.next_pos() {
            Some(i) => s = s * 100 + i as u64,
            None => s = s * 100 + 99,
        }
    }
    s
}

pub fn drive_fold(end: u64) -> u64 {
    let p = Pos { iter: Wheel { index: 0, end }.enumerate(), f: |x: u64| x > 2 };
    p.fold_pos(7u64, |acc: u64, count| acc * 100 + count as u64)
}
"""

ORACLE_TAIL = r"""
fn main() {
    for end in [0u64, 2, 5, 9] {
        println!("{end}:{}", drive(end));
    }
    for end in [0u64, 5] {
        println!("fold{end}:{}", drive_fold(end));
    }
}
"""

OVERRIDE = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter.find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }
}

#[derive(Clone, Copy)]
pub struct Jump(pub u32);
impl Iterator for Jump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.0 += 1;
        if self.0 > 4 { None } else { Some(self.0) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: Try<Output = B>,
    {
        self.0 += 42;
        f(init, self.0)
    }
}

#[derive(Clone, Copy)]
pub struct Step(pub u32, pub u32);
impl Iterator for Step {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}

pub fn drive_pos<I, F>(iter: I, f: F) -> u64
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    let mut p = Pos { iter: iter.enumerate(), f };
    p.next_pos().map(|i| i as u64).unwrap_or(99)
}
pub fn gt2(x: u32) -> bool { x > 2 }
pub fn jump_pos() -> u64 {
    drive_pos(Jump(0), gt2)
}
pub fn step_pos() -> u64 {
    drive_pos(Step(0, 4), gt2)
}
"""

OVERRIDE_ORACLE = r"""
fn main() {
    println!("step:{}", step_pos());
    println!("jump:{}", jump_pos());
}
"""

REAL_ORACLE = r"""
use itertools::Itertools;

fn main() {
    let v = vec![1u64, 2, 3, 4, 5];
    let mut it = v.into_iter().positions(|x| x > 2);
    let mut out = Vec::new();
    for _ in 0..4 {
        match it.next() {
            Some(i) => out.push(i as u64),
            None => out.push(99),
        }
    }
    println!("seq:{}", out.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
}
"""

WITNESS_WHEEL = r"""
@derive(Copy)
pub struct Wheel { pub index: u64, pub end: u64 }
impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering { Ext_std__cmp__Ordering.Equal }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { [] }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> { Option<u64>.None }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            let at = arg0.index
            arg0.index += 1
            Option<u64>.Some(at + 1)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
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

WITNESS_GT = r"""
@derive(Copy)
pub struct GtTwo {}
impl BaFnMutV<u64, bool> for GtTwo {
    fn invoke(mut this: Self, move arg0: u64) -> bool { arg0 > 2u64 }
}

"""


def pos_tests(method, struct_name, answers):
    out = []
    for end, expect in answers.items():
        seq = ",".join(str(x) for x in expect)
        body = []
        for _ in range(4):
            body.append("match {}(mut p) {{ .Some(i) => s = s * 100 + i, .None => s = s * 100 + 99 }}")
        steps = "\n        ".join(body).format(*[method] * 4)
        out.append(f"""
test "positions end {end} seq {seq}" {{
    let p = {struct_name}<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: {end} }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let s: u64 = 0
        {steps}
    assert s == {"".join(str(x) for x in expect)}u64
}}
""")
    return "\n".join(out)


@unittest.skipUnless(installed(), "blood/rustup missing")
class PositionsEnumerateNext(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-positions-"))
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
        tmp = Path(tempfile.mkdtemp(prefix="ba-pos-oracle-"))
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
        test = port / "positions_test.blood"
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

    def test_cursor_next_direct_generic(self):
        lines = self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines()
        oracle = dict(line.split(":", 1) for line in lines[:4])
        folds = dict(line.split(":", 1) for line in lines[4:])
        self.assertEqual(folds, {"fold0": "7", "fold5": "7020304"})
        self.assertEqual(oracle, {"0": "99999999", "2": "99999999", "5": "2030499", "9": "2030405"})
        out = self.translate(STANDALONE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_pos"]["todo"])
        self.assertIsNone(items["Pos::<I, F>::fold_pos"]["todo"])
        answers = {0: None, 2: None, 5: None, 9: None}
        # oracle digits: each poll contributes two digits (position or 99)
        expected = {}
        for end in [0, 2, 5, 9]:
            digits = oracle[str(end)]
            expected[end] = digits
        tests = []
        for end in [0, 2, 5, 9]:
            steps = "\n        ".join(
                f"match Pos_I__F__next_pos<u64, Wheel, GtTwo>(mut p) {{ .Some(i) => s = s * 100 + i, .None => s = s * 100 + 99 }}"
                for _ in range(4)
            )
            tests.append(f"""
test "positions end {end}" {{
    let p = Pos<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: {end} }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let s: u64 = 0
        {steps}
    assert s == {expected[end]}u64
}}
""")
        for end, expect in [("0", "7"), ("5", "7020304")]:
            tests.append(f"""
test "fold end {end}" {{
    let p = Pos<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: {end} }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let r = Pos_I__F__fold_pos<u64, Wheel, GtTwo, u64>(move p, move 7u64, {{ (move acc: u64, count: u64) -> u64 => acc * 100 + count }})
    assert r == {expect}u64
}}
""")
        self.compare(out, WITNESS_GT + "\n".join(tests), 6)

    def test_override_rejected(self):
        # Concrete callers cannot instantiate the FnMut witness at all
        # (closures and function items alike): the orthogonal concrete
        # callback witness limitation rejects them before the try_fold
        # obligation is even reached. The generic body must still carry
        # the exact witness signature, and the overriding-try_fold
        # fixture must not translate any further than the plain one.
        oracle = self.rust_oracle(OVERRIDE, OVERRIDE_ORACLE)
        self.assertIn("step:2", oracle)
        self.assertIn("jump:0", oracle)
        out = self.translate(OVERRIDE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_pos"]["todo"])
        # With indirect witness propagation the indirect generic driver now
        # translates, so concrete callers are refused one step deeper: the
        # function item type itself cannot be written in Blood. The refusal
        # is still conservative and total, and the overriding-try_fold
        # behavior is never emulated.
        self.assertIsNone(items["drive_pos"]["todo"])
        self.assertIsNotNone(items["step_pos"]["todo"])
        self.assertIsNotNone(items["jump_pos"]["todo"])
        port = (out / "port.blood").read_text()
        signature = next(
            line for line in port.splitlines() if "fn Pos_I__F__next_pos" in line
        )
        self.assertIn("I: BaTrait_std_iter_Iterator<I_Item>", signature)
        self.assertIn("F: BaFnMutV<I_Item, bool>", signature)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_positions_next(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=CHECKOUT, text=True)
            self.assertEqual(head.strip(), pins["rust-itertools/itertools"])
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="pos-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertIn("seq:2,3,4,99", oracle_run.stdout)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            key = "<adaptors::Positions<I, F> as std::iter::Iterator>::next"
            self.assertIsNone(items[key]["todo"])

            tests = []
            steps = "\n        ".join(
                "match adaptors__Positions_I__F__next<u64, Wheel, GtTwo>(mut p) { .Some(i) => s = s * 100 + i, .None => s = s * 100 + 99 }"
                for _ in range(4)
            )
            for end, expect in [("5", "7020304"), ("2", "7")]:
                tests.append(f"""
test "real positions fold end {end}" {{
    let p = Positions<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: {end} }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let r = adaptors__Positions_I__F__fold<u64, Wheel, GtTwo, u64>(move p, move 7u64, {{ (move acc: u64, count: u64) -> u64 => acc * 100 + count }})
    assert r == {expect}u64
}}
""")
            tests.append(f"""
test "real positions" {{
    let p = Positions<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: 5 }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let s: u64 = 0
        {steps}
    assert s == 2030499u64
}}
""")
            self.compare(port, WITNESS_WHEEL + "\n" + WITNESS_GT + "\n".join(tests), 3)
