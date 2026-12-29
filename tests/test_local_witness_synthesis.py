"""Local Iterator witness synthesis: resolution-real validation.

A local iterator with primitive items and no dispatch-chain overrides must
have its unified-trait witness synthesized (terminal defaults, item rows).
Deviations that cannot be demonstrated exact must refuse translation of the
demanding body instead of emitting a package that fails blood check.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

FOLD_OVERRIDE = """
pub struct Ovr { pub pos: u32 }
impl Iterator for Ovr {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos) } else { None }
    }
    fn fold<B, F: FnMut(B, u32) -> B>(mut self, init: B, mut f: F) -> B {
        let mut acc = init;
        while let Some(x) = self.next() { acc = f(acc, x); }
        acc
    }
}
pub fn counter<I: Iterator>(it: I) -> usize { it.count() }
pub fn drive() -> u64 {
    counter(Ovr { pos: 0 }) as u64
}
"""

PLAIN_COUNT_ONLY = """
pub struct Pln { pub pos: u32 }
impl Iterator for Pln {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos) } else { None }
    }
}
pub fn counter<I: Iterator>(it: I) -> usize { it.count() }
pub fn drive() -> u64 {
    counter(Pln { pos: 0 }) as u64
}
"""

COUNT_AND_NEXT = """
pub struct Pln { pub pos: u32 }
impl Iterator for Pln {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos) } else { None }
    }
}
pub fn counter<I: Iterator>(it: I) -> usize { it.count() }
pub fn nexter<I: Iterator<Item = u32>>(mut it: I) -> u32 {
    let mut s = 0u32;
    while let Some(x) = it.next() { s += x; }
    s
}
pub fn drive() -> u64 {
    counter(Pln { pos: 0 }) as u64 * 100u64 + nexter(Pln { pos: 0 }) as u64
}
"""


def translate(src):
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="lws"))
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", "skills/blood-anything/scripts/ba.py", "translate", "--rustc", str(source), str(out)],
        cwd=REPO, capture_output=True,
    )
    return json.load(open(out / "translation.json")), out


def entry(data, name):
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


def installed():
    return shutil.which("blood") or pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood").exists()


class LocalWitnessSynthesisTest(unittest.TestCase):
    def test_fold_override_count_refused(self):
        # count dispatches through fold in core; an undemonstrated fold
        # override makes the next-loop default unsound, so the body is
        # refused rather than emitted broken.
        data, _ = translate(FOLD_OVERRIDE)
        self.assertIsNone(entry(data, "counter")["todo"])
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")

    def test_count_only_trait_refused(self):
        # Without any next user the unified trait has no next row, the
        # terminal default cannot be written, and the witness is incomplete:
        # refuse instead of emitting a package failing blood check.
        data, _ = translate(PLAIN_COUNT_ONLY)
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")

    def test_count_with_next_row_witness_native(self):
        # With next in the unified trait the terminal default is exact for
        # an implementor overriding nothing: count = 3, sum = 1+2+3 = 6.
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(COUNT_AND_NEXT)
        self.assertIsNone(entry(data, "drive")["todo"], entry(data, "drive"))
        test = out / "oracle_test.blood"
        test.write_text(
            'test "count and next witness" {\n'
            "    assert baport.drive() == 306u64\n"
            "}\n"
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "oracle_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=1", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
