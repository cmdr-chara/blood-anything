import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ResultTupleError(unittest.TestCase):
    def translate(self, root: Path, text: str):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True)
        return port

    def test_or_pattern_tuple_error_and_conversion(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        port = self.translate(root, r"""
pub enum MyError { Text(String), TooMany }
impl From<String> for MyError {
    fn from(error: String) -> Self { MyError::Text(error) }
}
pub fn finish(result: Result<u32, (u32, String)>) -> Result<(), MyError> {
    let (Ok(rows) | Err((rows, _))) = result;
    if rows > 100 {
        return Err(MyError::TooMany);
    }
    match result {
        Ok(_) => Ok(()),
        Err((_, e)) => Err(e)?,
    }
}
pub struct Token(pub u8);
impl Clone for Token { fn clone(&self) -> Self { Token(self.0 + 1) } }
pub fn moving_or(result: Result<Token, Token>) -> Token {
    let (Ok(token) | Err(token)) = result;
    token
}
""")
        report = json.loads((port / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["finish"]["todo"])
        self.assertIsNone(functions["moving_or"]["todo"])

        oracle = root / "oracle.rs"
        oracle.write_text("#[derive(Debug)]\n" + (root / "input.rs").read_text() + r"""
fn main() {
    println!("moves:{}:{}", moving_or(Ok(Token(17))).0, moving_or(Err(Token(253))).0);
    for (name, result) in [
        ("ok", format!("{:?}", finish(Ok(3)))),
        ("ok_many", format!("{:?}", finish(Ok(101)))),
        ("err", format!("{:?}", finish(Err((7, "bad".to_string()))))),
        ("err_many", format!("{:?}", finish(Err((101, "bad".to_string()))))),
    ] {
        println!("{name}:{result}");
    }
}
""")
        subprocess.run(["rustc", oracle, "-o", root / "oracle"], check=True)
        rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
        self.assertEqual(rows, [
            "moves:17:253",
            "ok:Ok(())",
            "ok_many:Err(TooMany)",
            'err:Err(Text("bad"))',
            "err_many:Err(TooMany)",
        ])

        (port / "finish_test.blood").write_text(r"""
namespace baport

test "or pattern tuple error" {
    assert moving_or(.Ok(Token { field0: 17u8 })).field0 == 17u8
    assert moving_or(.Err(Token { field0: 253u8 })).field0 == 253u8
    assert match (try finish(.Ok(3))) { .Ok(_) => true, .Err(_) => false }
    assert match (try finish(.Ok(101))) { .Ok(_) => false, .Err(e) => match e.value { .TooMany => true, _ => false } }
    assert match (try finish(.Err((7, "bad".clone())))) { .Ok(_) => false, .Err(e) => match e.value { .Text { field0: text } => text == "bad", _ => false } }
    assert match (try finish(.Err((101, "bad".clone())))) { .Ok(_) => false, .Err(e) => match e.value { .TooMany => true, _ => false } }
}
""")
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
            cwd=port, env=env, capture_output=True, text=True, check=True,
        )
        self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", root / "db", "finish_test.blood"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(
            "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
            native.stdout,
        )


if __name__ == "__main__":
    unittest.main()
