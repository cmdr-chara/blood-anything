import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN


SOURCE = r'''
pub fn radix_match(input: &str, radix: u32) -> Result<u64, &'static str> {
    match u64::from_str_radix(input, radix) {
        Ok(value) => Ok(value),
        Err(_parse_error) => Err("bad radix digits"),
    }
}

pub fn radix_effects() -> (u64, u64) {
    let mut calls = 0;
    let value = match u64::from_str_radix(
        { calls = calls * 10 + 1; "ff" },
        { calls = calls * 10 + 2; 16 },
    ) {
        Ok(value) => value,
        Err(_parse_error) => 0,
    };
    (calls, value)
}

pub fn radix_iflet(input: &str) -> u64 {
    if let Ok(value) = u8::from_str_radix(input, 16) {
        value as u64 + 1000
    } else {
        0
    }
}

pub fn error_payload(input: &str) -> u64 {
    match u64::from_str_radix(input, 16) {
        Ok(_) => 0,
        Err(parse_error) => {
            let _ = parse_error;
            1
        }
    }
}
'''

BEHAVIOR = '''namespace baport

test "direct radix parse match" {
    match (try radix_match("ff", 16)) {
        .Ok(x) => { assert x == 255u64 },
        _ => { assert false }
    }
    match (try radix_match("xyz", 16)) {
        .Err(e) => { assert e.value == "bad radix digits" },
        _ => { assert false }
    }
    match (try radix_match("18446744073709551616", 10)) {
        .Err(e) => { assert e.value == "bad radix digits" },
        _ => { assert false }
    }
    match (try radix_match("zz", 36)) {
        .Ok(x) => { assert x == 1295u64 },
        _ => { assert false }
    }
    assert radix_effects() == (12u64, 255u64)
    assert radix_iflet("ff") == 1255u64
    assert radix_iflet("100") == 0u64
    assert radix_iflet("7f") == 1127u64
}
'''


class ParseRadixMatch(unittest.TestCase):
    def test_direct_match_and_unused_error_binding(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            for name in ["radix_match", "radix_effects", "radix_iflet"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["error_payload"]["todo"])

            subprocess.run(
                [
                    "rustc",
                    f"+{TOOLCHAIN}",
                    "--crate-type",
                    "rlib",
                    "--crate-name",
                    "sample",
                    source,
                    "-o",
                    root / "libsample.rlib",
                ],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(r'''
fn main() {
    for (s, r) in [
        ("ff", 16), ("FF", 16), ("+10", 16), ("", 16), ("xyz", 16),
        ("18446744073709551615", 10), ("18446744073709551616", 10),
        ("777", 8), ("8", 8), ("zz", 36),
    ] {
        println!("{:?}", sample::radix_match(s, r));
    }
    println!("{:?}", sample::radix_effects());
    for s in ["ff", "100", "7f", ""] {
        println!("{}", sample::radix_iflet(s));
    }
}
''')
            subprocess.run(
                [
                    "rustc",
                    f"+{TOOLCHAIN}",
                    runner,
                    "--extern",
                    f"sample={root / 'libsample.rlib'}",
                    "-o",
                    root / "runner",
                ],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(
                oracle,
                [
                    'Ok(255)',
                    'Ok(255)',
                    'Ok(16)',
                    'Err("bad radix digits")',
                    'Err("bad radix digits")',
                    'Ok(18446744073709551615)',
                    'Err("bad radix digits")',
                    'Ok(511)',
                    'Err("bad radix digits")',
                    'Ok(1295)',
                    '(12, 255)',
                    '1255',
                    '0',
                    '1127',
                    '0',
                ],
            )

            (port / "radix_behavior.blood").write_text(BEHAVIOR)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
