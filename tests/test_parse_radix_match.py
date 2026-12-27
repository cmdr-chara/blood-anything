import json
import os
from pathlib import Path
import re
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

MATCH_CASES = [
    ("ff", 16),
    ("FF", 16),
    ("+10", 16),
    ("-10", 16),
    ("", 16),
    ("xyz", 16),
    ("18446744073709551615", 10),
    ("18446744073709551616", 10),
    ("777", 8),
    ("8", 8),
    ("zz", 36),
    ("ZZ", 36),
    ("10", 2),
    ("2", 2),
]
IFLET_CASES = ["ff", "FF", "+7f", "100", "7f", "", "g0"]
TRAP_RADICES = [1, 37]


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


class ParseRadixMatch(unittest.TestCase):
    def test_direct_match_and_unused_error_binding(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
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
        ("ff", 16), ("FF", 16), ("+10", 16), ("-10", 16), ("", 16), ("xyz", 16),
        ("18446744073709551615", 10), ("18446744073709551616", 10),
        ("777", 8), ("8", 8), ("zz", 36), ("ZZ", 36), ("10", 2), ("2", 2),
    ] {
        match sample::radix_match(s, r) {
            Ok(value) => println!("M:O{}", value),
            Err(error) => println!("M:E{}", error),
        }
    }
    let (calls, value) = sample::radix_effects();
    println!("C:{}:{}", calls, value);
    for s in ["ff", "FF", "+7f", "100", "7f", "", "g0"] {
        println!("I:{}", sample::radix_iflet(s));
    }
    for radix in [1, 37] {
        let result = std::panic::catch_unwind(|| sample::radix_match("0", radix));
        println!("T:{}:{}", radix, if result.is_err() { "TRAP" } else { "NO_TRAP" });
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
            oracle_run = subprocess.run(
                [root / "runner"], capture_output=True, text=True
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stderr)
            oracle = oracle_run.stdout.splitlines()
            self.assertEqual(
                len(oracle), len(MATCH_CASES) + 1 + len(IFLET_CASES) + len(TRAP_RADICES)
            )

            lines = ['namespace baport', '', 'test "direct radix parse match" {']
            cursor = 0
            for text, radix in MATCH_CASES:
                expected = oracle[cursor]
                call = f"radix_match({quoted(text)}, {radix})"
                if expected.startswith("M:O"):
                    value = int(expected[3:])
                    lines.append(
                        f"    assert match (try {call}) {{ .Ok(v) => v == {value}u64, .Err(_) => false }}"
                    )
                else:
                    self.assertTrue(expected.startswith("M:E"), expected)
                    message = expected[3:]
                    lines.append(
                        f"    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => e.value == {quoted(message)} }}"
                    )
                cursor += 1

            counter_line = oracle[cursor]
            cursor += 1
            counter_match = re.fullmatch(r"C:(\d+):(\d+)", counter_line)
            self.assertIsNotNone(counter_match, counter_line)
            calls, parsed = map(int, counter_match.groups())
            lines.append(f"    assert radix_effects() == ({calls}u64, {parsed}u64)")

            for text in IFLET_CASES:
                expected = oracle[cursor]
                cursor += 1
                self.assertTrue(expected.startswith("I:"), expected)
                value = int(expected[2:])
                lines.append(f"    assert radix_iflet({quoted(text)}) == {value}u64")
            lines.append("}")
            (port / "radix_behavior_test.blood").write_text("\n".join(lines) + "\n")

            trap_lines = ["namespace baport", ""]
            for radix in TRAP_RADICES:
                expected = oracle[cursor]
                cursor += 1
                self.assertEqual(expected, f"T:{radix}:TRAP")
                trap_lines.extend(
                    [
                        f'test "radix {radix} traps" {{',
                        f'    let _ = try radix_match("0", {radix})',
                        "}",
                        "",
                    ]
                )
            self.assertEqual(cursor, len(oracle))
            (port / "radix_traps_test.blood").write_text("\n".join(trap_lines))

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            check_report = json.loads(checked.stdout)
            self.assertIs(check_report["ok"], True)
            self.assertEqual(check_report["diagnostics"], [])

            tested = subprocess.run(
                [
                    "blood",
                    "test",
                    "direct radix parse match",
                    "--engine",
                    "native",
                    "--db",
                    root / "test-db",
                ],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            counts = {
                key: int(value)
                for key, value in re.findall(r"(\w+)=(\d+)", tested.stdout)
            }
            self.assertEqual(counts.get("picked"), 1, tested.stdout)
            self.assertEqual(counts.get("executed"), 1, tested.stdout)
            self.assertEqual(counts.get("passed"), 1, tested.stdout)
            self.assertEqual(counts.get("failed"), 0, tested.stdout)
            self.assertEqual(counts.get("refused"), 0, tested.stdout)

            for radix in TRAP_RADICES:
                trapped = subprocess.run(
                    [
                        "blood",
                        "test",
                        f"radix {radix} traps",
                        "--engine",
                        "native",
                        "--db",
                        root / f"trap-{radix}.db",
                    ],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(trapped.returncode, 0, trapped.stdout + trapped.stderr)
                self.assertIn("blood trap:", trapped.stdout + trapped.stderr)


if __name__ == "__main__":
    unittest.main()
