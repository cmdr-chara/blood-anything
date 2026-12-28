"""Enumerate<I> passed by value through generic functions: witness synthesis."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

POSITIVE = """
pub struct Seq { pub pos: u32 }
impl Iterator for Seq {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
}
pub fn take_three<I: Iterator>(mut it: I) -> (Option<I::Item>, Option<I::Item>, Option<I::Item>, Option<I::Item>) {
    (it.next(), it.next(), it.next(), it.next())
}
pub fn take_two<I: Iterator>(mut it: I) -> (Option<I::Item>, usize) {
    let a = it.next();
    let hint = it.size_hint();
    (a, hint.0)
}
pub fn drive() -> u64 {
    let (a, b, c, d) = take_three(Seq { pos: 0 }.enumerate());
    let mut acc = 0u64;
    for item in [a, b, c] {
        if let Some((i, x)) = item {
            acc = acc * 10 + i as u64;
            acc = acc * 1000 + x as u64;
        }
    }
    if d.is_some() { acc += 1000000; }
    let (e, hint) = take_two(Seq { pos: 0 }.enumerate());
    if let Some((i, x)) = e {
        acc += i as u64 * 100 + x as u64;
    }
    acc + hint as u64
}
"""

NEGATIVE_COUNT = """
pub struct Seq { pub pos: u32 }
impl Iterator for Seq {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
}
pub fn count_rest<I: Iterator>(it: I) -> usize {
    it.count()
}
pub fn drive() -> u64 {
    count_rest(Seq { pos: 0 }.enumerate()) as u64
}
"""

ORACLE = 1010202040


def translate(src: str):
    tmp = pathlib.Path(tempfile.mkdtemp())
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc", str(source), str(out)],
        capture_output=True,
    )
    return json.load(open(out / "translation.json")), out


def entry(data, name):
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


def installed():
    return shutil.which("blood") or pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood").exists()


class EnumerateValueWitnessTest(unittest.TestCase):
    def test_generic_functions_translate(self):
        data, _ = translate(POSITIVE)
        for name in ["take_three", "take_two", "drive"]:
            self.assertIsNone(entry(data, name)["todo"], name)

    def test_position_oracle_native(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(POSITIVE)
        self.assertIsNone(entry(data, "drive")["todo"])
        test = out / "oracle_test.blood"
        test.write_text(
            'test "enumerate position oracle" {\n'
            f"    assert baport.drive() == {ORACLE}u64\n"
            "}\n"
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "oracle_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=1", result.stdout + result.stderr, result.stdout + result.stderr)

    def test_unsupported_operation_refused(self):
        data, _ = translate(NEGATIVE_COUNT)
        self.assertIsNone(entry(data, "count_rest")["todo"])
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")


if __name__ == "__main__":
    unittest.main()
