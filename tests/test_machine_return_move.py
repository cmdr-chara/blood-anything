"""Machine return type: non-copy non-clone values are moved out of machine
mode through an option-encoded slot instead of requiring Copy or Clone."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

SOURCE = 'pub struct Acc {\n    pub total: u32,\n    pub tag: u32,\n}\n\npub fn build(n: u32) -> Acc {\n    let mut acc = Acc { total: 0, tag: 7 };\n    let mut i = 0u32;\n    while i < n {\n        acc.total += 2;\n        i += 1;\n    }\n    acc\n}\n\npub fn build_early(n: u32) -> Acc {\n    let mut acc = Acc { total: 1, tag: 3 };\n    let mut i = 0u32;\n    loop {\n        if i >= n {\n            break;\n        }\n        acc.total += 5;\n        i += 1;\n        if acc.total > 40 {\n            return acc;\n        }\n    }\n    acc\n}\n\npub fn build_result(n: u32) -> Result<Acc, u32> {\n    let mut total = 0u32;\n    let mut i = 0u32;\n    while i < n {\n        total += 3;\n        i += 1;\n    }\n    if total > 100 {\n        return Err(total);\n    }\n    Ok(Acc { total, tag: 1 })\n}\n\npub fn use_build(n: u32) -> u32 {\n    let a = build(n);\n    a.total + a.tag\n}\n\npub fn use_result(n: u32) -> u32 {\n    match build_result(n) {\n        Ok(a) => a.total + a.tag,\n        Err(e) => e + 1000,\n    }\n}\n\npub fn build_machine(n: u32) -> Acc {\n    let mut acc = Acc { total: 0, tag: 7 };\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 1 {\n            continue;\n        }\n        if a == 5 {\n            break;\n        }\n        acc.total += a + b;\n    }\n    acc\n}\n\npub fn build_machine_result(n: u32) -> Result<Acc, u32> {\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        if a == 2 {\n            continue;\n        }\n        total += a + b;\n    }\n    if total > 20 {\n        return Err(total);\n    }\n    Ok(Acc { total, tag: 2 })\n}\n\npub fn use_machine(n: u32) -> u32 {\n    let a = build_machine(n);\n    a.total + a.tag\n}\n\npub fn use_machine_result(n: u32) -> u32 {\n    match build_machine_result(n) {\n        Ok(a) => a.total + a.tag,\n        Err(e) => e + 1000,\n    }\n}\n\npub struct DropAcc {\n    pub total: u32,\n}\nimpl Drop for DropAcc {\n    fn drop(&mut self) {}\n}\n\npub fn build_drop(n: u32) -> DropAcc {\n    let mut acc = DropAcc { total: 0 };\n    for (a, b) in (0..=n).zip(0..=n) {\n        acc.total += a + b;\n    }\n    acc\n}\n\npub use std::cell::Cell as StdCell;\n\npub struct CellAcc {\n    pub total: StdCell<u32>,\n}\n\npub fn build_cell(n: u32) -> CellAcc {\n    let acc = CellAcc { total: StdCell::new(0) };\n    for (a, _b) in (0..=n).zip(0..=n) {\n        acc.total.set(acc.total.get() + a);\n    }\n    acc\n}\n\npub fn build_machine_early(n: u32) -> Result<Acc, u32> {\n    let mut total = 0u32;\n    for (a, b) in (0..=n).zip(0..=n) {\n        total += a + b;\n        if total > 10 {\n            return Err(total * 10);\n        }\n    }\n    Ok(Acc { total, tag: 5 })\n}\n\npub fn use_machine_early(n: u32) -> u32 {\n    match build_machine_early(n) {\n        Ok(a) => a.total + a.tag,\n        Err(e) => e,\n    }\n}\n'

TEST = """namespace baport

test "machine_return_move" {
    assert use_machine(0u32) == 7u32
    assert use_machine(3u32) == 17u32
    assert use_machine(9u32) == 25u32
    assert use_machine_result(0u32) == 2u32
    assert use_machine_result(3u32) == 10u32
    assert use_machine_result(9u32) == 1086u32
    assert use_machine_early(0u32) == 5u32
    assert use_machine_early(3u32) == 120u32
    assert use_machine_early(9u32) == 120u32
}
"""


class MachineReturnMove(unittest.TestCase):
    def translate(self, tmp):
        crate = Path(tmp) / "app"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "mrapp"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (crate / "src" / "lib.rs").write_text(SOURCE)
        out = Path(tmp) / "out"
        subprocess.run(CLI + [str(crate / "Cargo.toml"), str(out)], capture_output=True, timeout=280)
        return out

    def test_non_copy_machine_returns_translate(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = json.loads((self.translate(tmp) / "translation.json").read_text())
            by_name = {f["name"]: f for f in data["functions"]}
            for name in ["build_machine", "build_machine_result", "build_machine_early",
                         "use_machine", "use_machine_result", "use_machine_early"]:
                self.assertIn(name, by_name)
                self.assertFalse(by_name[name].get("todo"), f"{name}: {by_name[name].get('todo')}")
            self.assertTrue(by_name["build_drop"].get("todo"))

    def test_differential_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = self.translate(tmp)
            (out / "mrt.blood").write_text(TEST)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db",
                 str(Path(tmp) / "dbt"), "mrt.blood"],
                capture_output=True, cwd=out, timeout=280, env=env,
            )
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["failed"], 0)


if __name__ == "__main__":
    unittest.main()
