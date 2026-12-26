import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", "/tmp/baclones/json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"
BENCHMARK = ROOT / "benchmarks/json_pretty_formatter_tests.blood"
ORACLE = ROOT / "benchmarks/json_pretty_formatter_oracle.rs"


@unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
class JsonPrettyFormatter(unittest.TestCase):
    def test_pretty_formatter_bytes_failures_and_residual_state(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            shutil.copy(BENCHMARK, port / BENCHMARK.name)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", BENCHMARK.name],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=5", runtime.stdout + runtime.stderr)
            self.assertIn("passed=5", runtime.stdout + runtime.stderr)

            oracle_root = root / "oracle"
            (oracle_root / "src").mkdir(parents=True)
            (oracle_root / "Cargo.toml").write_text(
                '[package]\nname = "jsonpretty-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nserde_json = { path = "' + str(SERDE_JSON_ROOT) + '" }\n'
            )
            shutil.copy(ORACLE, oracle_root / "src/main.rs")
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle_root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("seq 5b0a20200a5d 5 PrettyFormatter { current_indent: 0, has_value: true, indent: [32, 32] }", oracle.stdout)
            self.assertIn("begin_array_fail  1 PrettyFormatter { current_indent: 1, has_value: false, indent: [32, 32] }", oracle.stdout)
            self.assertIn("end_array_fail1  1 PrettyFormatter { current_indent: 1, has_value: true, indent: [32, 32] }", oracle.stdout)
            self.assertIn("end_array_fail2 0a 2 PrettyFormatter { current_indent: 1, has_value: true, indent: [32, 32] }", oracle.stdout)
            self.assertIn("end_array_fail3 0a2020 3 PrettyFormatter { current_indent: 1, has_value: true, indent: [32, 32] }", oracle.stdout)
            self.assertIn("begin_value_fail1  1 PrettyFormatter { current_indent: 1, has_value: false, indent: [32, 32] }", oracle.stdout)
            self.assertIn("begin_value_fail2 2c0a 2 PrettyFormatter { current_indent: 1, has_value: false, indent: [32, 32] }", oracle.stdout)
            self.assertIn("begin_object_fail  1 PrettyFormatter { current_indent: 1, has_value: false, indent: [32, 32] }", oracle.stdout)
            self.assertIn("object_value_fail  1 PrettyFormatter { current_indent: 0, has_value: false, indent: [32, 32] }", oracle.stdout)
