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
    it.fold(100u64, |a, x| a + x)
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

ORACLE_TAIL = r"""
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
class VecCursorTerminals(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-veccursor-"))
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
        tmp = Path(tempfile.mkdtemp(prefix="ba-veccursor-oracle-"))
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

    def test_residual_cursor_terminals_match_rust(self):
        rows = {}
        for line in self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines():
            label, _, value = line.partition(" ")
            rows[label] = value

        port = self.translate(STANDALONE)
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in ["mv_u8", "next_then_count", "next_two_sum", "skip_then_fold", "interleave_peek"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")

        def opt_u8(value):
            return f"Option<u8>.Some({value}u8)" if value != "None" else "Option<u8>.None"

        def vec_u8(items):
            return f"[{', '.join(f'{i}u8' for i in items)}].to_vec()" if items else ("{ let v: Vec<u8> = []; v }")

        tests = []
        cases = [
            ("mv", [9, 1, 8, 1, 1]),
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
        tests.append("""
test "mv empty" {
    let v: Vec<u8> = []
    assert mv_u8(move v) == Option<u8>.None
}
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
        test = port / "veccursor_test.blood"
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
