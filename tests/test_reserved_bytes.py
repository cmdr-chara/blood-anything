"""Require a single vector and contiguous writes up to the published length."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

CLI = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"
APPEND = """
pub fn append(out: &mut Vec<u8>, n: u8) {
    out.reserve(3);
    unsafe {
        let ptr = out.as_mut_ptr().add(out.len());
        let used = match n {
            0..=2 => { ptr.write(n); 2 }
            3..=8 => { ptr.write(n); ptr.add(1).write(n + 1); 3 }
            _ => unreachable!(),
        };
        ptr.add(used - 1).write(255 - n);
        out.set_len(out.len() + used);
    }
}
"""


@unittest.skipUnless(shutil.which("blood"), "requires native Blood")
class ReservedBytes(unittest.TestCase):
    def test_prefix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port, oracle = root / "bytes.rs", root / "port", root / "oracle"
            rejected = {
                "wrong_offset": APPEND.replace("used - 1", "used - 2"),
                "short_reserve": APPEND.replace("reserve(3)", "reserve(2)"),
                "short_length": APPEND.replace("n + 1); 3", "n + 1); 2"),
                "observe": APPEND.replace("255 - n", "out.len() as u8"),
                "other": APPEND.replace("n: u8", "n: u8, second: &mut Vec<u8>")
                               .replace("out.as_mut_ptr()", "second.as_mut_ptr()"),
                "redirect": APPEND.replace("out.set_len", "out.clear(); out.set_len"),
            }
            # Compile the rejected examples only. They lack a proof that
            # set_len is safe and must never be called.
            source.write_text(APPEND + "".join(code.replace("fn append", f"fn {name}")
                                               for name, code in rejected.items()))
            subprocess.run([sys.executable, CLI, "translate", "--rustc", source, port],
                           check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["append"])
            for name in rejected:
                self.assertTrue(todos[name], name)
            source.write_text(APPEND + """
fn main() {
    for n in 0..=8 {
        let mut out = vec![9, 10];
        append(&mut out, n);
        println!("{:?}", out);
    }
    std::panic::set_hook(Box::new(|_| {}));
    assert!(std::panic::catch_unwind(|| append(&mut Vec::new(), 9)).is_err());
}
""")
            subprocess.run(["rustc", "+nightly-2026-10-01", source, "-o", oracle], check=True)
            expected = subprocess.check_output([oracle], text=True).splitlines()
            self.assertEqual(len(expected), 9)
            tests = ["namespace baport"]
            for n, line in enumerate(expected):
                data = json.loads(line)
                tests.append(f'test "append {n}" {{')
                tests.append("let out: Vec<u8> = [9, 10]")
                tests.append(f"append(mut out, {n})")
                tests.append(f"assert out.len() == {len(data)}")
                tests.extend(f"assert out[{i}] == {b}" for i, b in enumerate(data))
                tests.append("}")
            target = port / "append_test.blood"
            target.write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            self.assertIn("executed=9 passed=9 failed=0", output, output)
            target.write_text("""
namespace baport
test "invalid value" {
    let out: Vec<u8> = []
    append(mut out, 9)
}
""")
            run = subprocess.run(["blood", "test", "--engine", "native"], cwd=port,
                                 env=env, text=True, capture_output=True)
            output = run.stdout + run.stderr
            self.assertNotEqual(run.returncode, 0, output)
            self.assertIn("executed=1 passed=0 failed=1", output, output)
