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
NIGHTLY = "nightly-2026-10-01"

SOURCE = """
pub trait Read {
    fn take(&mut self) -> Result<u8,u32>;
    fn position(&self) -> u32;
    fn extra(&self) -> u32;
}
pub struct Cursor<'a> { pub data:&'a [u8], pub index:usize }
impl Read for Cursor<'_> {
    fn take(&mut self) -> Result<u8,u32> {
        if self.index == self.data.len() { return Err(100); }
        let b = self.data[self.index];
        self.index += 1;
        Ok(b)
    }
    fn position(&self) -> u32 { self.index as u32 }
    fn extra(&self) -> u32 { std::process::id() }
}
pub fn unrelated<T:Read>(input:&T) -> u32 { input.extra() }
pub fn reject<T:Read,U>(input:&T) -> Result<U,u32> { Err(input.position()) }
pub fn consume<T:Read>(input:&mut T) -> Result<(),u32> {
    if input.take()? == 0 { return reject(input); }
    Ok(())
}
pub fn caller(input:&mut Cursor) -> Result<(),u32> { consume(input) }
pub struct Full { pub index:usize }
impl Read for Full {
    fn take(&mut self) -> Result<u8,u32> {
        if self.index == 2 { return Err(100); }
        self.index += 1;
        Ok(if self.index == 1 { 1 } else { 0 })
    }
    fn position(&self) -> u32 { self.index as u32 }
    fn extra(&self) -> u32 { 47 }
}
"""

ORACLE = """
fn main() {
    for index in 0..=2 {
        let mut full = Full { index };
        let mut input = Cursor { data: &[1, 0], index };
        let mut direct = Cursor { data: &[1, 0], index };
        for (result, end) in [
            (consume(&mut full), full.index),
            (consume(&mut direct), direct.index),
            (caller(&mut input), input.index),
        ] {
            println!("{} {}", result.err().unwrap_or(0), end);
        }
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup") and NIGHTLY in
    subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires native Blood and pinned rustc-dev",
)
class SliceWitness(unittest.TestCase):
    def test_partial_trait_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("consume", "consume__Cursor____", "reject", "reject__Cursor_______",
                         "caller", "unrelated"):
                self.assertIsNone(todos[name], name)
            self.assertTrue(todos["Cursor_____extra"])
            self.assertNotIn("impl BaTrait_Read for Cursor", (port / "port.blood").read_text())

            oracle = root / "oracle"
            source.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", f"+{NIGHTLY}", source, "-o", oracle], check=True)
            cases = subprocess.check_output([oracle], text=True).splitlines()
            self.assertEqual(len(cases), 9)
            tests = ["namespace baport"]
            for i, line in enumerate(cases):
                start, entry = divmod(i, 3)
                error, end = line.split()
                receiver = "Full {" if entry == 0 else "Cursor { data: [1, 0],"
                name = ("consume<Full>", "consume__Cursor____", "caller")[entry]
                tests.append(f"""
test "{name} from {start}" {{
    let input = {receiver} index: {start} }}
    let result: u32 = match (try {name}(mut input)) {{
        .Ok(_) => 0, .Err(e) => e.value
    }}
    assert result == {error}
    assert input.index == {end}
}}
""")
            (port / "dispatch_test.blood").write_text("\n".join(tests))
            native = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=9 passed=9 failed=0", output, output)
