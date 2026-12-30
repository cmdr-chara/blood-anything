import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SOURCE = r'''
pub trait Fl: Copy + Clone { fn two(self) -> Self; }
impl Fl for f64 { fn two(self) -> f64 { self * 2.0 } }
fn inner<F: Fl>(x: F) -> F { x.two() }
pub fn outer<F: Fl>(x: F) -> F { inner(x) }
fn dup<T: Clone>(x: &T) -> (T, T) { (x.clone(), x.clone()) }
pub fn dup2<T: Clone>(x: &T) -> (T, T) { dup(x) }
fn cyc<I: Iterator<Item = u32> + Clone>(i: I) -> u32 { i.cycle().take(5).sum() }
pub fn cyc2<I: Iterator<Item = u32> + Clone>(i: I) -> u32 { cyc(i) }
pub fn use_all() -> f64 { outer(1.5f64) + dup2(&2.0f64).0 }
pub fn qual<F: Fl>(x: F) -> F { F::two(x) }
pub trait Q: Clone { fn q(&self) -> i32; }
impl Q for i32 { fn q(&self) -> i32 { *self + 1 } }
#[derive(Clone)] pub struct S { pub v: Vec<i32> }
impl Q for S { fn q(&self) -> i32 { self.v.len() as i32 } }
pub fn qq<T: Q>(x: &T) -> i32 { T::q(x) }
pub fn both(s: &S) -> i32 { qq(&3i32) + qq(s) }
pub fn dv(v: &Vec<i32>, o: &Option<i32>, s: &String, w: &S, c: char, b: bool) -> usize {
    dup2(v).0.len() + dup2(o).1.unwrap() as usize + dup2(s).0.len() + dup2(w).1.v.len() + dup2(&c).0 as usize + dup2(&b).0 as usize
}
pub struct H { pub n: i32 }
impl Clone for H { fn clone(&self) -> H { H { n: self.n + 10 } } }
pub fn dh(h: &H) -> i32 { let (a, b) = dup2(h); a.n + b.n }
#[derive(Clone)] pub struct HH { pub h: H }
pub fn dhh(h: &HH) -> i32 { let (a, b) = dup2(h); a.h.n + b.h.n }
pub enum En2 { A(i32), B }
impl Clone for En2 { fn clone(&self) -> Self { match self { En2::A(x) => En2::A(*x), En2::B => En2::B } } }
pub fn den(e: &En2) -> i32 { match dup2(e).0 { En2::A(x) => x, En2::B => 0 } }
'''

BLOOD = r'''namespace baport
test "clone contracts" {
    assert use_all() == 5.0
    assert qual<f64>(1.5) == 3.0
    assert qq<i32>(3i32) == 4i32
    let s = S { v: [1i32, 2i32] }
    assert qq<S>(s) == 2i32
    assert both(s) == 6i32
    assert dh(H { n: 2i32 }) == 24i32
    assert den(En2.A { field0: 7i32 }) == 7i32
    assert den(En2.B) == 0i32
    assert dup2<i32>(7i32) == (7i32, 7i32)
    assert dup<f32>(1.5) == (1.5, 1.5)
}
'''

# Derived HH cannot yet destructure the handwritten leaf clone, and the
# heterogeneous standard containers in dv remain unsupported.
TODOS = ['dv', 'dhh']


class CloneContracts(unittest.TestCase):
    def test_clone_contracts(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "input.rs").write_text(SOURCE)
            port = root / "port"
            subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(root / "input.rs"), str(port)],
                cwd=ROOT, check=True, capture_output=True, timeout=600,
            )
            blood = (port / "port.blood").read_text()
            todos = {line.split()[2] for line in blood.splitlines() if line.startswith("// TODO")}
            self.assertEqual(set(TODOS) - todos, set())
            (port / "generic_test.blood").write_text(BLOOD)
            result = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "generic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            output = result.stdout + result.stderr
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", output, output[-2000:])

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    println!("{}:{}:{}", dh(&H { n: 2 }), den(&En2::A(7)), den(&En2::B));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "24:7:0\n")


if __name__ == "__main__":
    unittest.main()
