import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringIntoBytes(unittest.TestCase):
    def test_owned_bytes_after_move_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r'''
fn make_text(count: &mut u64, empty: bool) -> String {
    *count += 1;
    if empty { String::new() } else { "é\0🚀".to_string() }
}

pub fn ordered_bytes(n: u32) -> u64 {
    let mut count = 0u64;
    let bytes = make_text(&mut count, n % 2 == 0).into_bytes();
    let mut packed = count;
    for byte in bytes {
        packed = (packed << 8) | byte as u64;
    }
    packed
}

pub fn moved_bytes(n: u32) -> u32 {
    let text = if n % 2 == 0 { "ab".to_string() } else { "é🚀".to_string() };
    let mut bytes = text.into_bytes();
    bytes.push(33);
    bytes.len() as u32 * 100 + bytes[0] as u32 + bytes[1] as u32
}

pub fn edited_copy(n: u32) -> u32 {
    let mut bytes = if n % 3 == 0 { "xy".to_string() } else { "xyz".to_string() }.into_bytes();
    bytes[0] = 48 + (n % 9) as u8;
    bytes.iter().map(|byte| *byte as u32).sum()
}
''')
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(report["verified_symbols"], ["moved_bytes", "edited_copy", "ordered_bytes"])
            self.assertEqual(report["verified_samples"], 96)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "into_bytes_test.blood").write_text("""namespace baport
test "string into bytes exact bytes" {
    assert ordered_bytes(0) == 1u64
    assert ordered_bytes(1) == 0x01c3a900f09f9a80u64
    assert moved_bytes(0) == 495
    assert moved_bytes(1) == 1064
    assert edited_copy(0) == 169
    assert edited_copy(1) == 292
}
""")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "into_bytes_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "--engine", "native", "into_bytes_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
