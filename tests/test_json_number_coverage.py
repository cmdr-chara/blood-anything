"""Repeatable body-coverage comparisons for serde_json Number scalar conversions.

A trusted Rust oracle linked against the pinned serde_json evaluates
Number::from, as_u64/as_i64/as_f64 and the Value::from caller chain on scalar
boundary inputs, then emits body-coverage cases whose Blood assertions carry
the observed Rust expectations. The negative observations cover the None
outcomes: u64::MAX has no i64 view, negative i64 has no u64 view, and a
fractional f64 has no integer view. The caller row enters value::Value::from
through number::Number::from, and --probe proves the conversion bodies are
genuinely reached by the comparisons rather than vacuously translated.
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


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonNumberCoverage(unittest.TestCase):
    def test_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE,
            )
            # Trusted oracle crate linked against the pinned serde_json.
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                "[package]\nname = \"oracle\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                f"[dependencies]\nserde_json = {{ path = {json.dumps(str(JSON))} }}\n"
                "[workspace]\n"
            )
            (oracle / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", f"+{TOOLCHAIN}", "build", "--quiet"],
                           cwd=oracle, check=True)
            binary = oracle / "target/debug/oracle"
            rows = json.loads(subprocess.check_output([binary], text=True))
            self.assertEqual(len(rows), 32)
            symbols = {row["symbol"] for row in rows}
            self.assertEqual(symbols, {
                "number__Number_from_5", "number__Number_from_10",
                "number__Number_from_f64", "number__Number_as_i64",
                "number__Number_as_u64", "number__Number_as_f64",
                "value__Value_from_9",
            })
            # Blood bodies must match the protocol before running it.
            for row in rows:
                self.assertIn(row["symbol"] + "(", row["body"])
            run = subprocess.run(
                [sys.executable, SCRIPTS / "ba.py", "body-coverage", port,
                 "--rust-tests", binary, "--probe", "number__Number_from_5"],
                capture_output=True, text=True, env=env, timeout=600,
            )
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            report = json.loads(run.stdout.splitlines()[-1])
            bodies = report["bodies"]
            for symbol in symbols:
                self.assertTrue(bodies[symbol]["comparisons"], symbol)
            reached = bodies["number__Number_from_5"]["reached_by"]
            self.assertEqual(len(reached), 13, reached)
            # Every comparison label entered its target body exactly once.
            for symbol in symbols:
                for label, comparison in bodies[symbol]["comparisons"].items():
                    self.assertEqual(comparison["kind"], "value", (symbol, label))
                    self.assertEqual(comparison["samples"], 1, (symbol, label))
            # Negative protocol behaviour: probing a blocked or unknown
            # symbol is rejected instead of fabricating coverage.
            bad = subprocess.run(
                [sys.executable, SCRIPTS / "ba.py", "body-coverage", port,
                 "--probe", "de__Deserializer_R__deserialize_number"],
                capture_output=True, text=True, env=env, timeout=120,
            )
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("unknown or blocked", bad.stderr + bad.stdout)


if __name__ == "__main__":
    unittest.main()
