import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
S = ROOT / "skills/blood-anything/scripts"
sys.path.insert(0, str(S))
from syntax_tree import analyze

AST = all(
    importlib.util.find_spec("tree_sitter_" + n)
    for n in ("rust", "go", "python", "javascript", "typescript")
) and importlib.util.find_spec("tree_sitter")
NATIVE = shutil.which("blood") and shutil.which("rustc")


@unittest.skipUnless(AST, "optional grammar packages")
class Trees(unittest.TestCase):
    def test_calls(self):
        for ext, code in [
            (".rs", "// fn fake() {}\nfn f(){ g(); } fn g(){}"),
            (".go", "package sample\nfunc f(){g()}\nfunc g(){}\n"),
            (".py", "def f(): g()\ndef g(): pass"),
            (".js", "const f=()=>g(); function g(){}"),
            (".ts", "function f():void {g()} function g(){}"),
            (".tsx", "function f(){return <i>{g()}</i>} function g(){}"),
        ]:
            with self.subTest(ext=ext):
                result = analyze(ext, code)
                self.assertEqual(result["function_count"], 2)
                self.assertEqual(result["functions"][0]["local_calls"], ["g"])

    def test_parse_error(self):
        self.assertTrue(analyze(".rs", "pub fn broken(")["syntax_error"])

    def test_reject(self):
        from rust_ast import Module

        for code in [
            "pub fn f(x:i32)->i32 {f(x)}",
            "pub fn f(x:i32)->i32 { panic!() }",
            "pub mod file;",
            "pub fn f(x:i32)->i32 {x as i32}",
            "pub fn f(x:i32)->i32 {let y: String = x; x}",
        ]:
            with self.subTest(code=code), self.assertRaises(ValueError):
                Module(code)

    @unittest.skipUnless(NATIVE, "native toolchain")
    def test_module(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "port"
            subprocess.run(
                [
                    sys.executable,
                    S / "ba.py",
                    "migrate",
                    ROOT / "examples/translate/module.rs",
                    out,
                    "--bench",
                    "--count",
                    "16",
                ],
                check=True,
            )
            data = json.loads((out / "translation.json").read_text())
            self.assertEqual(data["verified_samples"], 48)
            self.assertEqual(data["module"], "metrics::")
            timings = json.loads((out / "timings.json").read_text())
            self.assertEqual(len(timings["functions"]["sum"]["blood_ffi"]), 11)


@unittest.skipUnless(NATIVE, "native toolchain")
class Repair(unittest.TestCase):
    def test_agent_retry(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            src = path / "original.rs"
            src.write_text("pub fn twice(x: i32) -> i32 { x.checked_add(x).unwrap() }")
            agent = path / "agent.py"
            agent.write_text("""import json,sys
req=json.load(sys.stdin)
assert 'seed' not in req
if req['attempt']==1:
    print('namespace baport\\npub fn wrong(x: i32) -> i32 { x }')
else:
    assert 'signature drift' in req['error']
    print('namespace baport\\npub fn twice(x: i32) -> i32 { x + x }')
""")
            out = path / "verified"
            subprocess.run(
                [
                    sys.executable,
                    S / "ba.py",
                    "migrate",
                    src,
                    out,
                    "--count",
                    "8",
                    "--agent",
                    sys.executable,
                    agent,
                ],
                check=True,
                capture_output=True,
            )
            result = json.loads((out / "translation.json").read_text())
            self.assertEqual([x["ok"] for x in result["attempts"]], [False, False, False, True])
