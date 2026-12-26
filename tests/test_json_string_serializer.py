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
BENCHMARK = ROOT / "benchmarks/json_string_serializer_tests.blood"
ORACLE = ROOT / "benchmarks/json_string_serializer_oracle.rs"


@unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
class JsonStringSerializer(unittest.TestCase):
    def test_real_serializer_escaping_and_failure_writeback(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [
                    sys.executable,
                    ROOT / "skills/blood-anything/scripts/ba.py",
                    "translate",
                    SERDE_JSON,
                    port,
                    "--rustc",
                ],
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
            self.assertIn("executed=9", runtime.stdout + runtime.stderr)
            self.assertIn("passed=9", runtime.stdout + runtime.stderr)

            oracle_root = root / "oracle"
            (oracle_root / "src").mkdir(parents=True)
            (oracle_root / "Cargo.toml").write_text(
                '[package]\nname = "jsonser-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nserde_json = { path = "' + str(SERDE_JSON_ROOT) + '" }\nserde_core = "1.0.220"\n'
            )
            shutil.copy(ORACLE, oracle_root / "src/main.rs")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=oracle_root,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("compact 22615c22625c5c635c6e5c745c625c665c725c7530303166ceb1f09f98802f22", oracle.stdout)
            self.assertIn("variant 22785c6e7922", oracle.stdout)
            self.assertIn("failure 226162 3 stop", oracle.stdout)
            self.assertIn("char_a 226122", oracle.stdout)
            self.assertIn("char_emoji 22f09f988022", oracle.stdout)
            self.assertIn("char_newline 225c6e22", oracle.stdout)
            self.assertIn("char_failure1  1 stop", oracle.stdout)
            self.assertIn("char_failure2 22 2 stop", oracle.stdout)
            self.assertIn("char_failure3 2261 3 stop", oracle.stdout)


if __name__ == "__main__":
    unittest.main()
