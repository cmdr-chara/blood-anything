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
pub fn arr_next<T: Copy>(a: [T; 3]) -> Option<T> {
    let mut it = a.into_iter();
    it.next()
}

pub fn arr_vote(a: [u8; 5]) -> Option<u8> {
    let mut it = a.into_iter();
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

pub fn arr_residual<T: Copy>(a: [T; 4], pulls: u64) -> usize {
    let mut it = a.into_iter();
    for _ in 0..pulls {
        if it.next().is_none() { break }
    }
    it.count()
}

pub fn arr_sum_u64(a: [u64; 4]) -> u64 {
    let mut it = a.into_iter();
    let _ = it.next();
    it.sum()
}

pub fn next_u8(a: [u8; 3]) -> Option<u8> {
    arr_next(a)
}

pub fn vote_u8(a: [u8; 5]) -> Option<u8> {
    arr_vote(a)
}

pub fn vote_indirect<T: Copy>(a: [T; 3]) -> Option<T> {
    arr_next(a)
}

pub fn arr_string(a: [String; 2]) -> Option<String> {
    let mut it = a.into_iter();
    it.next()
}

pub fn arr_effect(log: &mut Vec<u8>, a: [u8; 2]) -> u64 {
    let mut it = { log.push(1); a }.into_iter();
    let mut total = 0u64;
    while let Some(x) = it.next() {
        total += x as u64;
    }
    total
}
"""

ORACLE_TAIL = r"""
fn main() {
    println!("nx {:?}", arr_next([9u8, 1, 8]));
    println!("vote {:?}", arr_vote([9u8, 1, 8, 1, 1]));
    println!("voteT {:?}", arr_vote([1u8, 2, 3, 4, 4]));
    println!("voteU {:?}", vote_u8([5u8, 5, 2, 5, 9]));
    println!("voteI {:?}", vote_indirect([7u8, 7, 7]));
    println!("nxu8 {:?}", next_u8([4u8, 2, 1]));
    for pulls in [0u64, 1, 3, 9] {
        println!("res{pulls} {}", arr_residual([1u8, 2, 3, 4], pulls));
    }
    println!("sum {}", arr_sum_u64([10u64, 20, 3, 4]));
    let mut log = Vec::new();
    println!("eff {}", arr_effect(&mut log, [5u8, 6]));
    println!("efflog {:?}", log);
}
"""


@unittest.skipUnless(installed(), "blood/rustup missing")
class ArrayIntoIter(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-arriter-"))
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
        tmp = Path(tempfile.mkdtemp(prefix="ba-arriter-oracle-"))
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

    def test_array_cursors_match_rust(self):
        rows = {}
        for line in self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines():
            label, _, value = line.partition(" ")
            rows[label] = value

        port = self.translate(STANDALONE)
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in ["arr_next", "arr_vote", "arr_residual", "arr_sum_u64",
                     "next_u8", "vote_u8", "vote_indirect", "arr_effect"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        self.assertEqual(items["arr_string"]["todo"], "array into_iter element")

        def opt_u8(answer):
            if answer.startswith("Some"):
                inner = answer.replace("Some(", "").rstrip(")")
                return f"Option<u8>.Some({inner}u8)"
            return "Option<u8>.None"

        tests = []
        # Direct generic calls: arr_next<T> / arr_residual<T>; concrete vote fold
        tests.append(f"""
test "generic direct next" {{
    assert arr_next<u8>([9u8, 1u8, 8u8]) == {opt_u8(rows['nx'])}
}}
""")
        tests.append(f"""
test "concrete vote" {{
    assert arr_vote([9u8, 1u8, 8u8, 1u8, 1u8]) == {opt_u8(rows['vote'])}
    assert arr_vote([1u8, 2u8, 3u8, 4u8, 4u8]) == {opt_u8(rows['voteT'])}
}}
""")
        for pulls in [0, 1, 3, 9]:
            tests.append(f"""
test "residual pulls {pulls}" {{
    assert arr_residual<u8>([1u8, 2u8, 3u8, 4u8], {pulls}u64) == {rows[f'res{pulls}']}u64
}}
""")
        tests.append(f"""
test "sum residual" {{
    assert arr_sum_u64([10u64, 20u64, 3u64, 4u64]) == {rows['sum']}u64
}}
""")
        # Specializations
        tests.append(f"""
test "specialized vote" {{
    assert arr_next__u8([9u8, 1u8, 8u8]) == {opt_u8(rows['nx'])}
    assert next_u8([4u8, 2u8, 1u8]) == {opt_u8(rows['nxu8'])}
}}
""")
        # Direct and indirect callers
        tests.append(f"""
test "caller direct" {{
    assert vote_u8([5u8, 5u8, 2u8, 5u8, 9u8]) == {opt_u8(rows['voteU'])}
}}
""")
        tests.append(f"""
test "caller indirect" {{
    assert vote_indirect<u8>([7u8, 7u8, 7u8]) == {opt_u8(rows['voteI'])}
}}
""")
        # Effects: the array source expression evaluates once before iteration
        efflog = rows['efflog']
        inner = efflog.strip("[]")
        expect_log = f"[{', '.join(f'{i}u8' for i in inner.split(', '))}]" if inner else "[]"
        tests.append(f"""
test "effect order" {{
    let log: Vec<u8> = []
    assert arr_effect(mut log, [5u8, 6u8]) == {rows['eff']}u64
    assert log == {expect_log}
}}
""")
        test = port / "arriter_test.blood"
        test.write_text("namespace baport\n" + "\n".join(tests))
        env = blood_env()
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=env,
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(checked.returncode, 0, checked.stdout[-1500:] + checked.stderr[-800:])
        self.assertEqual(reportc["diagnostics"], [])
        count = len(tests)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()
