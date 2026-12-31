"""Only a direct tail call can consume a captured field inside its branch."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed_option_payload import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OnceTail(unittest.TestCase):
    def test_move_in_disjoint_tails(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text("""
pub struct Token(pub Vec<u8>);
impl Token {
    pub fn perform(self, marker: u8) -> Result<(), u8> {
        if self.0.len() > 0 { Err(marker) } else { Ok(()) }
    }
}
pub struct Holder(pub Token);
pub fn dispatch(holder: Holder, flag: bool, v: u8) -> Result<(), u8> {
    let run = |arg: u8| { holder.0.perform(arg).map_err(|e| e + 1) };
    if flag { run(v) } else { let q = 3; run(q) }
}
pub fn indirect(holder: Holder, v: u8) -> Result<(), u8> {
    let run = |arg: u8| { holder.0.perform(arg).map_err(|e| e + 1) };
    let other = run;
    other(v)
}
pub fn handle(holder: Holder, v: u8) -> Result<(), u8> {
    let run = |arg: u8| { holder.0.perform(arg).map_err(|e| e + 1) };
    if run(v).is_ok() { Err(v) } else { Ok(()) }
}
pub fn change(holder: Holder, v: u8, counter: &mut u8) -> Result<(), u8> {
    let run = |arg: u8| { holder.0.perform(arg).map_err(|e| { *counter = e; e + 1 }) };
    run(v)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            funcs = json.loads((port / "translation.json").read_text())["functions"]
            self.assertEqual({f["name"] for f in funcs if f["todo"]}, {"indirect", "handle", "change"})
            (port / "once_test.blood").write_text("""namespace baport
test "exactly one field moves to the selected operation" {
    for flag in [true, false] {
        let empty = Holder { field0: Token { field0: [] } }
        let ok = try dispatch(move empty, flag, 11)
        assert ok is .Ok(_)
        let full = Holder { field0: Token { field0: [1] } }
        let failed = try dispatch(move full, flag, 11)
        let expected = if flag { 12u8 } else { 4u8 }
        assert match failed { .Err(e) => e.value == expected, _ => false }
    }
}
""")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "once_test.blood"],
                cwd=port, capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:2400])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)
