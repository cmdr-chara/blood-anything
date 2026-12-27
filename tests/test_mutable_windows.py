import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Element places reached through a chunk or a ranged alias must stay places:
# `bump` changes its argument and then fails, so a copy would lose the write.
WINDOWS = r'''fn sum(v: &[u8]) -> u64 { let mut h = 7u64; for x in v { h = h.wrapping_mul(31).wrapping_add(*x as u64); } h }
fn bump(x: &mut u8, s: u8) -> Result<u8, u8> { *x = x.wrapping_add(50); if s % 2 == 0 { return Err(s); } Ok(*x) }
fn rng(v: &mut [u8], s: usize) { let w = &mut v[s % 3..]; w[0] = 11; w[1] = w[0] + 1; }
fn rngb(v: &mut [u8], s: usize) -> Result<u8, u8> { let w = &mut v[s % 3..]; bump(&mut w[1], s as u8) }
fn ce(v: &mut [u8], s: u8) -> Result<u8, u8> { for c in v.chunks_exact_mut(2) { c[0] = 5; bump(&mut c[1], s)?; c[1] = 6; } Ok(1) }
fn at(v: &mut [u8], s: u8) -> Result<u8, u8> { let (c, t) = v.as_chunks_mut::<2>(); for q in c.iter_mut() { bump(&mut q[1], s)?; } for x in t.iter_mut() { bump(x, s)?; } Ok(3) }
fn res(r: Result<u8, u8>) -> u64 { match r { Ok(x) => x as u64, Err(e) => 500 + e as u64 } }
fn app(mut f: impl FnMut(u8) -> bool, s: u8) -> u8 { let mut k = 0; for i in 0..5u8 { if f(i + s % 3) { k += 1; } } k }
pub fn p_rng(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; rng(&mut v, s as usize); sum(&v) }
pub fn p_rngb(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = rngb(&mut v, s as usize); sum(&v) + res(r) }
pub fn p_ce(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = ce(&mut v, s); sum(&v) + res(r) }
pub fn p_at(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = at(&mut v, s); sum(&v) + res(r) }
pub fn p_app(s: u8) -> u64 { let mut t = 0u8; let k = app(|x: u8| { t = t.wrapping_add(x); x % 2 == 0 }, s); k as u64 * 1000 + t as u64 }
fn rl(v: &mut [u8], s: usize) -> u64 { let w = &mut v[1..s % 4 + 1]; let mut t = 0; for i in 0..w.len() { w[i] = w[i].wrapping_mul(3); t += w[i] as u64; } for x in w.iter_mut() { *x += 1; } t }
pub fn p_rl(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; let r = rl(&mut v, s as usize); sum(&v) + r }
fn rp(v: &mut [u8], s: usize) { let w = &mut v[1..3]; w[s % 3] = 8; }
pub fn p_rp(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4, 5]; rp(&mut v, (s % 2) as usize); sum(&v) }
'''

# Fields, checked elements, closures and constants read or written through the
# original owner, also after the index variable has moved on.
OWNERS = r'''#[derive(Clone, Copy, PartialEq)]
pub enum K { A = 3, B = 9, C = 200 }
#[derive(Clone, Copy)]
pub struct In { k: K, n: i16 }
#[derive(Clone, Copy)]
pub struct Cfg { x: u8, i: In, f: f32, c: char, w: u128, k: K }
const CFG: Cfg = Cfg { x: 7, i: In { k: K::C, n: -5 }, f: -1.5, c: 'é', w: 1 << 90, k: K::B };
const NEG: In = In { k: K::A, n: i16::MIN };
pub struct Q { a: u8, b: Vec<u8>, c: [u8; 2] }
fn sum(v: &[u8]) -> u64 { let mut h = 7u64; for x in v { h = h.wrapping_mul(31).wrapping_add(*x as u64); } h }
fn bump(x: &mut u8, s: u8) -> Result<u8, u8> { *x = x.wrapping_add(50); if s % 2 == 0 { return Err(s); } Ok(*x) }
fn res(r: Result<u8, u8>) -> u64 { match r { Ok(x) => x as u64, Err(e) => 500 + e as u64 } }
fn held(v: &mut [u8], mut i: usize) -> usize { let x = v.get_mut(i).unwrap(); i += 1; *x = i as u8 + 20; *x += 1; i }
fn once(v: &mut [u8], mut i: usize) -> usize { *v.get_mut({ i += 1; i - 1 }).unwrap() += 5; i }
fn gexp(v: &mut Vec<u8>, i: usize, s: u8) -> Result<u8, u8> { bump(v.get_mut(i).expect("in range"), s)?; v.push(1); Ok(2) }
fn des(q: &mut Q, s: u8) -> Result<u8, u8> { let Q { a, b, c } = q; *a = a.wrapping_add(b[0]); b.push(*a); bump(&mut c[1], s)?; bump(a, s)?; c[0] = *a; Ok(*a) }
fn desi(v: &mut Vec<(u8, u8)>, mut i: usize) -> usize { let (a, b) = &mut v[i]; i = 0; *a = 9; std::mem::swap(a, b); i }
fn desq(v: &mut Vec<Q>, mut i: usize) -> usize { let Q { a, b, .. } = &mut v[i]; i = 0; *a = 9; b.push(4); i }
fn each(v: &[u8], mut f: impl FnMut(u8)) { for x in v { f(*x); } }
fn twice(mut f: impl FnMut(u8) -> u8, s: u8) -> u8 { let a = f(s); let b = f(a); a.wrapping_mul(3).wrapping_add(b) }
pub fn p_held(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4]; let i = held(&mut v, (s % 3) as usize); sum(&v) + i as u64 }
pub fn p_once(s: u8) -> u64 { let mut v = [1u8, 2, 3, 4]; let i = once(&mut v, (s % 3) as usize); sum(&v) + i as u64 }
pub fn p_gexp(s: u8) -> u64 { let mut v = vec![1u8, 2, 3, 4]; let r = gexp(&mut v, (s % 3) as usize, s); sum(&v) + res(r) }
pub fn p_des(s: u8) -> u64 { let mut q = Q { a: s, b: vec![3], c: [1, 2] }; let r = des(&mut q, s); sum(&q.b) + sum(&q.c) + q.a as u64 + res(r) }
pub fn p_desi(s: u8) -> u64 { let mut v = vec![(1u8, 2u8), (3, 4), (5, 6)]; let i = desi(&mut v, (s % 3) as usize); let mut h = i as u64; for x in &v { h = h * 31 + x.0 as u64 * 7 + x.1 as u64; } h }
pub fn p_desq(s: u8) -> u64 { let mut v = vec![Q { a: 1, b: vec![1], c: [0, 0] }, Q { a: 2, b: vec![2], c: [0, 0] }]; let i = desq(&mut v, (s % 2) as usize); i as u64 + sum(&v[0].b) * 3 + sum(&v[1].b) + v[0].a as u64 * 50 + v[1].a as u64 }
pub fn p_each(s: u8) -> u64 { let v = [s, 2, 3]; let mut t = 0u64; let mut m = 0u8; each(&v, |x| { t += x as u64; if x > m { m = x; } }); t * 300 + m as u64 }
pub fn p_twice(s: u8) -> u64 { let mut n = 1u8; let r = twice(|x| { n = n.wrapping_mul(3); x.wrapping_add(n) }, s); r as u64 * 1000 + n as u64 }
pub fn p_cfg(s: u8) -> u64 { let c = CFG; let n = NEG; (if s % 2 == 0 { c.x as u64 } else { c.i.n as i64 as u64 }).wrapping_add(c.f.to_bits() as u64).wrapping_add(c.c as u64).wrapping_add((c.w >> 80) as u64).wrapping_add(c.i.k as u64 * 3).wrapping_add(c.k as u64).wrapping_add(n.n as i64 as u64).wrapping_add(n.k as u64) }
'''

# One-element tuples, `Option` combinators over payloads that cannot be copied
# and `move` captures.
OWNED = r'''#[derive(Debug, PartialEq)]
pub struct N { v: Vec<u8>, t: u8 }
pub struct W<T>(T);
fn sum(v: &[u8]) -> u64 { let mut h = 7u64; for x in v { h = h.wrapping_mul(31).wrapping_add(*x as u64); } h }
fn on(s: u8) -> Option<N> { if s % 3 == 0 { None } else { Some(N { v: vec![s, 1], t: s }) } }
fn hn(o: &Option<N>) -> u64 { match o { Some(n) => sum(&n.v) + n.t as u64, None => 3 } }
fn side(c: &mut u8, s: u8) -> Option<N> { *c += 1; on(s) }
pub fn t1v(s: u8) -> u64 { let a = (vec![s, 2],); let b = a.clone(); let (mut x,) = a; x.push(4); sum(&x) + sum(&b.0) }
pub fn t1n(s: u8) -> u64 { let a = ((s, 2u8),); let ((p, q),) = a; let w = W((s,)); p as u64 * 9 + q as u64 + w.0.0 as u64 }
pub fn t1m(s: u8) -> u64 { let mut v = vec![(s,), (3,)]; for (x,) in v.iter_mut() { *x = x.wrapping_add(5); } v.iter().map(|(x,)| *x as u64).sum() }
pub fn o_or(s: u8) -> u64 { let mut c = 0; let r = on(s).or(side(&mut c, s / 2)); hn(&r) * 10 + c as u64 }
pub fn o_ore(s: u8) -> u64 { let mut c = 0; let r = on(s).or_else(|| { c += 1; on(s.wrapping_add(1)) }); hn(&r) * 10 + c as u64 }
pub fn o_fil(s: u8) -> u64 { let r = on(s).filter(|n| n.t % 2 == 0); hn(&r) }
pub fn o_and(s: u8) -> u64 { let r = on(s).and_then(|mut n| { n.v.push(9); if n.t > 100 { None } else { Some(n) } }); hn(&r) }
pub fn o_uoe(s: u8) -> u64 { let r = on(s).unwrap_or_else(|| N { v: vec![], t: 1 }); sum(&r.v) + r.t as u64 }
pub fn o_map(s: u8) -> u64 { let k = on(s).map(|n| n.v); match k { Some(v) => sum(&v), None => 0 } }
pub fn cap2(s: u8) -> u64 { let t = vec![s, 1]; (0..3u64).map(move |i| i + t.len() as u64 + t[0] as u64).sum() }
pub fn cap4(s: u8) -> u64 { let mut t = [s, 1u8]; let r: u64 = (0..3u64).map(move |i| { t[0] = t[0].wrapping_add(1); i + t[0] as u64 }).sum(); r * 1000 + t[0] as u64 }
pub fn cap5(s: u8) -> u64 { let mut t = vec![s]; let r: u64 = (0..3u64).map(move |i| { t.push(1); i + t.len() as u64 }).sum(); t = vec![2]; r * 10 + t.len() as u64 }
'''


class MutableWindowsTest(unittest.TestCase):
    def test_zipped_and_bounded_chunks(self):
        self.verify(r"""
pub fn update(seed: u8) -> u64 {
    let mut bytes = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    let input = [seed, 21u8, 22, 23, 24, 25, 26];
    let mut order = 0u64;
    let start = (seed % 4) as usize;
    let stop = 11 - (seed % 3) as usize;
    let length = (seed % 8) as usize;
    for (target, source) in bytes[{ order += 1; start }..stop]
        .chunks_exact_mut({ order = order * 10 + 2; 3 })
        .zip(input[..length].chunks_exact({ order = order * 10 + 3; 2 }))
    {
        if source[0] == 1 { continue; }
        target[..2].copy_from_slice(source);
    }
    for row in bytes[start..].chunks_exact_mut(3).take((seed % 3) as usize) {
        row[1..][..1].fill(seed);
    }
    for byte in &bytes {
        order = order.wrapping_mul(31).wrapping_add(*byte as u64);
    }
    order
}
""")

    def verify(self, source):
        with tempfile.TemporaryDirectory() as root:
            path, out = Path(root, "probe.rs"), Path(root, "out")
            path.write_text(source)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(path), str(out), "--verify", "--edges", "--count", "40"],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), source.count("pub fn "))

    def test_windows_write_through(self):
        self.verify(WINDOWS)

    def test_owner_places_write_through(self):
        self.verify(OWNERS)

    def test_owned_values_move_like_rust(self):
        self.verify(OWNED)


if __name__ == "__main__":
    unittest.main()
