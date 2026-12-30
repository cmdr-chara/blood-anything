import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"


@unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
class JsonClonedSlice(unittest.TestCase):
    def test_real_value_from_cloned_str_slice(self):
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
            (port / "cloned_test.blood").write_text(r"""namespace baport

impl BaTrait_core_convert_Into<Value> for str {
    fn into_T(move arg0: str) -> Value { value__Value_from_15(arg0) }
}

test "value from cloned str slice" {
    let input: [str] = ["a", "bc"]
    let out = value__Value_from_21<str>(input)
    match out { .Array { field0: values } => {
        assert values.len() == 2
        match values[0] { .String { field0: text } => assert text == "a", _ => assert false }
        match values[1] { .String { field0: text } => assert text == "bc", _ => assert false }
    }, _ => assert false }
    assert input[0] == "a"
    assert input[1] == "bc"
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "cloned_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle_root = root / "oracle"
            (oracle_root / "src").mkdir(parents=True)
            (oracle_root / "Cargo.toml").write_text(
                '[package]\nname = "jsoncloned-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nserde_json = { path = "' + SERDE_JSON_ROOT.as_posix() + '" }\n'
            )
            (oracle_root / "src/main.rs").write_text(r"""fn main() {
    let input = ["a", "bc"];
    let value = serde_json::Value::from(&input[..]);
    println!("{}", serde_json::to_string(&value).unwrap());
    println!("{} {}", input[0], input[1]);
}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=oracle_root,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout, '["a","bc"]\na bc\n')


if __name__ == "__main__":
    unittest.main()
