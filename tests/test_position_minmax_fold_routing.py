import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"
BLOOD = shutil.which("blood")

SOURCE = r'''
pub struct Rev {
    pub data: Vec<u64>,
    pub pos: usize,
}

impl Iterator for Rev {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let x = self.data[self.pos];
            self.pos += 1;
            Some(x)
        } else {
            None
        }
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, init: B, mut f: F) -> B {
        let mut acc = init;
        let mut i = self.data.len();
        while i > self.pos {
            i -= 1;
            acc = f(acc, self.data[i]);
        }
        acc
    }
}

pub struct Fwd {
    pub data: Vec<u64>,
    pub pos: usize,
}

impl Iterator for Fwd {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let x = self.data[self.pos];
            self.pos += 1;
            Some(x)
        } else {
            None
        }
    }
}

pub fn posmax<I: Iterator<Item = u64>>(it: I) -> Option<usize> {
    it.enumerate().max_by(|a, b| a.1.cmp(&b.1)).map(|(i, _)| i)
}

pub fn posmin<I: Iterator<Item = u64>>(it: I) -> Option<usize> {
    it.enumerate().min_by(|a, b| a.1.cmp(&b.1)).map(|(i, _)| i)
}

pub fn drive_rev_max(data: Vec<u64>) -> Option<usize> {
    posmax(Rev { data, pos: 0 })
}

pub fn drive_rev_min(data: Vec<u64>) -> Option<usize> {
    posmin(Rev { data, pos: 0 })
}

pub fn drive_fwd_max(data: Vec<u64>) -> Option<usize> {
    posmax(Fwd { data, pos: 0 })
}

pub fn drive_fwd_min(data: Vec<u64>) -> Option<usize> {
    posmin(Fwd { data, pos: 0 })
}

'''



def installed():
    return BLOOD is not None and shutil.which("rustup") is not None


def run_native_and_check(port: Path):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    for db in (port / "test-db", port / "check-db"):
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "--db", port / "test-db", "test", "--engine", "native"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "--db", port / "check-db", "check", "--json", "--all-errors"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PositionMinMaxFoldRouting(unittest.TestCase):
    def test_reverse_fold_iterator_end_to_end(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "minmax.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            cases = [
                "vec![]",
                "vec![7u64]",
                "vec![3u64, 1, 2]",
                "vec![1u64, 3, 3, 2]",
                "vec![5u64, 4, 3, 2, 1]",
                "vec![2u64, 2, 2]",
            ]
            prints = "".join(
                ('println!("{:?} {:?} {:?} {:?}", drive_rev_max(%s.clone()), drive_rev_min(%s.clone()), drive_fwd_max(%s.clone()), drive_fwd_min(%s.clone()));'
                % (c, c, c, c)) + chr(10)
                for c in cases
            )
            oracle_source.write_text(SOURCE + "fn main() {" + chr(10) + prints + "}" + chr(10))
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            oracle_lines = oracle.stdout.strip().splitlines()
            self.assertEqual(len(oracle_lines), len(cases))

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["posmax", "posmin", "drive_rev_max", "drive_rev_min", "drive_fwd_max", "drive_fwd_min", "<Rev as std::iter::Iterator>::fold"]:
                self.assertIsNone(items[name]["todo"], name)

            def encoded(line):
                out = []
                for token in line.split():
                    if token == "None":
                        out.append("0u64")
                    else:
                        out.append(str(int(token[5:-1]) + 1) + "u64")
                return "[" + ", ".join(out) + "]"

            asserts = []
            for i, (case, line) in enumerate(zip(cases, oracle_lines)):
                values = encoded(line)
                vec = case.replace("vec!", "").replace("u64, ", "u64, ").strip()
                asserts.append(
                    "    { let d: Vec<u64> = " + vec + "\n"
                    "    let got: Vec<u64> = [opt_val(baport.drive_rev_max(d.clone())), opt_val(baport.drive_rev_min(d.clone())), opt_val(baport.drive_fwd_max(d.clone())), opt_val(baport.drive_fwd_min(d))]\n"
                    "    assert got == " + values + " }"
                )
            test = port / "routing_test.blood"
            test.write_text(
                "fn opt_val(o: Option<u64>) -> u64 {\n    match o { .Some(v) => v + 1u64, .None => 0u64 }\n}\n\n"
                + 'test "position minmax reverse fold differential" {\n'
                + "\n".join(asserts)
                + "\n}\n"
            )
            native, check = run_native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            # The generic bodies must also be callable directly with explicit
            # instantiations, per the workspace testing rule.
            direct = port / "direct_test.blood"
            direct.write_text(
                "fn opt_val2(o: Option<u64>) -> u64 {\n    match o { .Some(v) => v + 1u64, .None => 0u64 }\n}\n\n"
                + 'test "generic position max min direct" {\n'
                + "    assert opt_val2(baport.posmax<baport.Rev>(move baport.Rev { data: [1u64, 3u64, 3u64, 2u64], pos: 0u64 })) == "
                + str(int(oracle_lines[3].split()[0][5:-1]) + 1) + "u64\n"
                + "    assert opt_val2(baport.posmin<baport.Fwd>(move baport.Fwd { data: [5u64, 4u64, 3u64, 2u64, 1u64], pos: 0u64 })) == "
                + str(int(oracle_lines[4].split()[3][5:-1]) + 1) + "u64\n"
                + "}\n"
            )
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            shutil.rmtree(port / "test-db", ignore_errors=True)
            direct_native = subprocess.run(
                ["blood", "--db", port / "test-db", "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertIn("executed=1 passed=1 failed=0", direct_native.stdout, direct_native.stdout + direct_native.stderr)


if __name__ == "__main__":
    unittest.main()
