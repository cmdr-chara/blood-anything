import json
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
MANIFEST = '[package]\nname = "anyprobe"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nanyhow = "=1.0.91"\n'
SOURCE = (ROOT / "tests/fixtures/anyhow_errors.rs").read_text()
CASES = {
    "question": 1, "literal": 1, "formatted": 1, "value": 1, "context": 1, "nested": 1,
    "passed": 1, "ensured": 1, "context_error": 1, "deep": 1, "adhoc": '"a\\nb".clone(), ',
    "missing": None, "missing_lazy": None,
}
NUMBERS = [0, 1, 3, 4, 5, 9, 10, 4000000000]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class AnyhowErrors(unittest.TestCase):
    def test_messages_causes_and_reports_match(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        crate = root / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(MANIFEST)
        rust = []
        for name, kind in CASES.items():
            for n in NUMBERS:
                call = {1: f"{name}({n})", None: f"{name}(if {n}u32 > 3 {{ None }} else {{ Some({n}) }})"}.get(
                    kind, f'{name}("a\\nb".to_string(), {n})')
                rust.append(f'show_case("{name} {n}", {call});')
        (crate / "src/lib.rs").write_text(SOURCE)
        (crate / "src/main.rs").write_text(
            "use anyprobe::*;\n"
            "fn show_case(name: &str, r: anyhow::Result<u32>) {\n"
            "    let row = match &r { Ok(v) => (name.to_string(), format!(\"{v}\"), String::new()),\n"
            "        Err(e) => (name.to_string(), show(e), report(e)) };\n"
            "    println!(\"{}\", [row.0, row.1, row.2].map(|s| s.replace('\\n', \"\\\\n\")).join(\"\\t\"));\n}\n"
            "fn main() { " + "\n".join(rust) + " }\n")
        run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                             cwd=crate, capture_output=True, text=True,
                             env={**__import__("os").environ, "RUST_BACKTRACE": "0"})
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = [line.split("\t") for line in run.stdout.splitlines()]
        self.assertEqual(len(rows), len(CASES) * len(NUMBERS))

        output = root / "port"
        subprocess.run([*CLI, crate / "Cargo.toml", output], check=True, capture_output=True)
        report = json.loads((output / "translation.json").read_text())
        blocked = {item["name"] for item in report["functions"] if item["todo"]}
        self.assertEqual(blocked, {"is_bad", "sourced", "loud", "Outer_source"})
        tests = []
        for at, (label, text, debug) in enumerate(rows):
            name, n = label.split()
            kind = CASES[name]
            call = {1: f"{name}({n})", None: f"{name}({'.None' if int(n) > 3 else f'.Some({n})'})"}.get(
                kind, f'{name}("a\\nb".clone(), {n})')
            if debug:
                body = (f".Ok(_) => assert false, .Err(e) => {{\n"
                        f"        assert show(e.value) == \"{text}\"\n        assert report(e.value) == \"{debug}\"\n    }}")
            else:
                body = f".Ok(v) => assert v == {text}, .Err(_) => assert false"
            tests.append(f'test "case {at}" {{\n    match (try {call}) {{ {body} }}\n}}')
        (output / "port_tests.blood").write_text("namespace baport\n\n" + "\n".join(tests) + "\n")
        result = subprocess.run(["blood", "test", "--engine", "native"], cwd=output, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"passed={len(rows)} failed=0", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
