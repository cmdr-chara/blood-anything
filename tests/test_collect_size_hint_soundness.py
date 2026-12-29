"""collect rows must respect size_hint effects or refuse.

Vec::from_iter calls size_hint after the first successful next and again
inside the extend loop a number of times depending on unspecified capacity
behavior. The synthesized next-loop is exact only for effect-free size
hints; any undemonstrated override must refuse the demanding body.
"""
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

EFFECTFUL = """
pub struct Items(pub u32);
impl Iterator for Items {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 > 0 { self.0 -= 1; Some(self.0) } else { None }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.0 == 1 { panic!("hint effect") }
        (0, None)
    }
}
pub fn collect_plain<I: Iterator<Item = u32>>(it: I) -> u64 {
    let v: Vec<u32> = it.collect();
    v.len() as u64
}
pub fn drive() -> u64 {
    collect_plain(Items(2))
}
"""

PLAIN = EFFECTFUL.replace(
    '    fn size_hint(&self) -> (usize, Option<usize>) {\n        if self.0 == 1 { panic!("hint effect") }\n        (0, None)\n    }\n',
    "",
)


def translate(src):
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="csh"))
    source = tmp / "input.rs"
    source.write_text(src)
    out = tmp / "out"
    subprocess.run(
        ["python3", "skills/blood-anything/scripts/ba.py", "translate", "--rustc", str(source), str(out)],
        cwd=REPO, capture_output=True,
    )
    return json.load(open(out / "translation.json")), out


def installed():
    import shutil
    return shutil.which("blood") or pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood").exists()


def entry(data, name):
    for f in data["functions"]:
        if f["rust"].startswith(name):
            return f
    raise AssertionError(f"missing {name}")


ENUM_EFFECTFUL = """
pub struct HintFx(pub u32);
impl Iterator for HintFx {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 > 0 { self.0 -= 1; Some(self.0) } else { None }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.0 == 1 { panic!("hint effect") }
        (0, None)
    }
}
pub struct CopyIt { pub pos: u32, pub len: u32 }
impl Iterator for CopyIt {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}
pub fn cv_generic<I: Iterator>(it: I) -> usize {
    let v: Vec<_> = it.collect();
    v.len()
}
pub fn use_next<I: Iterator>(mut it: I) -> u64 {
    let mut s = 0u64;
    while let Some(_) = it.next() { s += 1; }
    s
}
pub fn drive_enum() -> u64 {
    cv_generic(HintFx(2).enumerate()) as u64
}
pub fn drive_enum_pos() -> u64 {
    cv_generic(CopyIt { pos: 0, len: 3 }.enumerate()) as u64
}
pub fn drive_next_pos() -> u64 {
    use_next(CopyIt { pos: 0, len: 3 }.enumerate())
}
"""


class CollectSizeHintSoundnessTest(unittest.TestCase):
    def test_effectful_size_hint_refused(self):
        # Never emit the next-loop for an implementor whose size_hint has
        # undemonstrated effects. The current refusal fires even earlier in
        # instance lowering; either way the body must not translate.
        data, _ = translate(EFFECTFUL)
        self.assertIsNotNone(entry(data, "drive")["todo"])

    def test_plain_collect_not_witness_refused(self):
        # A plain implementor must not be refused by the witness validation
        # itself: any remaining block is the independent instance-lowering
        # limitation, never "concrete trait witness".
        data, _ = translate(PLAIN)
        self.assertNotEqual(entry(data, "drive")["todo"], "concrete trait witness")

    def test_enumerate_forwarding_effectful_refused(self):
        data, _ = translate(ENUM_EFFECTFUL)
        self.assertEqual(entry(data, "drive_enum")["todo"], "concrete trait witness")
        self.assertIsNone(entry(data, "drive_enum_pos")["todo"])
        self.assertIsNone(entry(data, "drive_next_pos")["todo"])

    def test_enumerate_collect_positive_native(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(ENUM_EFFECTFUL)
        self.assertIsNone(entry(data, "drive_enum_pos")["todo"])
        test = out / "oracle_test.blood"
        test.write_text(
            'test "enum collect" {\n'
            "    assert baport.drive_enum_pos() == 3u64\n"
            "}\n"
            'test "enum next" {\n'
            "    assert baport.drive_next_pos() == 3u64\n"
            "}\n"
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "oracle_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=2", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
