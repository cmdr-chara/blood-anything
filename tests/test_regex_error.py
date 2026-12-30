"""Borrow a nested error for Display and keep the selected message owned."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed


def fixture(name):
    return Path(__file__).with_name("regex_error" + name)


def input_expr(record):
    case, *fields = record.split()
    if case == "size":
        return f"nfa_error(.ExceededSizeLimit {{ limit: {fields[0]} }})"
    if case == "index":
        return f"nfa_error(.InvalidCaptureIndex {{ index: {fields[0]} }})"
    pid, stage, kind, start, col, end, last, pattern = fields
    variant = {"ast": "Parse", "hir": "Translate"}[stage]
    return f"""syntax_error({pid}, .{variant} {{ field0: Ext_regex_syntax__{stage}__Error {{
        kind: .{kind}, pattern: {pattern}, span: Ext_regex_syntax__ast__Span {{
            start: Ext_regex_syntax__ast__Position {{ offset: {start}, line: 1, column: {col} }},
            end: Ext_regex_syntax__ast__Position {{ offset: {end}, line: 1, column: {last} }}
        }}
    }} }})"""


def render_cases(rows):
    for index, (record, oracle) in enumerate(zip(rows[::2], rows[1::2], strict=True)):
        tag, expected = oracle.split(" ", 1)
        variant = {"limit": "CompiledTooBig", "message": "Syntax"}[tag]
        yield f"""
test "convert dependency error {index}" {{
    let err = {input_expr(record)}
    let answer = provide {{ SyntaxDisplay, MetaDisplay }} {{
        error__Error_from_meta_build_error(move err)
    }}
    assert match answer {{ .{variant} {{ field0: v }} => v == {expected}, _ => false }}
}}
"""


@unittest.skipUnless(installed() and os.environ.get("BA_REGEX_SOURCE"), "requires pinned regex")
class RegexError(unittest.TestCase):
    def test_borrowed_error(self):
        source = Path(os.environ["BA_REGEX_SOURCE"]).resolve()
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True)
        self.assertEqual(sha.strip(), pins["rust-lang/regex"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1", CARGO_TARGET_DIR=str(root / "target"))
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="error_oracle"\nversion="0.1.0"\nedition="2024"\n'
                '[features]\nstd=[]\ndefault=["std"]\n[dependencies]\n'
                f'regex-automata={{path={json.dumps(str(source / "regex-automata"))}}}\n'
                f'regex-syntax={{path={json.dumps(str(source / "regex-syntax"))}}}\n'
            )
            shutil.copyfile(fixture("_oracle.rs"), root / "src/main.rs")
            shutil.copyfile(source / "src/error.rs", root / "src/error.rs")
            rows = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, env=env, text=True
            ).splitlines()
            self.assertEqual(len(rows), 28)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, env=env, stdout=subprocess.PIPE)
            translated = port / "port.blood"
            code = translated.read_text()
            body = code.split("priv fn error__Error_from_meta_build_error(", 1)[1].split("\n}", 1)[0]
            self.assertEqual(body.count("Option<view Ext_regex_syntax__Error>"), 2)
            self.assertNotIn(".clone()", body)
            self.assertEqual(body.count(".render("), 2)
            layers = fixture(".blood").read_text()
            translated.write_text(code + "\n" + layers + "".join(render_cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", "--json"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            result = json.loads(run.stdout)
            self.assertEqual((result["executed"], result["passed"], result["failed"]), (14, 14, 0))
            print("build error oracle: 7 syntax, 5 limits, 2 invalid capture indices passed")

            # Replace the owner between the getter and the formatting boundary.
            # A snapshot of the nested error would incorrectly allow this.
            call = "BaDisplay_Ext_regex_syntax__Error.render("
            self.assertEqual(code.count(call), 1)
            conflict = code.replace(
                "Error.Syntax { field0: " + call,
                "err = nfa_error(.ExceededSizeLimit { limit: 11 })\n        Error.Syntax { field0: " + call,
            )
            translated.write_text(conflict + "\n" + layers)
            rejected = subprocess.run(
                ["blood", "check", "--db", root / "conflict"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("live_view", rejected.stdout + rejected.stderr)

            (root / "src/main.rs").unlink()
            shutil.copyfile(fixture("_negative.rs"), root / "src/lib.rs")
            negative = root / "negative"
            subprocess.run([*CLI, manifest, negative], check=True, env=env, stdout=subprocess.PIPE)
            output = (negative / "port.blood").read_text()
            for name in ("convert", "plain", "swapped", "wrong"):
                self.assertIn(f"pub fn {name}(", output)
            for name in ("replacement", "aliased", "cloned", "extra", "temp"):
                self.assertIn(f"// TODO {name} ", output)
            self.assertIn("defer Guard_drop(mut _guard)", output)
            subprocess.run(["blood", "check", "--db", root / "wrappers"], cwd=negative, env=env, check=True)
