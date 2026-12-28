"""Enumerate::nth exact core semantics: inner delegation, count jump on success only."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

FIXTURE = """
pub struct NF { pub pos: u32 }
impl Iterator for NF {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.pos += 1;
        match self.pos {
            1 => Some(10),
            2 => None,
            3 => Some(20),
            4 => Some(21),
            _ => None,
        }
    }
}
pub fn drive_nth_fail() -> u64 {
    let mut it = NF { pos: 0 }.enumerate();
    let mut acc = match it.nth(1) {
        Some((i, x)) => 9000 + i as u64 * 100 + x as u64,
        None => 0,
    };
    for _ in 0..3 {
        match it.next() {
            Some((i, x)) => acc = acc * 1000 + i as u64 * 100 + x as u64,
            None => acc = acc * 1000 + 999,
        }
    }
    acc
}
pub fn drive_nth_ok() -> u64 {
    let mut it = NF { pos: 0 }.enumerate();
    let mut acc = match it.nth(0) {
        Some((i, x)) => i as u64 * 100 + x as u64,
        None => 0,
    };
    for _ in 0..4 {
        match it.next() {
            Some((i, x)) => acc = acc * 1000 + i as u64 * 100 + x as u64,
            None => acc = acc * 1000 + 999,
        }
    }
    acc
}
pub fn drive_nth_skip2() -> u64 {
    let mut it = NF { pos: 0 }.enumerate();
    let mut acc = match it.nth(2) {
        Some((i, x)) => i as u64 * 100 + x as u64,
        None => 777,
    };
    match it.next() {
        Some((i, x)) => acc = acc * 1000 + i as u64 * 100 + x as u64,
        None => acc = acc * 1000 + 999,
    }
    acc
}

"""

# Rust oracle on the pinned nightly nightly-2026-10-01: a failed nth leaves
# the enumerate count unchanged even though the inner consumed items, so the
# next pair reuses index 0; a successful nth jumps the count by n + 1.
ORACLE_FAIL = 20121999
ORACLE_OK = 10999120221999
ORACLE_SKIP2 = 777020

INNER_WITNESS = """
impl baport.BaTrait_std_iter_Iterator<u32> for baport.NF {
    fn next(mut arg0: Self) -> Option<u32> {
        arg0.pos += 1u32
        if arg0.pos == 1u32 { Option<u32>.Some(10u32) }
        else if arg0.pos == 2u32 { Option<u32>.None }
        else if arg0.pos == 3u32 { Option<u32>.Some(20u32) }
        else if arg0.pos == 4u32 { Option<u32>.Some(21u32) }
        else { Option<u32>.None }
    }
    fn nth(mut arg0: Self, arg1: u64) -> Option<u32> {
        let n = arg1
        let out: Option<u32> = .None
        loop {
            match baport.BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => {
                    if n == 0u64 { out = .Some(v); break }
                    n -= 1u64
                },
                .None => break,
            }
        }
        out
    }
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


class EnumerateNthSemanticsTest(unittest.TestCase):
    def test_drives_translate(self):
        data, _ = translate(FIXTURE)
        for name in ["drive_nth_fail", "drive_nth_ok", "drive_nth_skip2"]:
            self.assertIsNone(entry(data, name)["todo"], name)

    def test_nth_native_oracle(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(FIXTURE)
        test = out / "nth_test.blood"
        test.write_text(
            INNER_WITNESS
            + 'test "nth fail keeps count" {\n    assert baport.drive_nth_fail() == %du64\n}\n' % ORACLE_FAIL
            + 'test "nth ok jumps count" {\n    assert baport.drive_nth_ok() == %du64\n}\n' % ORACLE_OK
            + 'test "nth skip2 none consumed" {\n    assert baport.drive_nth_skip2() == %du64\n}\n' % ORACLE_SKIP2
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "nth_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=3", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
