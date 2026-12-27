import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
pub fn extend_copy<T: Copy>(output: &mut Vec<T>, input: &[T], alpha: T) {
    output.extend(input.iter().copied().flat_map(|x| [x, alpha]));
}

pub fn extend_copy_caller(output: &mut Vec<u8>, input: &[u8]) {
    extend_copy(output, input, 255);
}

pub fn extend_effect(input: &[u8], log: &mut Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(input.iter().copied().flat_map(|x| {
        log.push(x);
        [x, x + 1]
    }));
    out
}

pub fn extend_noncopy(output: &mut Vec<String>, input: &[String]) {
    output.extend(input.iter().flat_map(|x| [x.clone(), x.clone()]));
}
"""

ORACLE = r"""
fn main() {
    let mut generic_out = vec![9u8];
    flatprobe::extend_copy::<u8>(&mut generic_out, &[1, 2], 7);
    assert_eq!(generic_out, vec![9, 1, 7, 2, 7]);
    let mut caller_out = Vec::new();
    flatprobe::extend_copy_caller(&mut caller_out, &[1, 2]);
    assert_eq!(caller_out, vec![1, 255, 2, 255]);
    let mut effect_log = Vec::new();
    let effect_out = flatprobe::extend_effect(&[1, 3], &mut effect_log);
    assert_eq!(effect_out, vec![1, 2, 3, 4]);
    assert_eq!(effect_log, vec![1, 3]);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FlatMapArrayExtend(unittest.TestCase):
    def test_fixed_array_flat_map_extend_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "flatprobe"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["extend_copy", "extend_copy_caller", "extend_effect"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["extend_noncopy"]["todo"], "flat_map extend item")
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["extend_copy__u8"]["todo"])

            (port / "flat_array_test.blood").write_text('''namespace baport

test "flat_map fixed array extend" {
    let extend_generic: Vec<u8> = [9u8]
    extend_copy<u8>(mut extend_generic, [1u8, 2u8], 7u8)
    assert extend_generic == [9u8, 1u8, 7u8, 2u8, 7u8]
    let extend_spec: Vec<u8> = [9u8]
    extend_copy__u8(mut extend_spec, [1u8, 2u8], 7u8)
    assert extend_spec == [9u8, 1u8, 7u8, 2u8, 7u8]
    let extend_call: Vec<u8> = []
    extend_copy_caller(mut extend_call, [1u8, 2u8])
    assert extend_call == [1u8, 255u8, 2u8, 255u8]
    let effect_log: Vec<u8> = []
    let effect_out = extend_effect([1u8, 3u8], mut effect_log)
    assert effect_out == [1u8, 2u8, 3u8, 4u8]
    assert effect_log == [1u8, 3u8]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "flat_array_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
