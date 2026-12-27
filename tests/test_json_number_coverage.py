"""Repeatable body-coverage comparisons for serde_json Number scalar conversions
and Value predicate/observers.

A trusted Rust oracle linked against the pinned serde_json evaluates the
covered bodies on scalar boundary inputs and emits body-coverage cases whose
Blood assertions carry the observed Rust expectations. Negative observations
cover the None/false outcomes: u64::MAX has no i64 view, negative i64 has no
u64 view, fractional f64 has no integer view, numbers are never booleans and
null is never a number. Caller rows enter value::Value::from through
number::Number::from, and --probe proves the conversion bodies are genuinely
reached by the comparisons rather than vacuously translated.
"""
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
SCRIPTS = SKILL / "scripts"
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

ORACLE = r'''
use serde_json::Number;

fn esc(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn row(out: &mut Vec<String>, symbol: &str, body: String) {
    out.push(format!(
        r#"{{"symbol":"{symbol}","kind":"value","body":"{}"}}"#,
        esc(&body)
    ));
}

fn main() {
    let mut out: Vec<String> = Vec::new();
    for v in [0u64, 1, 255, 256, u64::MAX] {
        let n = Number::from(v);
        let unsigned = n.as_u64().map(|x| format!(".Some({x}u64)")).unwrap_or(".None".into());
        let signed = n.as_i64().map(|x| format!(".Some({x}i64)")).unwrap_or(".None".into());
        row(&mut out, "number__Number_from_5", format!(
            "assert number__Number_as_u64(number__Number_from_5({v}u64)) == {unsigned}"
        ));
        row(&mut out, "number__Number_as_i64", format!(
            "assert number__Number_as_i64(number__Number_from_5({v}u64)) == {signed}"
        ));
    }
    for v in [0i64, 1, -1, i64::MIN, i64::MAX] {
        let n = Number::from(v);
        let signed = n.as_i64().map(|x| format!(".Some({x}i64)")).unwrap_or(".None".into());
        let unsigned = n.as_u64().map(|x| format!(".Some({x}u64)")).unwrap_or(".None".into());
        row(&mut out, "number__Number_from_10", format!(
            "assert number__Number_as_i64(number__Number_from_10({v}i64)) == {signed}"
        ));
        row(&mut out, "number__Number_as_u64", format!(
            "assert number__Number_as_u64(number__Number_from_10({v}i64)) == {unsigned}"
        ));
    }
    for v in [0.0f64, 1.5, -1.5] {
        let lit = format!("{v:?}");
        let n = Number::from_f64(v).expect("finite");
        let float = n.as_f64().map(|x| format!(".Some({x:?}f64)")).unwrap_or(".None".into());
        let unsigned = n.as_u64().map(|x| format!(".Some({x}u64)")).unwrap_or(".None".into());
        row(&mut out, "number__Number_from_f64", format!(
            "match number__Number_from_f64({lit}f64) {{ .Some(n) => {{\n    assert number__Number_as_f64(n) == {float}\n}}, .None => {{ assert false }} }}"
        ));
        row(&mut out, "number__Number_as_f64", format!(
            "match number__Number_from_f64({lit}f64) {{ .Some(n) => {{\n    assert number__Number_as_f64(n) == {float}\n}}, .None => {{ assert false }} }}"
        ));
        row(&mut out, "number__Number_as_u64", format!(
            "match number__Number_from_f64({lit}f64) {{ .Some(n) => {{\n    assert number__Number_as_u64(n) == {unsigned}\n}}, .None => {{ assert false }} }}"
        ));
    }
    for v in [0u64, 1, u64::MAX] {
        let value = serde_json::Value::from(v);
        let back = value.as_u64().map(|x| format!(".Some({x}u64)")).unwrap_or(".None".into());
        row(&mut out, "value__Value_from_9", format!(
            "let got: Option<Number> = value__Value_as_number(value__Value_from_9({v}u64))\nmatch move got {{ .Some(n) => {{\n    assert number__Number_as_u64(n) == {back}\n}}, .None => {{ assert false }} }}"
        ));
    }
    print!("[{}]", out.join(","));
}
'''

VALUE_ORACLE = r'''
fn esc(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn row(out: &mut Vec<String>, symbol: &str, body: String) {
    out.push(format!(
        r#"{{"symbol":"{symbol}","kind":"value","body":"{}"}}"#,
        esc(&body)
    ));
}

fn main() {
    let mut out: Vec<String> = Vec::new();
    for v in [true, false] {
        let value = serde_json::Value::from(v);
        let boolean = value.is_boolean();
        let number = value.is_number();
        let back = value.as_bool().map(|x| format!(".Some({x})")).unwrap_or(".None".into());
        row(&mut out, "value__Value_from_13", format!(
            "assert value__Value_is_boolean(value__Value_from_13({v})) == {boolean}"
        ));
        row(&mut out, "value__Value_as_bool", format!(
            "assert value__Value_as_bool(value__Value_from_13({v})) == {back}"
        ));
        row(&mut out, "value__Value_is_number", format!(
            "assert value__Value_is_number(value__Value_from_13({v})) == {number}"
        ));
    }
    for v in [0u64, 1, u64::MAX] {
        let value = serde_json::Value::from(v);
        row(&mut out, "value__Value_is_u64", format!(
            "assert value__Value_is_u64(value__Value_from_9({v}u64)) == {}", value.is_u64()
        ));
        row(&mut out, "value__Value_is_boolean", format!(
            "assert value__Value_is_boolean(value__Value_from_9({v}u64)) == {}", value.is_boolean()
        ));
        row(&mut out, "value__Value_as_bool", format!(
            "assert value__Value_as_bool(value__Value_from_9({v}u64)) == .None"
        ));
    }
    for v in [-1i64, i64::MIN + 1] {
        let lit = format!("{v}");
        let value = serde_json::Value::from(v);
        row(&mut out, "value__Value_is_u64", format!(
            "assert value__Value_is_u64(value__Value_from_4({lit}i64)) == {}", value.is_u64()
        ));
        row(&mut out, "value__Value_is_i64", format!(
            "assert value__Value_is_i64(value__Value_from_4({lit}i64)) == {}", value.is_i64()
        ));
    }
    let null = serde_json::Value::Null;
    row(&mut out, "value__Value_is_null", format!(
        "assert value__Value_is_null(Value.Null) == {}", null.is_null()
    ));
    row(&mut out, "value__Value_is_number", format!(
        "assert value__Value_is_number(Value.Null) == {}", null.is_number()
    ));
    print!("[{}]", out.join(","));
}
'''


PARSE_ORACLE = r'''
use serde_json::Number;
use std::str::FromStr;

fn esc(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn row(out: &mut Vec<String>, symbol: &str, body: String) {
    out.push(format!(
        r#"{{"symbol":"{symbol}","kind":"value","body":"{}"}}"#,
        esc(&body)
    ));
}

fn main() {
    let inputs = [
        "0", "1", "-1", "255", "18446744073709551615", "-9223372036854775808",
        "1.5", "-1.5e300", "0.0", "1e10", "9007199254740993",
        "", "abc", "1.2.3", "--1", "+1", "01", "1e", "-", "1.", ".5", "1e999",
    ];
    let mut out: Vec<String> = Vec::new();
    for input in inputs {
        let lit = esc(input);
        match Number::from_str(input) {
            Ok(n) => {
                let rendered = n.to_string();
                row(&mut out, "number__Number_from_str", format!(
                    "match (try number__Number_from_str(\"{lit}\")) {{ .Ok(n) => {{\n    assert number__Number_fmt(n) == \"{}\"\n}}, .Err(e) => {{ assert false }} }}",
                    esc(&rendered)
                ));
                row(&mut out, "number__Number_fmt", format!(
                    "match (try number__Number_from_str(\"{lit}\")) {{ .Ok(n) => {{\n    assert number__Number_fmt(n) == \"{}\"\n}}, .Err(e) => {{ assert false }} }}",
                    esc(&rendered)
                ));
            }
            Err(err) => {
                let (line, column) = (err.line(), err.column());
                row(&mut out, "number__Number_from_str", format!(
                    "match (try number__Number_from_str(\"{lit}\")) {{ .Ok(n) => {{ assert false }}, .Err(e) => {{\n    assert error__Error_line(e.value) == {line}u64\n    assert error__Error_column(e.value) == {column}u64\n}} }}"
                ));
            }
        }
    }
    print!("[{}]", out.join(","));
}
'''



ESCAPE_ORACLE = r'''
fn esc(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn row(out: &mut Vec<String>, symbol: &str, body: String) {
    out.push(format!(
        r#"{{"symbol":"{symbol}","kind":"value","body":"{}"}}"#,
        esc(&body)
    ));
}

fn main() {
    // Expectations are observed by calling the exact same private
    // serde_json::read::StrRead::decode_hex_escape through the probe module
    // compiled into the patched copy of the pinned crate.
    let inputs: &[(&str, usize)] = &[
        ("0041", 1), ("00e9", 1), ("4e2d", 1), ("0000", 1), ("ffff", 1), ("abcd", 1),
        ("12", 1), ("zzzz", 1), ("004g", 1), ("", 1), ("000", 1),
        ("00410042", 2), ("0041zzzz", 2),
        ("é041", 1), ("0041é041", 2), ("éééé", 1),
    ];
    let mut out: Vec<String> = Vec::new();
    for &(input, steps) in inputs {
        let lit = esc(input);
        let results = serde_json::ba_oracle_probe::probe(input, steps);
        // Build nested matches, innermost last step first.
        let mut inner = String::new();
        for (idx, step) in results.iter().enumerate().rev() {
            let mut asserts = String::new();
            if step.ok {
                asserts.push_str(&format!("    assert v{idx} == {}u16\n", step.value));
                asserts.push_str(&format!("    assert read__StrRead__a__byte_offset(baR) == {}u64\n", step.offset));
                asserts.push_str("    let baP = read__StrRead__a__peek_position(baR)\n");
                asserts.push_str(&format!("    assert baP.line == {}u64\n", step.line));
                asserts.push_str(&format!("    assert baP.column == {}u64\n", step.column));
            } else {
                asserts.push_str(&format!("    assert error__Error_line(e{idx}.value) == {}u64\n", step.err_line));
                asserts.push_str(&format!("    assert error__Error_column(e{idx}.value) == {}u64\n", step.err_column));
            }
            let nested = if idx + 1 < results.len() { inner.clone() } else { String::new() };
            if step.ok {
                inner = format!(
                    "match (try read__StrRead__a__decode_hex_escape(mut baR)) {{ .Ok(v{idx}) => {{\n{asserts}{nested}}}, .Err(e{idx}) => {{ assert false }} }}"
                );
            } else {
                inner = format!(
                    "match (try read__StrRead__a__decode_hex_escape(mut baR)) {{ .Ok(v{idx}) => {{ assert false }}, .Err(e{idx}) => {{\n{asserts} }} }}"
                );
            }
        }
        row(&mut out, "read__StrRead__a__decode_hex_escape", format!(
            "let baR = read__StrRead__a__new(\"{lit}\")\n{inner}"
        ));
    }
    print!("[{}]", out.join(","));
}
'''



@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonNumberCoverage(unittest.TestCase):
    def coverage(self, root, source, probe, patch=None):
        port = root / "port"
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE,
        )
        # Trusted oracle crate linked against the pinned serde_json.
        dependency = JSON
        if patch is not None:
            dependency = root / "jsonpriv"
            shutil.copytree(JSON, dependency, ignore=shutil.ignore_patterns("target"))
            patch(dependency)
        oracle = root / "oracle"
        (oracle / "src").mkdir(parents=True)
        (oracle / "Cargo.toml").write_text(
            "[package]\nname = \"oracle\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
            f"[dependencies]\nserde_json = {{ path = {json.dumps(str(dependency))} }}\n"
            "[workspace]\n"
        )
        (oracle / "src/main.rs").write_text(source)
        subprocess.run(["cargo", f"+{TOOLCHAIN}", "build", "--quiet"],
                       cwd=oracle, check=True)
        binary = oracle / "target/debug/oracle"
        rows = json.loads(subprocess.check_output([binary], text=True))
        # Blood bodies must match the protocol before running it.
        for row in rows:
            self.assertIn(row["symbol"] + "(", row["body"], row["symbol"])
        run = subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "body-coverage", port,
             "--rust-tests", binary, "--probe", probe],
            capture_output=True, text=True, env=env, timeout=600,
        )
        self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
        report = json.loads(run.stdout.splitlines()[-1])
        # Negative protocol behaviour: probing a blocked or unknown
        # symbol is rejected instead of fabricating coverage.
        bad = subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "body-coverage", port,
             "--probe", "de__Deserializer_R__deserialize_number"],
            capture_output=True, text=True, env=env, timeout=120,
        )
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("unknown or blocked", bad.stderr + bad.stdout)
        return rows, report

    def test_number_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            rows, report = self.coverage(Path(tmp), ORACLE, "number__Number_from_5")
            self.assertEqual(len(rows), 32)
            symbols = {row["symbol"] for row in rows}
            self.assertEqual(symbols, {
                "number__Number_from_5", "number__Number_from_10",
                "number__Number_from_f64", "number__Number_as_i64",
                "number__Number_as_u64", "number__Number_as_f64",
                "value__Value_from_9",
            })
            bodies = report["bodies"]
            for symbol in symbols:
                self.assertTrue(bodies[symbol]["comparisons"], symbol)
                for label, comparison in bodies[symbol]["comparisons"].items():
                    self.assertEqual(comparison["kind"], "value", (symbol, label))
                    self.assertEqual(comparison["samples"], 1, (symbol, label))
            reached = bodies["number__Number_from_5"]["reached_by"]
            # Ten direct conversion observations plus the three caller rows
            # entering through value::Value::from.
            self.assertEqual(len(reached), 13, reached)

    def test_value_predicate_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            rows, report = self.coverage(Path(tmp), VALUE_ORACLE, "value__Value_from_13")
            self.assertEqual(len(rows), 21)
            symbols = {row["symbol"] for row in rows}
            self.assertEqual(symbols, {
                "value__Value_from_13", "value__Value_as_bool",
                "value__Value_is_boolean", "value__Value_is_number",
                "value__Value_is_u64", "value__Value_is_i64",
                "value__Value_is_null",
            })
            bodies = report["bodies"]
            for symbol in symbols:
                self.assertTrue(bodies[symbol]["comparisons"], symbol)
                for label, comparison in bodies[symbol]["comparisons"].items():
                    self.assertEqual(comparison["kind"], "value", (symbol, label))
                    self.assertEqual(comparison["samples"], 1, (symbol, label))
            reached = bodies["value__Value_from_13"]["reached_by"]
            self.assertEqual(len(reached), 6, reached)

    def test_parse_number_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            rows, report = self.coverage(Path(tmp), PARSE_ORACLE, "number__Number_from_str")
            self.assertEqual(len(rows), 33)
            symbols = {row["symbol"] for row in rows}
            self.assertEqual(symbols, {"number__Number_from_str", "number__Number_fmt"})
            bodies = report["bodies"]
            for symbol in symbols:
                self.assertTrue(bodies[symbol]["comparisons"], symbol)
                for label, comparison in bodies[symbol]["comparisons"].items():
                    self.assertEqual(comparison["samples"], 1, (symbol, label))
            reached = bodies["number__Number_from_str"]["reached_by"]
            self.assertEqual(len(reached), 33, reached)

    def test_unicode_escape_coverage(self):
        def expose_probe(crate):
            lib = crate / "src" / "lib.rs"
            with open(lib, "a") as handle:
                handle.write(
                    "\n#[doc(hidden)]\npub mod ba_oracle_probe {\n"
                    "    use crate::read::{Read, StrRead};\n    use alloc::vec::Vec;\n"
                    "    pub struct Step {\n"
                    "        pub ok: bool, pub value: u16, pub offset: usize,\n"
                    "        pub line: usize, pub column: usize,\n"
                    "        pub err_line: u64, pub err_column: u64,\n"
                    "    }\n"
                    "    pub fn probe(input: &str, steps: usize) -> Vec<Step> {\n"
                    "        let mut reader = StrRead::new(input);\n"
                    "        let mut out = Vec::new();\n"
                    "        for _ in 0..steps {\n"
                    "            match reader.decode_hex_escape() {\n"
                    "                Ok(value) => {\n"
                    "                    let position = reader.peek_position();\n"
                    "                    out.push(Step { ok: true, value,\n"
                    "                        offset: reader.byte_offset(),\n"
                    "                        line: position.line, column: position.column,\n"
                    "                        err_line: 0, err_column: 0 });\n"
                    "                }\n"
                    "                Err(error) => {\n"
                    "                    out.push(Step { ok: false, value: 0, offset: 0,\n"
                    "                        line: 0, column: 0,\n"
                    "                        err_line: error.line() as u64,\n"
                    "                        err_column: error.column() as u64 });\n"
                    "                    break;\n"
                    "                }\n"
                    "            }\n"
                    "        }\n"
                    "        out\n"
                    "    }\n"
                    "}\n"
                )

        with tempfile.TemporaryDirectory() as tmp:
            rows, report = self.coverage(Path(tmp), ESCAPE_ORACLE,
                                         "read__StrRead__a__decode_hex_escape", patch=expose_probe)
            self.assertEqual(len(rows), 16)
            symbols = {row["symbol"] for row in rows}
            self.assertEqual(symbols, {"read__StrRead__a__decode_hex_escape"})
            bodies = report["bodies"]
            for symbol in symbols:
                self.assertTrue(bodies[symbol]["comparisons"], symbol)
                for label, comparison in bodies[symbol]["comparisons"].items():
                    self.assertEqual(comparison["samples"], 1, (symbol, label))
            reached = bodies["read__StrRead__a__decode_hex_escape"]["reached_by"]
            self.assertEqual(len(reached), 16, reached)


if __name__ == "__main__":
    unittest.main()
