import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


def translate(source_text, root, *flags):
    src = Path(root) / "probe.rs"
    src.write_text(source_text)
    out = Path(root) / "out"
    subprocess.run([*CLI, str(src), str(out), *flags], cwd=ROOT, check=True, capture_output=True)
    report = json.loads((out / "translation.json").read_text())
    return report, {f["name"]: f for f in report["functions"]}, out


# Literal copies of the serde_json MapKeySerializer writeback shape: a
# single-field carrier struct moving a mutable borrow onward, consumed by
# value. Mutations through the wrapper must land in the owner exactly once.
WRAPPER = '''
pub struct Inner { pub v: u64 }
struct Wrap<'a> { ser: &'a mut Inner }
impl<'a> Wrap<'a> {
    fn bump(self) { self.ser.v += 1; }
    fn bump_twice(self) { self.ser.v += 2; }
}
pub fn make(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump();
    x.v
}
pub fn make2(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump_twice();
    x.v * 10
}
pub fn entry(seed: u64) -> u64 {
    let mut i = Inner { v: seed % 100 };
    make(&mut i) + make2(&mut i)
}
'''

# Literal copy of the serde_json tri!/map_err handwritten propagation shape
# from ser.rs: the macro expands to a match on Ok/Err where the Err arm is a
# bare `return Err(e)` propagation, applied to a `.map_err(...)` receiver.
TRI = '''
pub mod io {
    pub struct Error;
    pub type Result<T> = std::result::Result<T, Error>;
}
pub struct Error { inner: io::Error }
impl Error {
    pub fn io(e: io::Error) -> Error { Error { inner: e } }
}
pub struct Fmt;
impl Fmt {
    pub fn write_i32(&self, v: i32) -> io::Result<()> { if v > 0 { Ok(()) } else { Err(io::Error) } }
}
pub struct Ser { pub formatter: Fmt }
struct Wrap<'a> { ser: &'a mut Ser }
macro_rules! tri {
    ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Err(e) } };
}
impl<'a> Wrap<'a> {
    pub fn serialize_i32(self, value: i32) -> Result<(), Error> {
        tri!(self.ser.formatter.write_i32(value).map_err(Error::io));
        self.ser.formatter.write_i32(value).map_err(Error::io)
    }
}
pub fn probe(v: i32) -> i32 {
    let mut s = Ser { formatter: Fmt };
    match (Wrap { ser: &mut s }).serialize_i32(v) {
        Ok(()) => 1,
        Err(_) => -1,
    }
}
'''

# Literal copy of the regex ReplacerRef::no_expansion delegation shape: a
# tuple struct carrying one mutable borrow, method delegating through it.
REPLACER = '''
pub trait Replacer {
    fn no_expansion(&mut self) -> Option<u32>;
}
pub struct ReplacerRef<'a, R>(&'a mut R);
impl<'a, R: Replacer> Replacer for ReplacerRef<'a, R> {
    fn no_expansion(&mut self) -> Option<u32> {
        self.0.no_expansion()
    }
}
pub struct Lit { pub v: u32 }
impl Replacer for Lit {
    fn no_expansion(&mut self) -> Option<u32> {
        self.v += 1;
        if self.v % 3 == 0 { Some(self.v) } else { None }
    }
}
pub fn probe(seed: u32) -> u32 {
    let mut lit = Lit { v: seed % 7 };
    let mut total = 0u32;
    for _ in 0..3 {
        let mut r = ReplacerRef(&mut lit);
        if let Some(v) = r.no_expansion() { total += v; }
    }
    total * 100 + lit.v
}
'''

# Literal copies of TheAlgorithms/Rust math/random.rs: IterMut carrying the
# generator borrow, with next() delegating into the owner.
RANDOM = '''
pub struct PCG32 {
    state: u64,
    multiplier: u64,
    increment: u64,
}
pub struct IterMut<'a> {
    pcg: &'a mut PCG32,
}
impl PCG32 {
    pub fn new(seed: u64, multiplier: u64, stream: u64) -> Self {
        let increment = (stream << 1) | 1;
        let mut pcg = PCG32 { state: 0, multiplier, increment };
        pcg.next();
        pcg.state = pcg.state.wrapping_add(seed);
        pcg.next();
        pcg
    }
    #[inline]
    pub fn next(&mut self) {
        self.state = self
            .state
            .wrapping_mul(self.multiplier)
            .wrapping_add(self.increment);
    }
    #[inline]
    pub fn get_u32(&mut self) -> u32 {
        self.next();
        let state = self.state;
        let xorshifted = (((state >> 18) ^ state) >> 27) as u32;
        let rot = (state >> 59) as u32;
        xorshifted.rotate_right(rot)
    }
}
impl Iterator for IterMut<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<Self::Item> {
        Some(self.pcg.get_u32())
    }
}
pub fn probe(seed: u64) -> u64 {
    let mut pcg = PCG32::new(seed, 6364136223846793005_u64, 1442695040888963407_u64 % (1u64 << 63));
    let mut it = IterMut { pcg: &mut pcg };
    let a = it.next().unwrap_or(0) as u64;
    let b = it.next().unwrap_or(0) as u64;
    (a << 20) ^ b
}
'''

NEGATIVES = '''
pub struct Inner { pub v: u64 }
struct Wrap<'a> { ser: &'a mut Inner }
struct Tup<'a>(&'a mut Inner);
struct SliceWrap<'a> { haystack: &'a mut [u8] }
impl<'a> Wrap<'a> {
    fn bump(self) { self.ser.v += 1; }
}
pub fn returned(x: &mut Inner) -> Wrap<'_> { Wrap { ser: x } }
pub fn returned_tup(x: &mut Inner) -> Tup<'_> { Tup(x) }
pub fn stored(x: &mut Inner) -> u64 {
    let mut v = Vec::new();
    if x.v > 100 { v.push(Wrap { ser: x }); }
    x.v
}
pub fn ok_use(x: &mut Inner) -> u64 {
    let w = Wrap { ser: x };
    w.bump();
    x.v
}
pub fn entry(seed: u64) -> u64 {
    let mut i = Inner { v: seed % 50 };
    ok_use(&mut i)
}
'''


class LoanWrapperTest(unittest.TestCase):
    def test_writeback_exactness_against_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(WRAPPER, root, "--verify", "--edges", "--count", "40")
            for name in ("make", "make2", "entry"):
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_tri_map_err_handwritten_propagation(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(TRI, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)
            (out / "port_test.blood").write_text('''namespace baport
test "tri map_err propagation converts once on the failure path" {
    assert probe(5) == 1
    assert probe(0) == -1
    assert probe(-3) == -1
    assert probe(1) == 1
}
''')
            result = subprocess.run(["blood", "test"], cwd=out, capture_output=True, text=True)
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)

    def test_replacer_ref_delegation_literal_copy(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(REPLACER, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertIsNone(items["ReplacerRef__a__R__no_expansion"]["todo"],
                              items["ReplacerRef__a__R__no_expansion"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_iter_mut_next_literal_copy(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(RANDOM, root, "--verify", "--edges", "--count", "40")
            self.assertIsNone(items["IterMut_____next"]["todo"], items["IterMut_____next"]["todo"])
            self.assertIsNone(items["probe"]["todo"], items["probe"]["todo"])
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_returned_or_stored_wrappers_stay_todo(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = translate(NEGATIVES, root)
            self.assertEqual(items["returned"]["todo"], "loan wrapper return")
            self.assertEqual(items["returned_tup"]["todo"], "loan wrapper return")
            self.assertEqual(items["stored"]["todo"], "stored loan wrapper")
            self.assertIsNone(items["ok_use"]["todo"], items["ok_use"]["todo"])
            # A single-field carrier of a mutable slice borrow is not a sized
            # owned referent, so it keeps the classic diagnosis instead of
            # becoming transparent.
            diagnostics = "\\n".join(report.get("diagnostics", []))
            self.assertNotIn("SliceWrap", json.dumps({f["name"]: f.get("instances") for f in report["functions"]}))



# Hostile wrapper uses from review: field reassignment, returns, enum/tuple/
# container storage must all stay todo; direct receiver, write-through and
# re-aliased receivers verify bit-exact against Rust.
HOSTILE_W = '''pub struct W<'a> {
    pub r: &'a mut u32,
}
impl<'a> W<'a> {
    pub fn add(self, n: u32) {
        *self.r = self.r.wrapping_add(n);
    }
    pub fn bump(&mut self) {
        *self.r = self.r.wrapping_add(1);
    }
}

// case 1: field reassignment must be TODO
pub fn case_reassign(seed: u32) -> u32 {
    let mut a = seed % 7;
    let mut b = 5u32;
    let mut w = W { r: &mut a };
    w.bump();
    w.r = &mut b;
    w.bump();
    a
}

// case 2: return-through-function must be TODO
fn idw<'a>(w: W<'a>) -> W<'a> {
    w
}
pub fn case_identity(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let w2 = idw(w);
    w2.add(3);
    a
}

// case 3: wrapper inside Option must be TODO
pub fn case_option(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let o = Some(w);
    if let Some(q) = o {
        q.add(5);
    }
    a
}

// case 4: wrapper inside tuple must be TODO
pub fn case_tuple(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let t = (w, 1u32);
    t.0.add(t.1);
    a
}

// case container: wrapper in Vec must be TODO
pub fn case_vec(seed: u32) -> u32 {
    let mut a = seed % 7;
    let w = W { r: &mut a };
    let mut v = Vec::new();
    v.push(w);
    for q in v {
        q.add(5);
    }
    a
}

// positive: direct receiver use and write-through still translate exactly
pub fn case_direct(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    w.add(seed % 5);
    a
}

// positive: write through the field
pub fn case_write_through(seed: u32) -> u32 {
    let mut a = seed % 11;
    let mut w = W { r: &mut a };
    w.bump();
    *w.r = w.r.wrapping_add(2);
    a
}

// positive: let re-alias chains as receivers
pub fn case_realias(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    let w2 = w;
    w2.add(4);
    a
}
'''

POSITIVE_W = '''pub struct W<'a> {
    pub r: &'a mut u32,
}
impl<'a> W<'a> {
    pub fn add(self, n: u32) {
        *self.r = self.r.wrapping_add(n);
    }
    pub fn bump(&mut self) {
        *self.r = self.r.wrapping_add(1);
    }
}

pub fn case_direct(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    w.add(seed % 5);
    a
}

pub fn case_write_through(seed: u32) -> u32 {
    let mut a = seed % 11;
    let mut w = W { r: &mut a };
    w.bump();
    *w.r = w.r.wrapping_add(2);
    a
}

pub fn case_realias(seed: u32) -> u32 {
    let mut a = seed % 11;
    let w = W { r: &mut a };
    let w2 = w;
    w2.add(4);
    a
}
'''

class HostileWrapperTest(unittest.TestCase):
    def translate(self, text, verify):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        src = Path(tmp.name) / "input.rs"
        out = Path(tmp.name) / "out"
        src.write_text(text)
        extra = ["--verify", "--edges", "--count", "40"] if verify else []
        result = subprocess.run([*CLI, str(src), str(out), *extra], capture_output=True, text=True)
        return result, out

    def test_escape_shapes_stay_todo(self):
        result, out = self.translate(HOSTILE_W, False)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((out / "translation.json").read_text())
        fs = report["functions"] if isinstance(report, dict) else report
        items = {f["name"]: f for f in fs}
        for name in ["case_reassign", "case_option", "case_tuple", "case_vec", "idw", "case_identity"]:
            self.assertIsNotNone(items[name].get("todo"), f"{name} must stay todo")

    def test_exact_positions_verify_against_rust(self):
        result, out = self.translate(POSITIVE_W, True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((out / "translation.json").read_text())
        verified = set(report.get("verified_symbols", []))
        for name in ["case_direct", "case_write_through", "case_realias"]:
            self.assertIn(name, verified, f"{name} not verified against rust")
        self.assertGreaterEqual(report.get("verified_samples", 0), 120)


if __name__ == "__main__":
    unittest.main()
