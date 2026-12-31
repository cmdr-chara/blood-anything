"""Check generic Into<Box<dyn Error + Send + Sync>> and concrete instances."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed_option_payload import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BoxedErrorParameter(unittest.TestCase):
    def test_generic_and_specialized_conversions(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text("""
use std::error::Error;
type Cause = Box<dyn Error + Send + Sync>;
pub struct Failure { pub code: u32, pub cause: Option<Cause> }
pub fn wrapped(code: u32, err: impl Into<Cause>) -> Failure {
    Failure { code, cause: Some(err.into()) }
}
pub fn generic<E: Into<Cause>>(code: u32, err: E) -> Failure {
    Failure { code, cause: Some(err.into()) }
}
pub fn named(code: u32) -> Failure {
    wrapped(code, "hello")
}
pub fn forward<E: Into<Cause>>(err: E) -> Failure {
    generic(6, err)
}
pub fn weaker<U: Into<Box<dyn Error>>>(err: U) -> Option<Box<dyn Error>> {
    Some(err.into())
}
pub struct Weak { pub cause: Option<Box<dyn Error>> }
pub fn save_weak<U: Into<Box<dyn Error>>>(err: U) -> Weak {
    Weak { cause: Some(err.into()) }
}
pub struct Other;
impl Other {
    pub fn into(self) -> Cause { std::process::id().to_string().into() }
}
pub fn inherent(err: Other) -> Failure {
    Failure { code: 0, cause: Some(err.into()) }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            funcs = json.loads((port / "translation.json").read_text())["functions"]
            blocked = {f["name"] for f in funcs if f["todo"]}
            self.assertTrue({"weaker", "save_weak", "inherent"} <= blocked, blocked)
            self.assertFalse({"wrapped", "generic", "forward", "named"} & blocked, blocked)
            (port / "cause_test.blood").write_text("""namespace baport
priv struct CauseInput { bytes: Vec<u8> }
impl BaIntoSendSyncError for CauseInput {
    fn into_error(move value: Self) -> BaOpaqueError {
        assert value.bytes.len() == 2
        .Host { handle: value.bytes[1].to_u64() + 10u64 }
    }
}
test "conversion is invoked on the moved source" {
    let a = wrapped<CauseInput>(83, move CauseInput { bytes: [0, 9] })
    assert a.code == 83
    assert match move a.cause { .Some(.Host { handle: 19 }) => true, _ => false }
    let b = forward<CauseInput>(move CauseInput { bytes: [0, 44] })
    assert b.code == 6
    assert match move b.cause { .Some(.Host { handle: 54 }) => true, _ => false }
}
test "concrete text keeps its original value" {
    let item = named(4)
    assert item.code == 4
    assert match move item.cause { .Some(.Asstr { value: text }) => text == "hello", _ => false }
}
""")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "cause_test.blood"],
                cwd=port, capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:2400])
            self.assertIn("executed=2 passed=2 failed=0 skipped=0 refused=0", output)
