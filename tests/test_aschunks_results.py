import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = '''pub fn swizzle(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
}
pub fn iter_mut_swap(buf: &mut [u8]) {
    for chunk in buf.as_chunks_mut::<2>().0.iter_mut() {
        chunk.swap(0, 1);
    }
}
pub fn full_assign(buf: &mut [u8]) {
    for pix in buf.as_chunks_mut::<4>().0 {
        let copy = *pix;
        *pix = [copy[2], copy[1], copy[0], copy[3]];
    }
}
pub fn scale_body(buf: &mut [u8]) {
    for chunk in buf.as_chunks_mut::<2>().0.iter_mut() {
        let v = chunk[0].wrapping_add(chunk[1]);
        chunk[0] = v.wrapping_mul(2);
        chunk[1] = v.wrapping_add(1);
    }
}
pub fn nested_break(buf: &mut [u8]) {
    for chunk in buf.as_chunks_mut::<2>().0.iter_mut() {
        for i in 0..2usize {
            if chunk[i] == 0 { break; }
            chunk[0] = 9;
        }
    }
}
pub fn with_break(pixels: &mut [u8], stop: u8) {
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
        if pixel[0] == stop { break; }
    }
}
pub fn with_continue(pixels: &mut [u8], skip: u8) {
    for pixel in pixels.as_chunks_mut::<3>().0 {
        if pixel[0] == skip { pixel[1] = 99; continue; }
        pixel.swap(0, 2);
    }
}
pub fn early_return(pixels: &mut [u8], stop: u8) {
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
        if pixel[0] == stop { return; }
    }
}
fn fail_after(x: u8) -> Result<u8, &'static str> {
    if x == 0 { return Err("zero") }
    Ok(x)
}
pub fn try_propagate(pixels: &mut [u8]) -> Result<u8, &'static str> {
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
        fail_after(pixel[1])?;
    }
    Ok(1)
}
fn safe_mul(a: usize, b: usize) -> Result<usize, &'static str> {
    a.checked_mul(b).ok_or("overflow")
}
pub fn conv_ok_or(x: Option<u64>) -> Result<u64, &'static str> {
    x.ok_or("missing")
}
pub fn conv_ok_or_else(x: Option<u64>) -> Result<u64, &'static str> {
    x.ok_or_else(|| "lazy")
}
pub fn comb_unwrap_or(w: usize, h: usize) -> usize {
    safe_mul(w, h).unwrap_or(7)
}
pub fn comb_unwrap_or_else(w: usize, h: usize) -> usize {
    safe_mul(w, h).unwrap_or_else(|_e| 9)
}
pub fn comb_map(w: usize, h: usize) -> Result<usize, &'static str> {
    safe_mul(w, h).map(|x| x + 1)
}
'''

EXITS = r'''fn sum(v: &[u8]) -> u64 { let mut h = 7u64; for x in v { h = h.wrapping_mul(31).wrapping_add(*x as u64); } h }
fn touch(c: &mut [u8; 2], s: u8) -> Result<u8, u8> { c[0] = c[0].wrapping_add(50); if c[1] == s { return Err(s); } Ok(1) }
fn bump(c: &mut [u8; 2]) -> u8 { c[1] = 77; c[0] }
fn a_try(v: &mut [u8], s: u8) -> Result<u8, u8> { for c in v.as_chunks_mut::<2>().0 { touch(c, s)?; } Ok(0) }
fn a_ret(v: &mut [u8], s: u8) -> u8 { for c in v.as_chunks_mut::<2>().0 { if c[0] == s { return bump(c); } } 0 }
fn a_ret2(v: &mut [u8], s: u8) -> u8 { for c in v.as_chunks_mut::<2>().0 { if c[0] == s { return { c[1] = 9; 3 }; } } 0 }
fn a_rettry(v: &mut [u8], s: u8) -> Result<u8, u8> { for c in v.as_chunks_mut::<2>().0 { if c[0] == 3 { return touch(c, s); } } Ok(0) }
fn a_alias(v: &mut [u8]) { for c in v.as_chunks_mut::<2>().0 { let d = c; d[0] = 5; } }
fn a_elem(v: &mut [u8]) { for c in v.as_chunks_mut::<2>().0 { let d = &mut c[1]; *d = 5; } }
fn a_inner(v: &mut [u8], s: u8) { for c in v.as_chunks_mut::<2>().0 { for i in 0..2usize { if c[i] == s { continue; } c[i] = c[i].wrapping_add(1); } } }
fn a_inner2(v: &mut [u8], w: &[u8], s: u8) { for c in v.as_chunks_mut::<2>().0 { for x in w { if *x == s { continue; } c[0] = c[0].wrapping_add(*x); } if c[1] == s { continue; } c[1] = 1; } }
fn a_nest(v: &mut [u8], w: &mut [u8], s: u8) { for c in v.as_chunks_mut::<2>().0 { for d in w.as_chunks_mut::<2>().0 { if d[0] == s { d[1] = 8; continue; } d[0] = d[0].wrapping_add(c[0]); if d[1] == 3 { break; } } c[1] = 4; } }
struct H { b: Vec<u8>, n: u8 }
impl H { fn go(&mut self) { for c in self.b.as_chunks_mut::<2>().0 { c.swap(0, 1); } self.n += 1; } }
pub fn p_try(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = match a_try(&mut v, s % 5) { Ok(x) => x, Err(e) => e + 100 }; sum(&v) + r as u64 }
pub fn p_ret(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = a_ret(&mut v, s % 5); sum(&v) + r as u64 }
pub fn p_ret2(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = a_ret2(&mut v, s % 5); sum(&v) + r as u64 }
pub fn p_rettry(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = match a_rettry(&mut v, s % 5) { Ok(x) => x, Err(e) => e + 100 }; sum(&v) + r as u64 }
pub fn p_alias(s: u8) -> u64 { let mut v = [s, 2, 3, 4, 5]; a_alias(&mut v); sum(&v) }
pub fn p_elem(s: u8) -> u64 { let mut v = [s, 2, 3, 4, 5]; a_elem(&mut v); sum(&v) }
pub fn p_inner(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; a_inner(&mut v, s % 5); sum(&v) }
pub fn p_inner2(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; a_inner2(&mut v, &[1, 2, 3, 4], s % 5); sum(&v) }
pub fn p_nest(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let mut w = [1u8, 2, 2, 3, 4, 0]; a_nest(&mut v, &mut w, s % 5); sum(&v) ^ sum(&w) }
pub fn p_vec(s: u8) -> u64 { let mut h = H { b: vec![s, 2, 3, 4, 5], n: 1 }; h.go(); sum(&h.b) + h.n as u64 }
pub fn p_local(s: u8) -> u64 { let mut v = vec![s, 2, 3, 4, 5]; for c in v.as_chunks_mut::<2>().0 { c[0] = 9; } sum(&v) }
fn half(x: u8) -> Result<u8, u8> { if x % 2 == 0 { Ok(x / 2) } else { Err(x) } }
pub fn r_nested(s: u8) -> u64 { let r = half(s).map(|x| half(x)); match r { Ok(Ok(a)) => a as u64, Ok(Err(b)) => 1000 + b as u64, Err(c) => 2000 + c as u64 } }
pub fn r_mut(s: u8) -> u64 { let mut n = 0u64; let r = half(s).and_then(|x| { n += 1; if x > 9 { Err(x) } else { Ok(x + 1) } }); match r { Ok(a) => n * 1000 + a as u64, Err(b) => n * 1000 + 500 + b as u64 } }
pub fn r_or(s: u8) -> u64 { match half(s).or_else(|e| half(e - 1)) { Ok(a) => a as u64, Err(b) => 500 + b as u64 } }
pub fn r_order(s: u8) -> u64 { let mut v = vec![1u8]; let r = half({ v.push(3); s }).unwrap_or({ v.push(4); v[v.len() - 1] }); r as u64 + sum(&v) }
pub fn r_iter(s: u8) -> u64 { let w = [1u8, 2, 3]; let r = half(s).and_then(|x| { let k = w.iter().map(|y| half(*y)).count(); if k as u8 > x { Err(k as u8) } else { Ok(x) } }); match r { Ok(a) => a as u64, Err(b) => 500 + b as u64 } }
fn q(s: u8) -> Result<u64, u8> { let z = half(s).map(|x| x as u64 + 1)?; Ok(z * 2) }
fn q2(s: u8) -> Result<u64, u8> { let o = if s > 100 { None } else { Some(s) }; let z = o.ok_or(half(s)?)?; Ok(z as u64) }
pub fn r_q(s: u8) -> u64 { match q(s) { Ok(a) => a, Err(b) => 500 + b as u64 } }
pub fn r_q2(s: u8) -> u64 { match q2(s) { Ok(a) => a, Err(b) => 500 + b as u64 } }
'''


class AsChunksResultsTest(unittest.TestCase):
    def translate(self):
        root = tempfile.mkdtemp()
        src = os.path.join(root, "src")
        os.makedirs(src)
        open(os.path.join(root, "Cargo.toml"), "w").write(
            '[package]\nname="pp"\nversion="0.1.0"\nedition="2021"\n')
        open(os.path.join(src, "lib.rs"), "w").write(PROBE)
        out = os.path.join(root, "out")
        subprocess.run(
            [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
             os.path.join(root, "Cargo.toml"), out, "--rustc"],
            cwd=ROOT, capture_output=True)
        return out

    def test_every_exit_stores_the_chunk_like_rust(self):
        with tempfile.TemporaryDirectory() as root:
            source, out = Path(root, "exits.rs"), Path(root, "out")
            source.write_text(EXITS)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out), "--verify", "--edges", "--count", "40"],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), EXITS.count("pub fn "))

    def test_bodies(self):
        out = self.translate()
        data = json.load(open(os.path.join(out, "translation.json")))
        names = {f["name"] for f in data["functions"] if not f.get("todo")}
        for want in ("swizzle", "iter_mut_swap", "full_assign", "scale_body",
                     "nested_break", "conv_ok_or", "conv_ok_or_else",
                     "comb_unwrap_or", "comb_unwrap_or_else", "comb_map"):
            self.assertIn(want, names)
        for positive in ("with_break", "with_continue", "early_return", "try_propagate"):
            self.assertIn(positive, names)
        open(os.path.join(out, "port_test.blood"), "w").write('''namespace baport
test "as_chunks_mut emulation" {
    let d1 = [1u8, 2, 3, 4, 5, 6, 7]
    swizzle(mut d1)
    assert d1 == [3u8, 2, 1, 6, 5, 4, 7]
    let d2 = [1u8, 2, 3, 4, 5]
    iter_mut_swap(mut d2)
    assert d2 == [2u8, 1, 4, 3, 5]
    let d3 = [1u8, 2, 3, 4, 5, 6, 7, 8, 9]
    full_assign(mut d3)
    assert d3 == [3u8, 2, 1, 4, 7, 6, 5, 8, 9]
    let d4 = [1u8, 0, 2, 0, 9]
    scale_body(mut d4)
    assert d4 == [2u8, 2, 4u8, 3, 9]
    let d5 = [1u8, 2, 3, 4]
    nested_break(mut d5)
    assert d5 == [9u8, 2, 9, 4]
}
test "as_chunks_mut control flow writeback" {
    let b1 = [1u8, 2, 3, 4, 5, 6, 7]
    with_break(mut b1, 6)
    assert b1 == [3u8, 2, 1, 6, 5, 4, 7]
    let c1 = [1u8, 2, 3, 4, 5, 6]
    with_continue(mut c1, 1)
    assert c1 == [1u8, 99, 3, 6, 5, 4]
    let r1 = [1u8, 2, 3, 4, 5, 6]
    early_return(mut r1, 6)
    assert r1 == [3u8, 2, 1, 6, 5, 4]
    let t1 = [1u8, 2, 3, 4, 0, 6]
    assert (try try_propagate(mut t1)).ok() == .None
    assert t1 == [3u8, 2, 1, 6, 0, 4]
    let t2 = [1u8, 2, 3]
    assert (try try_propagate(mut t2)).ok() != .None
    assert t2 == [3u8, 2, 1]
}
test "result combinators" {
    assert comb_unwrap_or(3, 4) == 12
    assert comb_unwrap_or(18446744073709551615, 2) == 7
    assert comb_unwrap_or_else(3, 4) == 12
    assert comb_unwrap_or_else(18446744073709551615, 2) == 9
    assert comb_map(3, 4)? == 13
    assert (try comb_map(18446744073709551615, 2)).ok() == .None
    assert conv_ok_or(.Some(5u64))? == 5
    assert (try conv_ok_or(.None)).ok() == .None
    assert (try conv_ok_or_else(.None)).ok() == .None
    assert conv_ok_or_else(.Some(7u64))? == 7
}
''')
        env = dict(os.environ)
        run = subprocess.run(
            ["blood", "test"],
            cwd=out, capture_output=True, text=True, env=env)
        output = run.stdout + run.stderr
        self.assertIn("failed=0", output)
        self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
