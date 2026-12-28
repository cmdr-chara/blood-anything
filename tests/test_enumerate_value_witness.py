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

SOUNDNESS = """
pub struct Trick { pub pos: u32, pub polls: u32 }
impl Iterator for Trick {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.polls += 1;
        if self.pos < 2 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (7, Some(7))
    }
}
pub fn take_hint<I: Iterator>(it: I) -> usize {
    it.size_hint().0
}
pub fn take_one<I: Iterator>(mut it: I) -> Option<I::Item> {
    it.next()
}
pub fn drive_hint() -> u64 {
    take_hint(Trick { pos: 0, polls: 0 }.enumerate()) as u64
}
pub fn drive_nested() -> u64 {
    match take_one(Trick { pos: 0, polls: 0 }.enumerate().enumerate()) {
        Some((oi, (ii, x))) => oi as u64 * 10000 + ii as u64 * 100 + x as u64,
        None => 0,
    }
}
pub fn drive_past_none() -> u64 {
    let mut e = Trick { pos: 0, polls: 0 }.enumerate();
    let mut acc = 0u64;
    for _ in 0..5 {
        match e.next() {
            Some((i, x)) => acc = acc * 100 + i as u64 * 10 + x as u64 / 10,
            None => acc = acc * 100 + 99,
        }
    }
    acc
}
"""

NEGATIVE_FOLD = """
pub struct Seq { pub pos: u32 }
impl Iterator for Seq {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
}
pub fn fold_it<I: Iterator>(it: I) -> u64 {
    it.fold(0u64, |acc, _| acc + 1)
}
pub fn drive() -> u64 {
    fold_it(Seq { pos: 0 }.enumerate())
}
"""

NEGATIVE_UNTRANSLATABLE_HINT = """
pub struct Weird { pub pos: u32 }
impl Iterator for Weird {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        unsafe extern "C" { fn printf(fmt: *const core::ffi::c_char, ...) -> core::ffi::c_int; }
        (unsafe { printf(c"".as_ptr()) as usize }, Some(9))
    }
}
pub fn take_hint<I: Iterator>(it: I) -> usize {
    it.size_hint().0
}
pub fn drive() -> u64 {
    take_hint(Weird { pos: 2 }.enumerate()) as u64
}
"""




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

    def test_count_only_witness_refused(self):
        # count is a terminal row whose trait default loops on next. When no
        # body uses next directly the unified trait lacks the next row, the
        # default cannot be written, and the local witness cannot complete:
        # validation and emission agree on the refusal.
        data, _ = translate(NEGATIVE_COUNT)
        self.assertIsNone(entry(data, "count_rest")["todo"])
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")

    def test_custom_size_hint_override_nested_past_none(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(SOUNDNESS)
        for name in ["drive_hint", "drive_nested", "drive_past_none"]:
            self.assertIsNone(entry(data, name)["todo"], name)
        test = out / "sound_test.blood"
        test.write_text(
            'test "custom hint" {\n    assert baport.drive_hint() == 7u64\n}\n'
            'test "nested" {\n    assert baport.drive_nested() == 10u64\n}\n'
            'test "past none" {\n    assert baport.drive_past_none() == 112999999u64\n}\n'
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "sound_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=3", result.stdout + result.stderr, result.stdout + result.stderr)

    def test_fold_through_enumerate_refused(self):
        data, _ = translate(NEGATIVE_FOLD)
        self.assertIsNone(entry(data, "fold_it")["todo"])
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")

    def test_untranslatable_size_hint_not_defaulted(self):
        data, _ = translate(NEGATIVE_UNTRANSLATABLE_HINT)
        self.assertEqual(entry(data, "drive")["todo"], "concrete trait witness")



PARAM_FORWARDING = """
pub struct Seq { pub pos: u32 }
impl Iterator for Seq {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < 3 { self.pos += 1; Some(self.pos * 10) } else { None }
    }
}
pub fn consume<I: Iterator>(mut it: I) -> (Option<I::Item>, Option<I::Item>) {
    (it.next(), it.next())
}
pub fn drive_generic<I: Iterator>(it: I) -> (Option<(usize, I::Item)>, Option<(usize, I::Item)>) {
    consume(it.enumerate())
}
pub fn drive() -> u64 {
    let (a, b) = drive_generic(Seq { pos: 0 });
    let mut acc = 0u64;
    for item in [a, b] {
        if let Some((i, x)) = item {
            acc = acc * 1000 + i as u64 * 100 + x as u64;
        }
    }
    acc
}
"""


class EnumerateParamForwardingTest(unittest.TestCase):
    def test_generic_body_called_directly(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(PARAM_FORWARDING)
        self.assertIsNone(entry(data, "drive_generic")["todo"])
        test = out / "fwd_test.blood"
        test.write_text(
            'test "param forwarding" {\n    assert baport.drive() == 10120u64\n}\n'
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "fwd_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=1", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
