"""Custom PartialEq::ne and divergent PartialOrd::partial_cmp dispatch exactly."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent

FIXTURE = """
#[derive(Copy, Clone)]
pub struct Weird { pub v: u32 }
impl PartialEq for Weird {
    fn eq(&self, other: &Self) -> bool { self.v == other.v }
    fn ne(&self, other: &Self) -> bool { false }  // divergent: always false even when different
}
impl PartialOrd for Weird {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(std::cmp::Ordering::Equal)  // divergent from lt
    }
    fn lt(&self, other: &Self) -> bool { self.v < other.v }
}
pub fn drive() -> u64 {
    let a = Weird { v: 1 };
    let b = Weird { v: 2 };
    let mut acc = 0u64;
    if a != b { acc += 1; }   // custom ne false -> not taken even though different
    if a == b { acc += 10; }  // false
    if a.ne(&b) { acc += 100; }  // direct: false
    if !a.ne(&b) { acc += 1000; } // taken
    if a < b { acc += 10000; }  // lt true
    // partial_cmp says Equal despite lt true — divergent ordering
    match a.partial_cmp(&b) {
        Some(std::cmp::Ordering::Equal) => acc += 100000,
        _ => {}
    }
    acc
}

"""

# ne returning false for different values must be honored (no negation of
# eq), and partial_cmp reporting Equal while lt is true must stay
# independent. Rust oracle on the pinned nightly: 111000.
ORACLE = 111000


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


class CustomComparisonDispatchTest(unittest.TestCase):
    def test_translates(self):
        data, _ = translate(FIXTURE)
        self.assertIsNone(entry(data, "drive")["todo"])

    def test_native_oracle(self):
        if not installed():
            self.skipTest("requires blood")
        data, out = translate(FIXTURE)
        test = out / "cmp_test.blood"
        test.write_text(
            'test "custom comparisons" {\n    assert baport.drive() == %du64\n}\n' % ORACLE
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        result = subprocess.run(
            ["blood", "--db", str(out / "blooddb"), "test", "--engine", "native", "cmp_test.blood"],
            cwd=out, env=env, capture_output=True, text=True,
        )
        self.assertIn("passed=1", result.stdout + result.stderr, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
