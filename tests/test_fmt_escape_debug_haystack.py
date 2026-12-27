import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r'''
pub struct DebugHaystack<'a>(pub &'a [u8]);

fn len(byte: u8) -> Option<usize> {
    match byte {
        0b0000_0000..=0b0111_1111 => Some(1),
        0b1000_0000..=0b1011_1111 => None,
        0b1100_0000..=0b1101_1111 => Some(2),
        0b1110_0000..=0b1110_1111 => Some(3),
        0b1111_0000..=0b1111_0111 => Some(4),
        _ => None,
    }
}

fn decode(bytes: &[u8]) -> Option<Result<char, u8>> {
    if bytes.is_empty() { return None; }
    let len = match len(bytes[0]) {
        None => return Some(Err(bytes[0])),
        Some(len) if len > bytes.len() => return Some(Err(bytes[0])),
        Some(1) => return Some(Ok(char::from(bytes[0]))),
        Some(len) => len,
    };
    match core::str::from_utf8(&bytes[..len]) {
        Ok(s) => Some(Ok(s.chars().next().unwrap())),
        Err(_) => Some(Err(bytes[0])),
    }
}

impl<'a> core::fmt::Debug for DebugHaystack<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "\"")?;
        let mut bytes = self.0;
        while let Some(result) = decode(bytes) {
            let ch = match result {
                Ok(ch) => ch,
                Err(byte) => {
                    write!(f, r"\x{byte:02x}")?;
                    bytes = &bytes[1..];
                    continue;
                }
            };
            bytes = &bytes[ch.len_utf8()..];
            match ch {
                '\0' => write!(f, "\\0")?,
                '\x01'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x19' | '\x7f' => {
                    write!(f, "\\x{:02x}", u32::from(ch))?;
                }
                '\n' | '\r' | '\t' | _ => {
                    write!(f, "{}", ch.escape_debug())?;
                }
            }
        }
        write!(f, "\"")?;
        Ok(())
    }
}

pub fn format_haystack(bytes: &[u8]) -> String {
    format!("{:?}", DebugHaystack(bytes))
}
pub fn escaped(c: char) -> String { format!("{}", c.escape_debug()) }
pub fn escaped_width(c: char) -> String { format!("|{:5}|", c.escape_debug()) }
pub fn escaped_twice(c: char) -> String {
    format!("{}|{}", c.escape_debug(), c.escape_debug())
}
pub fn escaped_effect(c: char, out: &mut u32) -> String {
    format!("{}", { *out += 1; c }.escape_debug())
}
pub fn debug_escape_debug(c: char) -> String { format!("{:?}", c.escape_debug()) }
pub fn stored_escape_debug(c: char) -> String {
    let e = c.escape_debug();
    format!("{}", e)
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    for bytes in [
        &[][..],
        &[97, 34, 39, 92, 0, 10, 13, 9, 127][..],
        &[195, 169, 255][..],
        &[226, 152, 131, 240, 159, 144, 141][..],
        &[1, 8, 11, 12, 14, 25, 31, 128, 194, 193, 244, 245][..],
    ] {
        println!("{}", sample::format_haystack(bytes));
    }
    for c in ['\0', '"', '\'', '\\', 'é', '\u{200b}'] {
        println!("{}", sample::escaped(c));
    }
    println!("{}", sample::escaped_twice('\\'));
    let mut out = 0;
    println!("{}", sample::escaped_effect('"', &mut out));
    println!("{}", out);
    println!("{}", sample::escaped_effect('\\', &mut out));
    println!("{}", out);
    println!("{}", sample::escaped_width('a'));
}
'''


def blood_string(text: str) -> str:
    out = []
    for c in text:
        code = ord(c)
        if c == "\\":
            out.append("\\\\")
        elif c == '"':
            out.append('\\"')
        elif c == "\n":
            out.append("\\n")
        elif c == "\t":
            out.append("\\t")
        elif c == "\r":
            out.append("\\r")
        elif code < 32 or code in (0x7F, 0x85, 0x200B, 0x2028, 0x2029):
            out.append(f"\\u{{{code:x}}}")
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class FormatEscapeDebugHaystack(unittest.TestCase):
    def test_escape_debug_and_haystack_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            for name in ["format_haystack", "escaped", "escaped_twice", "escaped_effect", "escaped_width"]:
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            self.assertIn("escape_debug", items["debug_escape_debug"]["todo"])
            self.assertIn("escape_debug", items["stored_escape_debug"]["todo"])
            self.assertEqual(items["escaped_effect"]["mut_params"], [1])

            subprocess.run(
                ["rustc", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(oracle), 17)


            inputs = [
                "[]",
                "[97u8, 34u8, 39u8, 92u8, 0u8, 10u8, 13u8, 9u8, 127u8]",
                "[195u8, 169u8, 255u8]",
                "[226u8, 152u8, 131u8, 240u8, 159u8, 144u8, 141u8]",
                "[1u8, 8u8, 11u8, 12u8, 14u8, 25u8, 31u8, 128u8, 194u8, 193u8, 244u8, 245u8]",
            ]
            lines = ["namespace baport", "", 'test "escape debug oracle" {']
            for index, input_text in enumerate(inputs):
                lines.append(
                    f"    assert format_haystack({input_text}) == {blood_string(oracle[index])}"
                )
            chars = [0, 34, 39, 92, 233, 0x200B]
            for index, char in enumerate(chars, start=5):
                lines.append(f"    assert escaped({char}u32) == {blood_string(oracle[index])}")
            lines.append(f"    assert escaped_twice(92u32) == {blood_string(oracle[11])}")
            lines.extend([
                "    let out: u32 = 0u32",
                f"    assert escaped_effect(34u32, mut out) == {blood_string(oracle[12])}",
                f"    assert out == {oracle[13]}u32",
                f"    assert escaped_effect(92u32, mut out) == {blood_string(oracle[14])}",
                f"    assert out == {oracle[15]}u32",
                f"    assert escaped_width(97u32) == {blood_string(oracle[16])}",
                "}",
                "",
            ])
            (port / "behavior.blood").write_text("\n".join(lines))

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
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", tested.stdout)


if __name__ == "__main__":
    unittest.main()
