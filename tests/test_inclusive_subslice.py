import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn fill_inclusive(v: &mut [u32], end: usize) { v[1..=end].fill(9); }
pub fn reverse_inclusive(v: &mut [u32], end: usize) { v[1..=end].reverse(); }
pub fn sort_inclusive(v: &mut Vec<u32>) { v[1..=2].sort(); }
pub fn empty_inclusive(v: &mut [u32]) { v[2..=1].fill(9); }
fn next(log: &mut u64) -> usize { *log += 1; *log as usize }
pub fn fill_effect(v: &mut [u32], log: &mut u64) -> u64 { v[next(log)..=next(log)].fill(9); *log }
'''

ORACLE_MAIN = r'''
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for end in [0usize, 1, 3] {
        let mut v = [1u32, 2, 3, 4, 5];
        fill_inclusive(&mut v, end);
        print!("fill{end}");
        for x in v { print!(" {x}"); }
        println!();
    }
    for end in [0usize, 1, 3] {
        let mut v = [1u32, 2, 3, 4, 5];
        reverse_inclusive(&mut v, end);
        print!("reverse{end}");
        for x in v { print!(" {x}"); }
        println!();
    }
    let mut sorted = vec![9u32, 4, 1, 7, 3];
    sort_inclusive(&mut sorted);
    print!("sort");
    for x in sorted { print!(" {x}"); }
    println!();
    let mut empty = [1u32, 2, 3];
    empty_inclusive(&mut empty);
    print!("empty");
    for x in empty { print!(" {x}"); }
    println!();
    let mut effect = [1u32, 2, 3, 4];
    let mut log = 0u64;
    let result = fill_effect(&mut effect, &mut log);
    print!("effect {result} {log}");
    for x in effect { print!(" {x}"); }
    println!();
    for (name, end) in [("endlen", 3usize), ("endmax", usize::MAX)] {
        let panic = std::panic::catch_unwind(|| {
            let mut v = [1u32, 2, 3];
            fill_inclusive(&mut v, end);
        });
        println!("{name} {}", if panic.is_err() { "panic" } else { "returned" });
    }
    let panic = std::panic::catch_unwind(|| {
        let mut v = [1u32, 2, 3];
        v[3..=1].fill(9);
    });
    println!("startorder {}", if panic.is_err() { "panic" } else { "returned" });
}
'''


def row_assertions(name, values, values_type="u32"):
    return f"assert {name} == [{', '.join(x + values_type for x in values)}]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class InclusiveSubslice(unittest.TestCase):
    def test_inclusive_slice_edits_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "inclusive.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual([f["todo"] for f in report["functions"]], [None] * 6)

            assertions = []
            for prefix, function in [("fill", "fill_inclusive"), ("reverse", "reverse_inclusive")]:
                for end in [0, 1, 3]:
                    local = f"{prefix}{end}v"
                    assertions.extend([
                        f"let {local} = [1u32, 2u32, 3u32, 4u32, 5u32]",
                        f"{function}(mut {local}, {end}u64)",
                        row_assertions(local, rows[f"{prefix}{end}"]),
                    ])
            assertions.extend([
                "let sorted: Vec<u32> = [9u32, 4u32, 1u32, 7u32, 3u32]",
                "sort_inclusive(mut sorted)",
                row_assertions("sorted", rows["sort"]),
                "let empty = [1u32, 2u32, 3u32]",
                "empty_inclusive(mut empty)",
                row_assertions("empty", rows["empty"]),
                "let effect = [1u32, 2u32, 3u32, 4u32]",
                "let log: u64 = 0",
                "let effect_result: u64 = fill_effect(mut effect, mut log)",
            ])
            effect = rows["effect"]
            assertions.extend([
                f"assert effect_result == {effect[0]}u64",
                f"assert log == {effect[1]}u64",
                row_assertions("effect", effect[2:]),
            ])
            self.assertEqual(rows["endlen"], ["panic"])
            self.assertEqual(rows["endmax"], ["panic"])
            self.assertEqual(rows["startorder"], ["panic"])

            test = port / "inclusive_test.blood"
            test.write_text("namespace baport\n\ntest \"inclusive subslices\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            output = native.stdout + native.stderr
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)

            usize_max = (1 << (struct.calcsize("P") * 8)) - 1
            for name, body in {
                "endlen": "fill_inclusive(mut p, 3u64)",
                "endmax": f"fill_inclusive(mut p, {usize_max}u64)",
            }.items():
                failing = port / f"{name}_test.blood"
                failing.write_text(
                    f"namespace baport\n\ntest \"inclusive failure {name}\" {{\n"
                    "    let p = [1u32, 2u32, 3u32]\n"
                    f"    {body}\n"
                    "}\n"
                )
                native = subprocess.run(
                    ["blood", "--db", str(root / f"{name}-db"), "test", "--engine", "native", failing.name],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(native.returncode, 0, native.stdout + native.stderr)
                self.assertIn("failed=1", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
