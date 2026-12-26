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

SOURCE = r'''
pub fn machine_loop_control(x: i32) -> i32 {
    let mut out = 0i32;
    for (a, b) in (0..=x).zip(0..=x) {
        if a == 1 {
            continue;
        }
        if a == 3 {
            break;
        }
        out += a + b;
    }
    out
}


fn max_min(vec: &[i32], bingo: &mut i32, next_bingo: &mut i32) {
    for &element in vec.iter().skip(1) {
        *bingo = std::cmp::min(*bingo, element);
        *next_bingo = std::cmp::max(*next_bingo, element);
    }
}

pub fn bingo_sort(vec: &mut [i32]) {
    if vec.is_empty() {
        return;
    }
    let mut bingo = vec[0];
    let mut next_bingo = vec[0];
    max_min(vec, &mut bingo, &mut next_bingo);
    let largest_element = next_bingo;
    let mut next_element_pos = 0;
    for (bingo, _next_bingo) in (bingo..=largest_element).zip(bingo..=largest_element) {
        let start_pos = next_element_pos;
        for i in start_pos..vec.len() {
            if vec[i] == bingo {
                vec.swap(i, next_element_pos);
                next_element_pos += 1;
            }
        }
    }
}

pub struct EndsAtTwo;
impl IntoIterator for EndsAtTwo {
    type Item = i32;
    type IntoIter = std::ops::RangeInclusive<i32>;
    fn into_iter(self) -> Self::IntoIter {
        0..=2
    }
}
pub fn non_identity_into_iter() -> i32 {
    let mut out = 0i32;
    for x in EndsAtTwo {
        out += x;
    }
    out
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    for x in [-1, 0, 1, 2, 3, 4, i32::MAX] {
        println!("{}", sample::machine_loop_control(x));
    }
    let mut a = [5, 4, 8, 5, 4, 8, 5, 4, 4, 4];
    sample::bingo_sort(&mut a);
    println!("{:?}", a);
    let mut r = [10, 9, 8, 7, 6, 5, 4, 3, 2, 1];
    sample::bingo_sort(&mut r);
    println!("{:?}", r);
}
'''


@unittest.skipUnless(shutil.which("rustc") and shutil.which("blood"), "requires rustc and Blood")
class MachineForLoop(unittest.TestCase):
    def test_zip_inclusive_ranges_and_negative_nonidentity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertIn("machine_loop_control", report["symbols"])
            self.assertIn("bingo_sort", report["symbols"])
            todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertIsNotNone(todos.get("non_identity_into_iter"))

            subprocess.run(
                ["rustc", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle_lines = subprocess.check_output([root / "runner"], text=True).splitlines()
            oracle = [int(x) for x in oracle_lines[:7]]
            inputs = [-1, 0, 1, 2, 3, 4, 2147483647]
            lines = ["namespace baport", "", 'test "machine iterator loop control" {']
            for value, expected in zip(inputs, oracle):
                lines.append(f"    assert machine_loop_control({value}i32) == {expected}i32")
            def blood_i32_array(text):
                values = [x.strip() for x in text.strip()[1:-1].split(",") if x.strip()]
                return "[" + ", ".join(f"{x}i32" for x in values) + "]"
            lines.extend([
                "    let a = [5i32, 4i32, 8i32, 5i32, 4i32, 8i32, 5i32, 4i32, 4i32, 4i32]",
                "    bingo_sort(mut a)",
                f"    assert a == {blood_i32_array(oracle_lines[7])}",
                "    let r = [10i32, 9i32, 8i32, 7i32, 6i32, 5i32, 4i32, 3i32, 2i32, 1i32]",
                "    bingo_sort(mut r)",
                f"    assert r == {blood_i32_array(oracle_lines[8])}",
                "    let effects = 0u64",
                "    let x = { effects += 1u64; 2i32 }",
                f"    assert machine_loop_control(x) == {oracle[3]}i32",
                "    assert effects == 1u64",
                "}",
                "",
            ])
            (port / "behavior.blood").write_text("\n".join(lines))
            subprocess.run(["blood", "check"], cwd=port, check=True)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
