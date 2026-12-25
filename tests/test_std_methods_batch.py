import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = '''pub fn resize_grow(mut v: Vec<u32>) -> Vec<u32> {
    v.resize(4, 7);
    v
}
pub fn resize_shrink(mut v: Vec<u32>) -> Vec<u32> {
    v.resize(1, 7);
    v
}
pub fn resize_zero(mut v: Vec<u32>) -> usize {
    v.resize(0, 7);
    v.len()
}
pub fn resize_effects(mut log: Vec<u64>) -> (Vec<u32>, Vec<u64>) {
    log.push(1);
    let mut v = vec![3u32];
    v.resize({ log.push(2); 3 }, { log.push(3); 9u32 });
    log.push(4);
    (v, log)
}
pub fn hay(h: &str, needle: &str) -> bool {
    h.contains(needle)
}
pub fn hay_char(h: &str) -> bool {
    h.contains('l')
}
pub fn find_pos(h: &str) -> u64 {
    h.find("ll").map(|i| i as u64).unwrap_or(99)
}
pub fn find_ch(h: &str) -> u64 {
    h.find('l').map(|i| i as u64).unwrap_or(99)
}
pub fn find_multi() -> u64 {
    "aébé".find('é').map(|i| i as u64).unwrap_or(99)
}
pub fn find_multi_miss() -> u64 {
    "aébé".find('z').map(|i| i as u64).unwrap_or(99)
}
pub fn find_miss(h: &str) -> u64 {
    h.find("zz").map(|i| i as u64).unwrap_or(99)
}
pub fn conv_ok(len: usize) -> Option<u32> {
    u32::try_from(len).ok()
}
pub fn conv_effect(mut log: Vec<u64>) -> (Option<u32>, Vec<u64>) {
    log.push(1);
    let r = u32::try_from({ log.push(2); 5usize }).ok();
    log.push(3);
    (r, log)
}
pub fn take_vec(mut v: Vec<u32>) -> Vec<u32> {
    let old = std::mem::take(&mut v);
    if !v.is_empty() { return vec![99]; }
    old
}
pub fn take_int() -> u64 {
    let mut x: u64 = 42;
    let old = std::mem::take(&mut x);
    if x != 0 { return 999; }
    old
}
pub fn join_texts(parts: Vec<String>) -> String {
    parts.join(",")
}
pub fn join_one() -> String {
    ["solo"].join(",")
}
pub fn join_none() -> String {
    let v: Vec<&str> = vec![];
    v.join(",")
}
pub fn join_effects(mut log: Vec<u64>) -> (String, Vec<u64>) {
    log.push(1);
    let r = [{ log.push(2); "x" }, { log.push(3); "y" }].join({ log.push(4); "|" });
    log.push(5);
    (r, log)
}
pub fn tfv_match(amount: usize) -> u64 {
    match u64::try_from(amount) {
        Ok(n) => n,
        Err(_) => 999,
    }
}
pub fn tfv_widen(x: u8) -> u32 {
    match u32::try_from(x) {
        Ok(n) => n,
        Err(_) => 999,
    }
}
pub fn tfv_effect(mut log: Vec<u64>) -> (u64, Vec<u64>) {
    log.push(1);
    let r = match u64::try_from({ log.push(2); 42usize }) {
        Ok(n) => n,
        Err(_) => 0,
    };
    log.push(3);
    (r, log)
}
pub struct Project(Vec<u32>);
impl Project {
    pub fn resize(&self) -> u32 {
        77
    }
    pub fn contains(&self) -> bool {
        true
    }
    pub fn find(&self) -> u32 {
        88
    }
}
pub fn project_methods(p: &Project) -> (u32, bool, u32) {
    (p.resize(), p.contains(), p.find())
}
pub enum Wrapped { N(std::num::TryFromIntError) }
impl From<std::num::TryFromIntError> for Wrapped {
    fn from(e: std::num::TryFromIntError) -> Self { Wrapped::N(e) }
}
pub fn widen_returned(x: usize) -> Result<u64, std::num::TryFromIntError> { u64::try_from(x) }
pub fn widen_stored(x: usize) -> u64 { let r = u64::try_from(x); if r.is_ok() { 1 } else { 2 } }
pub fn widen_question(x: usize) -> Result<u64, Wrapped> { Ok(u64::try_from(x)?) }
pub fn widen_same(x: usize) -> Result<u64, std::num::TryFromIntError> { let v = u64::try_from(x)?; Ok(v + 1) }
pub fn next(n: &mut usize) -> usize { *n += 1; *n - 1 }
pub fn resize_row(mut g: Vec<Vec<u32>>, n: &mut usize) -> Vec<Vec<u32>> { g[next(n)].resize(2, 5); g }
pub fn take_row(g: &mut Vec<Vec<u8>>, n: &mut usize) -> Vec<u8> { std::mem::take(&mut g[next(n)]) }
// Negative probes: these must stay TODO.
pub fn empty_match(x: u8) -> u32 { match u32::try_from(x) { Ok(v) => v, Err(e) => match e {} } }
pub fn resize_string_clone(v: Vec<String>) -> Vec<String> {
    let mut w = v;
    w.resize(3, String::from("x"));
    w
}
struct HandClone {
    x: u32,
}
impl Clone for HandClone {
    fn clone(&self) -> Self {
        HandClone { x: self.x + 0 }
    }
}
pub fn resize_handwritten(v: Vec<HandClone>, fill: HandClone) -> usize {
    let mut w = v;
    w.resize(3, fill);
    w.len()
}
'''


class StdMethodsBatchTest(unittest.TestCase):
    def translate(self):
        root = tempfile.mkdtemp()
        src = os.path.join(root, "src")
        os.makedirs(src)
        open(os.path.join(root, "Cargo.toml"), "w").write(
            '[package]\nname="pp"\nversion="0.1.0"\nedition="2021"\n')
        open(os.path.join(src, "lib.rs"), "w").write(PROBE)
        out = os.path.join(root, "out")
        subprocess.run(
            ["python3", "skills/blood-anything/scripts/ba.py", "translate",
             os.path.join(root, "Cargo.toml"), out, "--rustc"],
            cwd=ROOT, capture_output=True)
        return out

    def test_methods(self):
        out = self.translate()
        data = json.load(open(os.path.join(out, "translation.json")))
        names = {f["name"] for f in data["functions"] if not f.get("todo")}
        for want in ("resize_grow", "resize_shrink", "resize_zero",
                     "resize_effects", "hay", "hay_char", "find_pos",
                     "find_miss", "find_ch", "find_multi", "find_multi_miss", "conv_ok", "conv_effect",
                     "take_vec", "take_int", "join_texts", "join_one",
                     "join_none", "join_effects", "project_methods",
                     "tfv_match", "tfv_widen", "tfv_effect"):
            self.assertIn(want, names)
        todos = {f["name"]: f.get("todo") for f in data["functions"] if f.get("todo")}
        self.assertIn("resize_handwritten", todos)
        self.assertIn("empty_match", todos)
        for want in ("widen_returned", "widen_stored", "widen_question", "widen_same", "resize_row", "take_row"):
            self.assertIn(want, names)
        self.assertNotIn("resize_string_clone", todos)
        open(os.path.join(out, "port_test.blood"), "w").write('''namespace baport
test "std methods batch" {
    assert resize_grow([3u32, 4u32]) == [3u32, 4u32, 7u32, 7u32]
    assert resize_shrink([3u32, 4u32]) == [3u32]
    assert resize_grow([]) == [7u32, 7u32, 7u32, 7u32]
    assert resize_zero([5u32, 6u32]) == 0
    let (rv, rlog) = resize_effects([])
    assert rv == [3u32, 9u32, 9u32]
    assert rlog == [1, 2, 3, 4]
    assert hay("hello", "ell")
    assert !hay("hello", "zz")
    assert hay_char("hello")
    assert !hay_char("hey")
    assert find_pos("hello") == 2
    assert find_miss("hello") == 99
    assert find_ch("hello") == 2
    assert find_ch("hey") == 99
    assert find_multi() == 1
    assert find_multi_miss() == 99
    assert (match conv_ok(5) { .Some(v) => v, .None => 99 }) == 5
    assert (match conv_ok(5000000000) { .Some(v) => 1u64, .None => 0u64 }) == 0
    assert (match conv_ok(4294967295) { .Some(v) => v, .None => 0 }) == 4294967295
    let (cr, clog) = conv_effect([])
    assert (match cr { .Some(v) => v, .None => 99 }) == 5
    assert clog == [1, 2, 3]
    assert take_vec([1u32, 2u32]) == [1u32, 2u32]
    assert take_int() == 42
    assert resize_string_clone(["a".clone()]) == ["a".clone(), "x".clone(), "x".clone()]
    assert join_texts(["a".clone(), "b".clone()]) == "a,b"
    assert join_texts([]) == ""
    assert join_one() == "solo"
    assert join_none() == ""
    let (jr, jlog) = join_effects([])
    assert jr == "x|y"
    assert jlog == [1, 2, 3, 4, 5]
    let p = Project { field0: [] }
    let (pz, pc, pf) = project_methods(p)
    assert pz == 77
    assert pc
    assert pf == 88
    assert tfv_match(42) == 42
    assert tfv_match(18446744073709551615) == 18446744073709551615
    assert tfv_widen(255) == 255
    let (tr, tlog) = tfv_effect([])
    assert tr == 42
    assert tlog == [1, 2, 3]
    assert (try widen_returned(7)).ok() == Option<u64>.Some(7)
    assert widen_stored(4) == 1
    assert (try widen_question(9)).ok() == Option<u64>.Some(9)
    assert (try widen_same(9)).ok() == Option<u64>.Some(10)
    let at = 1
    assert resize_row([[1u32], [2u32]], mut at) == [[1u32], [2u32, 5u32]]
    assert at == 2
    let rows: Vec<Vec<u8>> = [[1u8], [2u8]]
    let row = 1
    assert take_row(mut rows, mut row) == [2u8]
    assert rows == [[1u8], []]
    assert row == 2
}
''')
        r = subprocess.run(["blood", "test"], cwd=out, capture_output=True)
        output = r.stdout + r.stderr
        self.assertIn(b"passed=1", output, output[-500:])
        self.assertIn(b"failed=0", output, output[-500:])
        self.assertIn(b"refused=0", output, output[-500:])


if __name__ == "__main__":
    unittest.main()
