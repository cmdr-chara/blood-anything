import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed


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
                ["rustc", "+" + TOOLCHAIN, runner, "-o", binary],
                check=True,
            )
            oracle = subprocess.run([binary], check=True, capture_output=True, text=True).stdout.split()
            self.assertEqual(oracle[0], oracle[1])

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["observed_ub_checks"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--db", root / "check.db", "--json", "--all-errors"], cwd=port,
                check=True, capture_output=True, text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "ub_test.blood").write_text(f'''namespace baport

test "observable ub checks" {{
    let pair = observed_ub_checks()
    assert pair.0 == {oracle[0]}
    assert pair.1 == {oracle[1]}
}}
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
            subprocess.run([*CLI, custom, custom_port], check=True)
            custom_report = json.loads((custom_port / "translation.json").read_text())
            self.assertIsNone(custom_report["functions"][1]["todo"])
            custom_blood = (custom_port / "port.blood").read_text()
            self.assertIn("loop {", custom_blood)
            self.assertNotIn("assert false", custom_blood)


if __name__ == "__main__":
    unittest.main()
