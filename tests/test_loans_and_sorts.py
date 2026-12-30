import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SOURCE = r'''
use std::collections::{VecDeque, LinkedList}; use std::cell::Cell; use std::cmp::Ordering;
#[derive(Clone, Debug, PartialEq)] pub struct O { pub v: Vec<i32>, pub n: i32, pub e: En }
#[derive(Clone, Debug, PartialEq)] pub enum En { A(Vec<i32>), B(Vec<i32>), C }
impl O { pub fn vm(&mut self) -> &mut Vec<i32> { &mut self.v } pub fn nm(&mut self) -> &mut i32 { &mut self.n } pub fn em(&mut self) -> &mut En { &mut self.e } pub fn me(&mut self) -> &mut Self { self.n += 1; self } }
impl En { pub fn am(&mut self) -> Option<&mut Vec<i32>> { match self { En::A(x) => Some(x), _ => None } } pub fn wrong(&mut self) -> Option<&mut Vec<i32>> { match *self { En::B(ref mut x) => Some(x), _ => None } } }
pub fn a1(o: &mut O) { *o.nm() = 5; }
pub fn a2(o: &mut O) { let r = o.nm(); *r += 5; }
pub fn a3(o: &mut O) { let r = o.vm(); r.push(1); r.push(2); }
pub fn a4(o: &mut O) { o.em().am().unwrap().push(3); }
pub fn a5(o: &mut O) { if let Some(x) = o.e.am() { x.push(4); } }
pub fn a6(o: &mut O) { while let Some(x) = o.e.am() { x.push(4); if x.len() > 5 { break; } } }
pub fn ps(v: &mut Vec<i32>) { v.push(8) }
pub fn a7(o: &mut O) { ps(o.vm()); }
pub fn a8(o: &mut O, p: &mut O) { std::mem::swap(o.vm(), p.vm()); }
pub fn a9(o: &mut O) { o.vm()[0] = 9; }
pub fn b1(o: &mut O) { o.me().vm().push(3); }
pub fn b2(o: &mut O) { *o.me().nm() += 10; }
pub fn b3(o: &mut O) { for x in o.vm().iter_mut() { *x += 1; } }
pub fn b4(o: &mut O) { for x in o.vm() { *x += 1; } }
pub fn b5(o: &mut O) { o.e.am().map(|x| x.push(7)); }
pub fn b6(o: &mut O) -> Option<i32> { let x = o.e.am()?; x.push(6); x.last().copied() }
pub fn b7(o: &mut O) { let O { v, .. } = o.me(); v.push(1); }
pub fn b8(o: &mut O) { match o.e.am() { Some(x) => { let y = x; y.push(1); } None => {} } }
pub fn b9(o: &mut O) -> i32 { o.vm().push(1); o.vm().len() as i32 + o.n }
pub fn c1(v: &mut Vec<O>, i: &mut usize) { *i += 1; v[*i - 1].vm().push(1); }
pub fn c2(o: &mut O) -> usize { o.vm().push({ 4 }); o.vm().len() }
pub fn c3(o: &mut O) { let x = o.e.wrong(); if let Some(z) = x { z.push(1); } }
pub fn c4(o: &mut O) { if let Some(x) = &mut o.e.am() { x.push(4); } }
pub fn c5(o: &mut O) { let Some(x) = o.e.am() else { return }; x.push(4); }
pub fn midpoint(a: f64, b: f64) -> f64 { a - b }
pub fn d1(a: f64, b: f64) -> f64 { midpoint(a, b) }
pub fn d2(a: f32, b: f32) -> f32 { a.midpoint(b) }
pub fn d3(a: f64, b: f64) -> f64 { f64::midpoint(a, b) }
pub fn e1(v: &mut Vec<i32>, c: &Cell<u32>) { v.sort_by(|a, b| { c.set(c.get() + 1); a.cmp(b) }); }
pub fn e2(v: &mut Vec<(i32, i32)>) { v.sort_by(|a, b| b.0.cmp(&a.0)); }
pub fn e3(v: &mut [i32]) { v[1..].sort_by(|a, b| b.cmp(a)); }
pub fn cm(a: &i32, b: &i32) -> Ordering { b.cmp(a) }
pub fn e4(v: &mut Vec<i32>) { v.sort_by(cm); }
pub fn e5(v: &mut Vec<f64>) { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); }
pub fn e6(v: &mut Vec<Vec<i32>>) { v.sort_by(|a, b| { if a.len() == b.len() { return Ordering::Equal; } a.len().cmp(&b.len()) }); }
pub fn f1(d: &mut VecDeque<i32>, i: usize) -> Option<i32> { d.remove(i) }
pub fn f2(d: &mut VecDeque<i32>, i: usize) { d.insert(i, 7); }
pub fn f3(d: &mut VecDeque<i32>) -> Option<i32> { d.push_front(3); d.push_back(4); d.pop_front(); d.pop_back(); d.back().copied() }
pub fn f4(d: &VecDeque<i32>) -> i32 { let mut s = 0; for x in d { s = s * 10 + x; } for x in d.iter().rev() { s = s * 10 + x; } s }
pub fn f5(d: &mut VecDeque<i32>) { if let Some(x) = d.front_mut() { *x = 5; } }
pub fn f6(d: &VecDeque<i32>, i: usize) -> i32 { d[i] }
pub fn f7(d: &VecDeque<i32>) -> bool { d.contains(&3) && !d.is_empty() && d.len() == 3 }
pub fn f8(d: VecDeque<i32>) -> Vec<i32> { d.into_iter().collect() }
pub fn f9(l: &mut LinkedList<i32>) -> usize { l.push_front(1); l.push_back(2); l.len() }
pub fn g1(d: &mut VecDeque<i32>) { d.truncate(2); d.rotate_left(1); d.swap(0, 1); }
pub fn g2(d: &mut VecDeque<Vec<i32>>) { d.push_back(vec![1]); d.push_front(vec![2]); }
pub fn g3(d: &VecDeque<i32>) -> String { format!("{:?}", d) }
pub fn g4(v: Vec<i32>) -> VecDeque<i32> { let mut d: VecDeque<i32> = v.into(); d.push_back(1); d }
pub fn g5(n: usize) -> VecDeque<i32> { let mut d = VecDeque::with_capacity(n); d.push_back(1); d.extend([1, 2]); d }
pub fn g6(d: &mut VecDeque<i32>) -> Option<i32> { d.pop_front().or_else(|| d.pop_back()) }
pub fn h1(a: f32, b: f32) -> Option<Ordering> { a.partial_cmp(&b) }
pub fn h2(a: &str, b: &str) -> Option<Ordering> { a.partial_cmp(b) }
pub fn h3(a: Option<i32>, b: Option<i32>) -> Option<Ordering> { a.partial_cmp(&b) }
pub fn h4(a: bool, b: bool) -> Option<Ordering> { a.partial_cmp(&b) }
pub fn k1(o: &mut O) -> i32 { match o.e.am() { Some(x) => { x.push(4); x.len() as i32 } None => -1 } }
pub fn k2(o: &mut O) -> i32 { o.e.am().unwrap().push(4); 1 }
pub fn touch(v: &mut Vec<i32>) -> &mut Vec<i32> { v.push(6); v }
pub fn m1(o: &mut O) -> i32 { touch(&mut o.v); touch(&mut o.v); o.v.len() as i32 + o.n }
'''

BLOOD = r'''namespace baport
test "loans and sorts" {
    assert match h2("a", "a\u{0}") { .Some(.Less) => true, _ => false }
    assert match h2("é", "é") { .Some(.Equal) => true, _ => false }
    assert match h2("水", "é") { .Some(.Greater) => true, _ => false }
    let o = O { v: [1i32], n: 3, e: En.A { field0: [2i32] } }
    assert b9(mut o) == 5
    assert c2(mut o) == 3
    assert o.v == [1i32, 1i32, 4i32]
    assert k1(mut o) == 2
    assert k2(mut o) == 1
    assert k1(mut o) == 4
    let z = O { v: [], n: 0, e: En.C }
    assert k1(mut z) == -1
    let p: Vec<(i32, i32)> = [(1, 1), (2, 2), (1, 3), (2, 4), (0, 5)]
    e2(mut p)
    assert p == [(2, 2), (2, 4), (1, 1), (1, 3), (0, 5)]
    let d: Vec<i32> = [9i32]
    assert f3(mut d) == Option<i32>.Some(9)
    assert g6(mut d) == Option<i32>.Some(9)
    assert g6(mut d) == Option<i32>.None
    assert d1(1.0, 3.0) == -2.0
    assert d2(f32.from_bits(1), f32.from_bits(2)).to_bits() == 2
    assert d2(f32.from_bits(2139095039), f32.from_bits(2139095039)).to_bits() == 2139095039
    assert d2(f32.from_bits(3), f32.from_bits(0)).to_bits() == 2
    assert d3(1.0, 4.0) == 2.5
    let m = O { v: [], n: 3, e: En.C }
    assert m1(mut m) == 5
    assert m.v == [6i32, 6i32]
}
'''

# Each writes through a returned `&mut`, observes comparator effects or calls a
# method whose Vec namesake behaves differently.
TODOS = ['a1', 'a2', 'a3', 'a4', 'a5', 'a6', 'a7', 'a8', 'a9', 'b1', 'b2', 'b3', 'b4', 'b5', 'b6', 'b7', 'b8', 'c1', 'c3', 'c4', 'c5', 'e1', 'f1']


class LoansAndSorts(unittest.TestCase):
    def test_loans_and_sorts(self):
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
            result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
            output = result.stdout + result.stderr
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", output, output[-2000:])


if __name__ == "__main__":
    unittest.main()
