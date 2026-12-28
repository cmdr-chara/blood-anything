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


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


STANDALONE = r"""
pub fn moore_voting_it<T: Eq, I: IntoIterator<Item = T>>(it: I) -> Option<T> {
    let mut it = it.into_iter();
    let first = it.next()?;
    Some(
        it.fold((1_usize, first), |(cnt, ele), item| {
            if cnt == 0 {
                (1, item)
            } else if item == ele {
                (cnt + 1, ele)
            } else {
                (cnt - 1, ele)
            }
        })
        .1,
    )
}

pub fn fold_count_acc<T: Eq, I: IntoIterator<Item = T>>(it: I, seed: T) -> (u64, T) {
    it.into_iter().fold((0u64, seed), |(n, acc), item| {
        if item == acc { (n + 1, acc) } else { (n, item) }
    })
}

pub fn fold_swap<T: Eq, I: IntoIterator<Item = T>>(it: I, seed: T) -> T {
    it.into_iter().fold(seed, |acc, item| if item == acc { acc } else { item })
}

#[derive(Clone, Copy)]
pub struct Wheel { pub index: u64, pub end: u64 }
impl Wheel {
    pub fn new(end: u64) -> Wheel { Wheel { index: 0, end } }
}
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            Some(at % 3)
        }
    }
}

pub fn wheel_vote(end: u64) -> Option<u64> {
    moore_voting_it(Wheel::new(end))
}

pub fn wheel_direct<T: Eq, I: IntoIterator<Item = T>>(it: I) -> Option<T> {
    moore_voting_it(it)
}
pub fn wheel_indirect(end: u64) -> Option<u64> {
    wheel_direct(Wheel::new(end))
}

pub fn count_wheel(end: u64) -> (u64, u64) {
    fold_count_acc(Wheel::new(end), 9u64)
}

pub fn swap_wheel(end: u64) -> u64 {
    fold_swap(Wheel::new(end), 0u64)
}

pub struct Borrowed<'a>(&'a mut u64);
impl Iterator for Borrowed<'_> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if *self.0 >= 8 { return None; }
        *self.0 += 1;
        Some(*self.0)
    }
}
pub fn forwarded(c: &mut u64) -> Option<u64> { wheel_direct(Borrowed(c)) }

pub struct Jump(pub u32, pub u32);
impl Iterator for Jump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
    fn fold<B, F>(mut self, init: B, mut f: F) -> B
    where F: FnMut(B, u32) -> B {
        self.0 += 42;
        f(init, self.0)
    }
}
pub fn jump_vote() -> Option<u32> {
    moore_voting_it(Jump(0, 3))
}
pub fn jump_indirect() -> Option<u32> { wheel_direct(Jump(0, 3)) }
"""

ORACLE_TAIL = r"""
fn main() {
    for end in [0u64, 1, 2, 3, 4, 5, 7, 9] {
        match wheel_vote(end) {
            Some(v) => println!("vote {end}: {v}"),
            None => println!("vote {end}: none"),
        }
        match wheel_indirect(end) {
            Some(v) => println!("indirect {end}: {v}"),
            None => println!("indirect {end}: none"),
        }
    }
    for end in [0u64, 2, 5] {
        let (n, acc) = count_wheel(end);
        println!("count {end}: {n} {acc}");
        println!("swap {end}: {}", swap_wheel(end));
    }
}
"""


VEC_SOURCE = r"""
pub fn mv_u8(v: Vec<u8>) -> Option<u8> {
    let mut it = v.into_iter();
    let first = it.next()?;
    Some(
        it.fold((1_usize, first), |(cnt, ele), item| {
            if cnt == 0 {
                (1, item)
            } else if item == ele {
                (cnt + 1, ele)
            } else {
                (cnt - 1, ele)
            }
        })
        .1,
    )
}

pub fn next_then_count(v: Vec<u8>, pulls: u64) -> usize {
    let mut it = v.into_iter();
    for _ in 0..pulls {
        if it.next().is_none() { break }
    }
    it.count()
}

pub fn next_two_sum(v: Vec<u64>) -> u64 {
    let mut it = v.into_iter();
    let _ = it.next();
    let _ = it.next();
    it.sum()
}

pub fn skip_then_fold(v: Vec<u64>, skip: u64) -> u64 {
    let mut it = v.into_iter();
    for _ in 0..skip {
        if it.next().is_none() { break }
    }
    it.fold(100u64, |a, x| a * 10 + x)
}

pub fn interleave_peek(v: Vec<u8>) -> u64 {
    let mut it = v.into_iter();
    let mut total = 0u64;
    let mut guard = 0u64;
    while let Some(x) = it.next() {
        total += x as u64;
        guard += 1;
        if guard == 2 { break }
    }
    total + it.count() as u64
}
"""

VEC_ORACLE = r"""
fn main() {
    println!("mv {:?}", mv_u8(vec![9u8, 1, 8, 1, 1]));
    println!("mv0 {:?}", mv_u8(vec![]));
    println!("mv1 {:?}", mv_u8(vec![7u8]));
    println!("mvT {:?}", mv_u8(vec![1u8, 2, 3, 4]));
    for pulls in [0u64, 1, 3, 9] {
        println!("cnt{pulls} {}", next_then_count(vec![1u8, 2, 3, 4], pulls));
    }
    println!("cntE {}", next_then_count(vec![], 2));
    println!("sum {}", next_two_sum(vec![10u64, 20, 3, 4]));
    println!("sumE {}", next_two_sum(vec![5u64]));
    for skip in [0u64, 2, 9] {
        println!("fold{skip} {}", skip_then_fold(vec![1u64, 2, 3, 4], skip));
    }
    println!("inter {}", interleave_peek(vec![10u8, 20, 3, 4, 5]));
    println!("interE {}", interleave_peek(vec![]));
}
"""


@unittest.skipUnless(installed(), "blood/rustup missing")
class FoldItemAccumulator(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-foldacc-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)], capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-foldacc-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", "-C", "overflow-checks=on",
             str(src), "-o", str(binary)],
            capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def test_item_accumulator_fold_matches_rust(self):
        rows = {}
        for line in self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines():
            label, _, value = line.partition(": ")
            rows[label] = value

        port = self.translate(STANDALONE)
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in [
            "moore_voting_it", "fold_count_acc", "fold_swap",
            "wheel_vote", "wheel_direct", "wheel_indirect",
            "count_wheel", "swap_wheel",
        ]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        # An iterator overriding fold is not the default reduction the witness
        # encodes: the call must stay untranslated rather than silently using
        # a next loop with different effects.
        for name in ("jump_vote", "jump_indirect", "forwarded"):
            self.assertIsNotNone(items[name]["todo"], name)
        code = (port / "port.blood").read_text()
        self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, u64> for u64", code)

        def opt_u64(value):
            return f"Option<u64>.Some({value}u64)" if value != "none" else "Option<u64>.None"

        tests = []
        for end in [0, 1, 2, 3, 4, 5, 7, 9]:
            tests.append(f"""
test "wheel vote {end}" {{
    assert wheel_vote({end}u64) == {opt_u64(rows[f'vote {end}'])}
}}
""")
            tests.append(f"""
test "wheel indirect {end}" {{
    assert wheel_indirect({end}u64) == {opt_u64(rows[f'indirect {end}'])}
}}
""")
            tests.append(f"""
test "generic direct {end}" {{
    assert moore_voting_it<u64, Wheel, Wheel>(move Wheel_new({end}u64)) == {opt_u64(rows[f'vote {end}'])}
}}
""")
        tests.append(f"""
test "instance direct 5" {{
    assert moore_voting_it__u64_Wheel(Wheel_new(5u64)) == {opt_u64(rows['vote 5'])}
}}
""")
        tests.append(f"""
test "instance indirect 3" {{
    assert wheel_direct__u64_Wheel(Wheel_new(3u64)) == {opt_u64(rows['indirect 3'])}
}}
""")
        for end in [0, 2, 5]:
            n, acc = rows[f"count {end}"].split()
            tests.append(f"""
test "count wheel {end}" {{
    let (n, acc) = count_wheel({end}u64)
    assert n == {n}u64
    assert acc == {acc}u64
}}
""")
            tests.append(f"""
test "swap wheel {end}" {{
    assert swap_wheel({end}u64) == {rows[f'swap {end}']}u64
}}
""")
        self.run_cases(port, tests)

    def test_residual_cursor_terminals_match_rust(self):
        rows = {}
        for line in self.rust_oracle(VEC_SOURCE, VEC_ORACLE).splitlines():
            label, _, value = line.partition(" ")
            rows[label] = value

        port = self.translate(VEC_SOURCE)
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in ["mv_u8", "next_then_count", "next_two_sum", "skip_then_fold", "interleave_peek"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")

        def vec_u8(items):
            return f"[{', '.join(f'{i}u8' for i in items)}].to_vec()" if items else ("{ let v: Vec<u8> = []; v }")

        tests = []
        cases = [
            ("mv", [9, 1, 8, 1, 1]),
            ("mv0", []),
            ("mv1", [7]),
            ("mvT", [1, 2, 3, 4]),
        ]
        for label, items in cases:
            answer = rows[label]
            inner = answer.replace("Some(", "").rstrip(")") if answer.startswith("Some") else None
            expect = f"Option<u8>.Some({inner}u8)" if inner else "Option<u8>.None"
            tests.append(f"""
test "mv {label}" {{
    assert mv_u8(move {vec_u8(items)}) == {expect}
}}
""")
        for pulls in [0, 1, 3, 9]:
            tests.append(f"""
test "count pulls {pulls}" {{
    assert next_then_count(move [1u8, 2u8, 3u8, 4u8].to_vec(), {pulls}u64) == {rows[f'cnt{pulls}']}u64
}}
""")
        tests.append(f"""
test "count empty" {{
    let v: Vec<u8> = []
    assert next_then_count(move v, 2u64) == {rows['cntE']}u64
}}
""")
        tests.append(f"""
test "sum residual" {{
    assert next_two_sum(move [10u64, 20u64, 3u64, 4u64].to_vec()) == {rows['sum']}u64
    assert next_two_sum(move [5u64].to_vec()) == {rows['sumE']}u64
}}
""")
        for skip in [0, 2, 9]:
            tests.append(f"""
test "fold skip {skip}" {{
    assert skip_then_fold(move [1u64, 2u64, 3u64, 4u64].to_vec(), {skip}u64) == {rows[f'fold{skip}']}u64
}}
""")
        tests.append(f"""
test "interleave" {{
    assert interleave_peek(move [10u8, 20u8, 3u8, 4u8, 5u8].to_vec()) == {rows['inter']}u64
    let v: Vec<u8> = []
    assert interleave_peek(move v) == {rows['interE']}u64
}}
""")
        self.run_cases(port, tests)

    def run_cases(self, port, tests):
        test = port / "foldacc_test.blood"
        test.write_text("namespace baport\n" + "\n".join(tests))
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"], report["diagnostics"][:2])
        self.assertEqual(report["diagnostics"], [])
        count = len(tests)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()
