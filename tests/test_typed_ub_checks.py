import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate"]


def installed():
    return shutil.which("blood") and shutil.which("rustc")


@unittest.skipUnless(installed(), "requires Blood and rustc")
class UbChecks(unittest.TestCase):
    def test_observable_ub_checks_match_rustc_session(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "ub.rs"
            source.write_text(r'''
#![feature(core_intrinsics, cfg_ub_checks)]

pub fn observed_ub_checks() -> (bool, bool) {
    (cfg!(ub_checks), core::intrinsics::ub_checks())
}
''')
            runner = root / "runner.rs"
            runner.write_text(r'''
#![feature(core_intrinsics, cfg_ub_checks)]
fn main() {
    println!("{} {}", cfg!(ub_checks), core::intrinsics::ub_checks());
}
''')
            binary = root / "runner"
            subprocess.run(
                ["rustup", "run", "nightly-2026-10-01", "rustc", runner, "-o", binary],
                check=True,
            )
            oracle = subprocess.run([binary], check=True, capture_output=True, text=True).stdout.split()
            self.assertEqual(oracle, ["true", "true"])

            port = root / "port"
            subprocess.run([*CLI, source, port, "--rustc"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["observed_ub_checks"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port,
                check=True, capture_output=True, text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "ub_test.blood").write_text('''namespace baport

test "observable ub checks" {
    let pair = observed_ub_checks()
    assert pair.0 == true
    assert pair.1 == true
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "observable ub checks", "--engine", "native", "--db", root / "ub.db", "--json"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            data = json.loads(result.stdout)
            self.assertEqual(data["executed"], 1)
            self.assertEqual(data["passed"], 1)

            custom = root / "custom.rs"
            custom.write_text(r"""
#![feature(rustc_attrs)]
#[rustc_nounwind]
pub fn custom_diverge() -> ! {
    loop {}
}
pub fn custom_diverge_dispatch() {
    custom_diverge()
}
""")
            custom_port = root / "custom-port"
            subprocess.run([*CLI, custom, custom_port, "--rustc"], check=True)
            custom_report = json.loads((custom_port / "translation.json").read_text())
            self.assertIsNone(custom_report["functions"][1]["todo"])
            custom_blood = (custom_port / "port.blood").read_text()
            self.assertIn("loop {", custom_blood)
            self.assertNotIn("assert false", custom_blood)

    def test_machine_range_proof_respects_statement_order_and_mutations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "ranges.rs"
            source.write_text(r'''
pub fn unsigned_complement(x: u32, n: usize) -> u32 {
    let mut result = 0;
    let mut i = 0;
    while i < n {
        let masked = x & 0;
        result = if !masked == 1 { 12 } else { 34 };
        i += 1;
    }
    result
}

pub fn same_block_after_read(mut x: u32, n: usize) -> u32 {
    let mut out = 0u32;
    let mut i = 0usize;
    while i < n {
        let y = x;
        x = 0;
        out = if y < 32 { 1 } else { 2 };
        i += 1;
    }
    out
}

pub fn mutable_reference_after_read(mut x: u32, n: usize) -> u32 {
    let mut out = 0u32;
    let mut i = 0usize;
    while i < n {
        let y = x;
        {
            let write = &mut x;
            *write = 0;
        }
        out = if y < 32 { 1 } else { 2 };
        i += 1;
    }
    out
}
''')
            runner = root / "runner.rs"
            runner.write_text(r'''
include!("ranges.rs");
fn main() {
    println!("complement={}", unsigned_complement(32, 1));
    println!("after32={}", same_block_after_read(32, 1));
    println!("after0={}", same_block_after_read(0, 1));
    println!("ref32={}", mutable_reference_after_read(32, 1));
    println!("ref0={}", mutable_reference_after_read(0, 1));
    println!("empty={}", same_block_after_read(32, 0));
}
''')
            binary = root / "runner"
            subprocess.run(["rustc", runner, "-o", binary], check=True)
            oracle = subprocess.run([binary], check=True, capture_output=True, text=True).stdout
            values = dict(line.split("=", 1) for line in oracle.strip().splitlines())
            self.assertEqual(values["after32"], "2")
            self.assertEqual(values["after0"], "1")
            self.assertEqual(values["ref32"], "2")
            self.assertEqual(values["ref0"], "1")
            self.assertEqual(values["empty"], "0")

            port = root / "range-port"
            subprocess.run([*CLI, source, port, "--rustc"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["same_block_after_read"]["todo"])
            self.assertIsNone(items["mutable_reference_after_read"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port,
                check=True, capture_output=True, text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "range_test.blood").write_text(f'''namespace baport

test "machine range statement order" {{
    assert unsigned_complement(32u32, 1) == {values["complement"]}u32
    assert same_block_after_read(32u32, 1) == {values["after32"]}u32
    assert same_block_after_read(0u32, 1) == {values["after0"]}u32
    assert mutable_reference_after_read(32u32, 1) == {values["ref32"]}u32
    assert mutable_reference_after_read(0u32, 1) == {values["ref0"]}u32
    assert same_block_after_read(32u32, 0) == {values["empty"]}u32
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "machine range statement order", "--engine", "native", "--db", root / "range.db", "--json"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            data = json.loads(result.stdout)
            self.assertEqual(data["executed"], 1)
            self.assertEqual(data["passed"], 1)



if __name__ == "__main__":
    unittest.main()
