import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
REGEX_SRC = Path(os.environ.get("REGEX_SRC", "/tmp/regex-src"))


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not (REGEX_SRC / "Cargo.toml").exists():
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


ORACLE = r'''
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn main() {
    let re = regex::Regex::new(r"(?<year>[0-9]+)-(?<month>[0-9]+)(x)?").unwrap();
    let caps = re.captures("2024-03").unwrap();
    for index in 0..caps.len() {
        match caps.get(index) {
            Some(m) => println!("SPAN {index} {} {}", m.start(), m.end()),
            None => println!("SPAN {index} none"),
        }
    }
    for (index, replacement) in [
        "plain",
        "y=$year m=${month} w=$0 missing=$zz opt=$3 dollar=$$ end$",
        "$1x/${x}/${}/$1a/${+1}/${01}",
        "${18446744073709551616}/${999999999999999999999999999999}",
        "${unclosed/$-/x$",
        "é$year🙂${month}",
    ].iter().enumerate() {
        let mut dst = String::from("pre|");
        caps.expand(replacement, &mut dst);
        println!("S {index} {} {}", hex(replacement.as_bytes()), hex(dst.as_bytes()));
    }
    let bre = regex::bytes::Regex::new(r"(?<year>[0-9]+)-(?<month>[0-9]+)(x)?").unwrap();
    let bcaps = bre.captures(b"2024-03").unwrap();
    for (index, replacement) in [
        &b"plain"[..],
        b"y=$year m=${month} w=$0 missing=$zz opt=$3 dollar=$$ end$",
        b"$1x/${x}/${}/$1a/${+1}/${01}",
        b"\xff${\xff}x$",
    ].iter().enumerate() {
        let mut dst = b"pre|".to_vec();
        bcaps.expand(replacement, &mut dst);
        println!("B {index} {} {}", hex(replacement), hex(&dst));
    }
}
'''


def blood_string(text):
    out = []
    for ch in text:
        if ch == "$":
            out.append("\\u{24}")
        elif ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif ord(ch) < 32 or ord(ch) == 127:
            out.append(f"\\u{{{ord(ch):x}}}")
        else:
            out.append(ch)
    return '"' + "".join(out) + '"'


def blood_bytes(data):
    if not data:
        return '{ let x: [u8] = ""; x }'
    return "[" + ", ".join(f"{byte}u8" for byte in data) + "]"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the fixed regex checkout")
class RegexInterpolate(unittest.TestCase):
    def test_capture_expand_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cargo = root / "oracle"
            (cargo / "src").mkdir(parents=True)
            (cargo / "Cargo.toml").write_text(
                '[package]\nname = "regex-interpolate-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\nregex = { path = ' + json.dumps(str(REGEX_SRC)) + ' }\n'
            )
            (cargo / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--manifest-path", cargo / "Cargo.toml"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            spans = {}
            string_cases = []
            byte_cases = []
            for line in run.stdout.splitlines():
                parts = line.split()
                if parts[0] == "SPAN":
                    spans[int(parts[1])] = None if parts[2] == "none" else (int(parts[2]), int(parts[3]))
                elif parts[0] == "S":
                    string_cases.append((bytes.fromhex(parts[2]).decode(), bytes.fromhex(parts[3]).decode()))
                elif parts[0] == "B":
                    byte_cases.append((bytes.fromhex(parts[2]), bytes.fromhex(parts[3])))
            self.assertEqual(len(spans), 4)
            self.assertEqual(len(string_cases), 6)
            self.assertEqual(len(byte_cases), 4)

            port = root / "port"
            subprocess.run(
                [*CLI, REGEX_SRC / "Cargo.toml", port],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            wanted = [
                "regex::bytes::Captures::<'h>::expand",
                "regex::string::Captures::<'h>::expand",
                "<&'a str as regex::string::Replacer>::replace_append",
                "<alloc::vec::Vec<u8> as regex::bytes::Replacer>::replace_append",
                "<[u8; N] as regex::bytes::Replacer>::replace_append",
            ]
            for name in wanted:
                row = next((f for f in report["functions"] if f["rust"] == name), None)
                self.assertIsNotNone(row, name)
                self.assertFalse(row["todo"], name)

            def nonmax(value):
                return "Option<Ext_regex_automata__util__primitives__NonMaxUsize>.Some(Ext_regex_automata__util__primitives__NonMaxUsize { field0: " + str(value + 1) + "u64 })"
            slots = []
            for index in range(4):
                if spans[index] is None:
                    slots.extend(["Option<Ext_regex_automata__util__primitives__NonMaxUsize>.None"] * 2)
                else:
                    slots.extend([nonmax(spans[index][0]), nonmax(spans[index][1])])
            raw = '''Ext_regex_automata__util__captures__Captures {
        group_info: Ext_regex_automata__util__captures__GroupInfo { field0: Ext_regex_automata__util__captures__GroupInfoInner {
            slot_ranges: ([(Ext_regex_automata__util__primitives__SmallIndex { field0: 2u32 }, Ext_regex_automata__util__primitives__SmallIndex { field0: 8u32 })]).to_vec(),
            name_to_index: ([baRegexInterpNameMap()]).to_vec(),
            index_to_name: ([([Option<str>.None, Option<str>.Some("year"), Option<str>.Some("month"), Option<str>.None]).to_vec()]).to_vec(),
            memory_extra: 0u64,
        } },
        pid: Option<Ext_regex_automata__PatternID>.Some(Ext_regex_automata__PatternID { field0: Ext_regex_automata__util__primitives__SmallIndex { field0: 0u32 } }),
        slots: ([''' + ", ".join(slots) + ''']).to_vec(),
    }'''

            lines = [
                "namespace baport",
                "",
                "pub fn baRegexInterpNameMap() -> Map<str, Ext_regex_automata__util__primitives__SmallIndex> {",
                "    let m: Map<str, Ext_regex_automata__util__primitives__SmallIndex> = Map.new()",
                '    m.insert("year", Ext_regex_automata__util__primitives__SmallIndex { field0: 1u32 })',
                '    m.insert("month", Ext_regex_automata__util__primitives__SmallIndex { field0: 2u32 })',
                "    m",
                "}",
                "",
                "fn baRegexInterpRaw() -> Ext_regex_automata__util__captures__Captures {",
                "    " + raw.replace("\n", "\n    "),
                "}",
                "",
                "fn baRegexInterpStringState() -> Captures_2 {",
                '    Captures_2 { haystack: "2024-03", caps: baRegexInterpRaw(), static_captures_len: Option<u64>.None }',
                "}",
                "",
                "fn baRegexInterpBytesState() -> Captures {",
                '    Captures { haystack: { let x: [u8] = "2024-03"; x }, caps: baRegexInterpRaw(), static_captures_len: Option<u64>.None }',
                "}",
                "",
                "fn assertBytesEq(actual: Vec<u8>, expected: [u8]) {",
                "    assert actual.len() == expected.len()",
                "    let i: u64 = 0",
                "    while i < expected.len() {",
                "        assert actual[i] == expected[i]",
                "        i += 1",
                "    }",
                "}",
                "",
                "pub struct Five {}",
                "impl BaConst_usize for Five { fn value() -> u64 { 5 } }",
                "",
                'test "regex string expand matches rust" {',
            ]
            for index, (replacement, expected) in enumerate(string_cases):
                lines += [
                    f"    let dst{index} = \"pre|\"",
                    f"    regex__string__Captures__h__expand(baRegexInterpStringState(), {blood_string(replacement)}, mut dst{index})",
                    f"    assert dst{index} == {blood_string(expected)}",
                ]
            lines += [
                "}",
                "",
                'test "regex bytes expand matches rust" {',
            ]
            for index, (replacement, expected) in enumerate(byte_cases):
                lines += [
                    f"    let dst{index}: Vec<u8> = [112u8, 114u8, 101u8, 124u8]",
                    f"    regex__bytes__Captures__h__expand(baRegexInterpBytesState(), {blood_bytes(replacement)}, mut dst{index})",
                    f"    assertBytesEq(dst{index}, {blood_bytes(expected)})",
                ]
            lines += [
                "}",
                "",
                'test "regex replacer callers and const generic" {',
                '    let text = "pre|"',
                '    __a_str_replace_append(mut "\\u{24}year", baRegexInterpStringState(), mut text)',
                '    assert text == "pre|2024"',
                "    let repl: Vec<u8> = [36u8, 121u8, 101u8, 97u8, 114u8]",
                "    let out: Vec<u8> = []",
                "    alloc__vec__Vec_u8__replace_append(mut repl, baRegexInterpBytesState(), mut out)",
                "    assertBytesEq(out, [50u8, 48u8, 50u8, 52u8])",
                "    let arr5 = [36u8, 121u8, 101u8, 97u8, 114u8]",
                "    let out2: Vec<u8> = []",
                "    _u8__N__replace_append<Five>(mut arr5[..], baRegexInterpBytesState(), mut out2)",
                "    assertBytesEq(out2, [50u8, 48u8, 50u8, 52u8])",
                "}",
            ]
            (port / "regex_interpolate_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "regex_interpolate_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=3 executed=3 passed=3", native.stdout + native.stderr)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
