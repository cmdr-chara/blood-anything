import json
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


import os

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
        self.assertIsNotNone(items["jump_vote"]["todo"])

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
