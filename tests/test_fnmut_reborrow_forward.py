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
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))
REAL_HEAP = ITERTOOLS / "src/heap.rs"

HEAP = r'''
fn heapify<T, S>(data: &mut [T], mut less_than: S)
where
    S: FnMut(&T, &T) -> bool,
{
    for i in (0..data.len() / 2).rev() {
        sift_down(data, i, &mut less_than);
    }
}

fn sift_down<T, S>(heap: &mut [T], index: usize, mut less_than: S)
where
    S: FnMut(&T, &T) -> bool,
{
    debug_assert!(index <= heap.len());
    let mut pos = index;
    let mut child = 2 * pos + 1;
    while child + 1 < heap.len() {
        child += usize::from(less_than(&heap[child + 1], &heap[child]));
        if !less_than(&heap[child], &heap[pos]) {
            return;
        }
        heap.swap(pos, child);
        pos = child;
        child = 2 * pos + 1;
    }
    if child + 1 == heap.len() && less_than(&heap[child], &heap[pos]) {
        heap.swap(pos, child);
    }
}
'''

SOURCE = HEAP + r'''
fn encode(data: &[u64], calls: u64) -> u64 {
    let mut out = calls;
    for &x in data { out = out * 16 + x; }
    out
}
fn input(n: i32) -> Vec<u64> {
    match n.rem_euclid(4) {
        0 => vec![5, 1, 4, 3, 2],
        1 => vec![1, 2, 4, 3, 5],
        2 => vec![9, 8, 7, 6, 5],
        _ => vec![4],
    }
}
pub fn standard_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    heapify(&mut data, |a, b| { calls += 1; a < b });
    encode(&data, calls)
}
pub fn alternating_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    heapify(&mut data, |_, _| { calls += 1; calls % 2 == 0 });
    encode(&data, calls)
}
pub fn ordered_forward(n: i32) -> u64 {
    let mut data = if n % 2 == 0 { vec![1, 2, 4, 3, 5] } else { vec![1] };
    let mut calls = 0u64;
    heapify(&mut data, |a, b| { calls += 1; a < b });
    encode(&data, calls)
}
fn effectful_param<T, S>(data: &mut [T], less_than: S, mark: &mut u64)
where S: FnMut(&T, &T) -> bool {
    let mut less_than = less_than;
    sift_down(data, 0, { *mark += 1; &mut less_than });
}
pub fn effectful_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    let mut mark = 0u64;
    effectful_param(&mut data, |a: &u64, b: &u64| { calls += 1; a < b }, &mut mark);
    encode(&data, calls + mark)
}
pub fn local_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    let mut local = |a: &u64, b: &u64| { calls += 1; a < b };
    heapify(&mut data, &mut local);
    encode(&data, calls)
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FnMutReborrowForward(unittest.TestCase):
    def test_forwarded_state_order_early_return_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(
                report["verified_symbols"],
                ["standard_forward", "alternating_forward", "ordered_forward"],
            )
            self.assertEqual(report["verified_samples"], 96)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["heapify"]["todo"])
            self.assertIsNone(functions["sift_down"]["todo"])
            self.assertEqual(functions["effectful_param"]["todo"], "unsupported function callback")
            self.assertEqual(functions["effectful_forward"]["todo"], "blocked by effectful_param")
            self.assertEqual(functions["local_forward"]["todo"], "escaping closure")

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            (port / "direct_test.blood").write_text('''namespace baport

test "direct generic heapify preserves comparator state and order" {
    let data: Vec<u64> = [5, 1, 4]
    let log: Vec<u64> = []
    heapify<u64>(mut data, { (a: u64, b: u64) -> bool => { log.push(a * 100 + b)
        a < b } })
    assert data == [1, 5, 4]
    assert log == [401, 105]

    let alternating: Vec<u64> = [5, 1, 4, 3, 2]
    let calls: u64 = 0
    heapify<u64>(mut alternating, { (a: u64, b: u64) -> bool => { calls = calls + 1
        calls % 2 == 0 } })
    assert alternating == [3, 1, 4, 5, 2]
    assert calls == 6

    let ordered: Vec<u64> = [1, 2, 4, 3, 5]
    let ordered_calls: u64 = 0
    heapify<u64>(mut ordered, { (a: u64, b: u64) -> bool => { ordered_calls = ordered_calls + 1
        a < b } })
    assert ordered == [1, 2, 4, 3, 5]
    assert ordered_calls == 4

    let one: Vec<u64> = [4]
    let one_calls: u64 = 0
    heapify<u64>(mut one, { (a: u64, b: u64) -> bool => { one_calls = one_calls + 1
        a < b } })
    assert one == [4]
    assert one_calls == 0
}

test "direct generic sift_down early return" {
    let heap: Vec<u64> = [1, 2, 4, 3, 5]
    let calls: u64 = 0
    sift_down<u64>(mut heap, 0u64, { (a: u64, b: u64) -> bool => { calls = calls + 1
        a < b } })
    assert heap == [1, 2, 4, 3, 5]
    assert calls == 2
}
''')
            db = root / "native.db"
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", db, "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


    @unittest.skipUnless(REAL_HEAP.is_file(), "requires the pinned itertools checkout")
    def test_real_heapify_state_order_direct_generic_and_callers(self):
        probes = r"""
pub fn alternating_probe(n: i32) -> (Vec<u64>, u64, u64) {
    let mut data = if n % 2 == 0 { vec![5u64,1,4,3,2] } else { vec![1u64,2,4,3,5] };
    let mut calls = 0u64;
    let mut order = 0u64;
    heapify(&mut data, |a,b| {
        calls += 1;
        order = order * 100 + (*a) * 10 + (*b);
        calls % 2 == 0
    });
    (data, calls, order)
}
pub fn caller_probe(n: i32) -> Vec<u64> {
    let mut data = if n % 2 == 0 { vec![5u64,1,4,3,2] } else { vec![1u64,2,4,3,5] };
    heapify(&mut data, |a,b| a < b);
    data
}
pub fn sift_probe() -> (Vec<u64>, u64) {
    let mut heap = vec![1u64,2,4,3,5];
    let mut calls = 0u64;
    sift_down(&mut heap, 0, |a,b| { calls += 1; a < b });
    (heap, calls)
}
"""
        source_text = REAL_HEAP.read_text() + probes
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(source_text)
            main = ["fn main() {"]
            for n in (0, 1):
                main.append(f' println!("A{n}|{{}}|{{}}|{{:?}}", alternating_probe({n}).1, alternating_probe({n}).2, alternating_probe({n}).0);')
                main.append(f' println!("C{n}|{{:?}}", caller_probe({n}));')
            main.append(' println!("S|{}|{:?}", sift_probe().1, sift_probe().0);')
            main.append("}")
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(source_text + "\n" + "\n".join(main) + "\n")
            oracle_bin = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            run = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            oracle = {}
            for line in run.stdout.splitlines():
                key, rest = line.split("|", 1)
                oracle[key] = rest

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("heapify", "sift_down", "alternating_probe", "caller_probe", "sift_probe"):
                self.assertIsNone(functions[name]["todo"], name)

            def vec_text(text):
                return text.replace(", ", ",")

            a0 = oracle["A0"].split("|", 2)
            a1 = oracle["A1"].split("|", 2)
            sift = oracle["S"].split("|", 1)
            lines = [
                "namespace baport",
                'test "real heapify direct generic state order and callers" {',
                "    let data: Vec<u64> = [5,1,4,3,2]",
                "    let calls: u64 = 0",
                "    let order: u64 = 0",
                "    heapify<u64>(mut data, { (a: u64, b: u64) -> bool => {",
                "        calls += 1",
                "        order = order * 100 + a * 10 + b",
                "        calls % 2 == 0",
                "    } })",
                f"    assert data == {vec_text(a0[2])}",
                f"    assert calls == {a0[0]}",
                f"    assert order == {a0[1]}",
                f"    assert alternating_probe(0) == ({vec_text(a0[2])}, {a0[0]}, {a0[1]})",
                f"    assert alternating_probe(1) == ({vec_text(a1[2])}, {a1[0]}, {a1[1]})",
                f"    assert caller_probe(0) == {vec_text(oracle['C0'])}",
                f"    assert caller_probe(1) == {vec_text(oracle['C1'])}",
                "    let sifted: Vec<u64> = [1,2,4,3,5]",
                "    let sift_calls: u64 = 0",
                "    sift_down<u64>(mut sifted, 0u64, { (a: u64, b: u64) -> bool => {",
                "        sift_calls += 1",
                "        a < b",
                "    } })",
                f"    assert sifted == {vec_text(sift[1])}",
                f"    assert sift_calls == {sift[0]}",
                f"    assert sift_probe() == ({vec_text(sift[1])}, {sift[0]})",
                "}",
            ]
            test = port / "real_heapify_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "real-check.db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "real-native.db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)



if __name__ == "__main__":
    unittest.main()
