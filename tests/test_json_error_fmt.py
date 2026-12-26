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
BENCHMARK = ROOT / "benchmarks/json_error_fmt_tests.blood"
ORACLE = ROOT / "benchmarks/json_error_fmt_oracle.rs"


@unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
class JsonErrorFmt(unittest.TestCase):
    def test_real_error_display_debug_and_positions(self):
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
            self.assertIn("executed=3", runtime.stdout + runtime.stderr)
            self.assertIn("passed=3", runtime.stdout + runtime.stderr)

            oracle_root = root / "oracle"
            (oracle_root / "src").mkdir(parents=True)
            (oracle_root / "Cargo.toml").write_text(
                '[package]\nname = "jsonerror-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nserde_json = { path = "' + str(SERDE_JSON_ROOT) + '" }\n'
            )
            shutil.copy(ORACLE, oracle_root / "src/main.rs")
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle_root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("io_custom bad payload\n", oracle.stdout)
            self.assertIn("io_kind entity not found\n", oracle.stdout)
            self.assertIn('debug Error("bad payload", line: 0, column: 0)\n', oracle.stdout)
            self.assertIn("err EOF while parsing a list at line 1 column 1\n", oracle.stdout)
            self.assertIn("err invalid escape at line 1 column 3\n", oracle.stdout)
            self.assertIn("err EOF while parsing an object at line 1 column 1\n", oracle.stdout)
