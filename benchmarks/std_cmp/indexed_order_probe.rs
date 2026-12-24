fn v(n: u8) -> Vec<u32> { let mut o = Vec::new(); let mut i = 0u32; while i < (n % 13) as u32 { o.push(i * 7 + n as u32); i += 1; } o }
pub fn a1(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().skip((k % 5) as usize).step_by((k % 3) as usize + 1) { h = h * 31 % 1000003 + *e as u64; } h }
pub fn a2(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().step_by((k % 3) as usize + 1).skip((k % 4) as usize) { h = h * 31 % 1000003 + *e as u64; } h }
pub fn a3(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().step_by((k % 3) as usize + 1).rev() { h = h * 31 % 1000003 + *e as u64; } h }
pub fn a4(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().rev().step_by((k % 3) as usize + 1).take((k % 6) as usize) { h = h * 31 % 1000003 + *e as u64; } h }
pub fn a6(n: u8) -> u64 { let x = v(n); let mut h = 1u64; for (i, e) in x.iter().rev().enumerate().skip(2) { h = h * 31 % 1000003 + *e as u64 * i as u64; } h }
pub fn a8(n: u8, k: u8) -> u64 { let x = v(n); let y = v(k); let mut h = 1u64; for (a, b) in x.iter().rev().zip(y.iter().skip(1)) { h = h * 31 % 1000003 + *a as u64 * *b as u64; } h }
pub fn b1(n: u8) -> u64 { let x = v(n); let mut c = 0u64; let s: u64 = x.iter().map(|e| { c = c * 3 + 1; *e as u64 }).skip(2).sum(); s * 1000 + c % 997 }
pub fn b2(n: u8) -> u64 { let x = v(n); let mut c = 0u64; let s: u64 = x.iter().map(|e| { c = c * 3 % 991 + *e as u64; *e as u64 }).step_by(2).sum(); s * 1000 + c % 997 }
pub fn b4(n: u8, k: u8) -> u64 { let x = v(n); let y = v(k); let mut c = 0u64; let mut s = 0u64; for (a, b) in x.iter().map(|e| { c = c * 3 % 991 + *e as u64; *e as u64 }).zip(y.iter()) { s += a * *b as u64; } s * 1000 + c % 997 }
pub fn b5(n: u8) -> u64 { let x = v(n); let mut c = 0u64; let s: u64 = x.iter().filter(|e| { c += 1; **e % 2 == 0 }).skip(1).step_by(2).map(|e| *e as u64).sum(); s * 1000 + c % 997 }
pub fn c1(n: u8, k: u8) -> u64 { let x = v(n); x.chunks_exact(3).step_by((k % 3) as usize + 1).map(|c| c[0] as u64 * 3 + c[2] as u64).sum() }
pub fn c2(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for c in x.chunks(4).skip((k % 3) as usize).rev() { h = h * 31 % 1000003 + c.len() as u64 + c[0] as u64; } h }
pub fn c3(n: u8, k: u8) -> u64 { let x = v(n); let mut h = 1u64; for (i, w) in x.windows(2).enumerate().step_by((k % 3) as usize + 1) { h = h * 31 % 1000003 + w[1] as u64 * i as u64; } h }
pub fn c4(n: u8) -> u64 { let x = v(n); let mut h = 1u64; for w in x.windows(3).rev().skip(1) { h = h * 31 % 1000003 + w[1] as u64; if h % 5 == 0 { continue; } if h % 11 == 0 { break; } h += 1; } h }
pub fn r1(n: u8, k: u8) -> u64 { let mut h = 1u64; for i in (n as usize..k as usize).step_by(3).rev() { h = h * 31 % 1000003 + i as u64; } h }
pub fn r2(n: u8, k: u8) -> u64 { let mut h = 1u64; for i in (n as usize..=k as usize).skip(2).step_by(5) { h = h * 31 % 1000003 + i as u64; } h }
pub fn r3(k: u8) -> u64 { let mut h = 1u64; for (i, c) in (0..(k as usize)).zip("héllo wörld".chars()) { h = h * 31 % 1000003 + i as u64 * c as u64; } h }
pub fn r4(k: u8) -> u64 { let mut h = 1u64; for i in ((usize::MAX - k as usize)..usize::MAX).step_by(7) { h = h * 31 % 1000003 + (i % 1000) as u64; } h }
#[derive(Clone)] struct P { v: Vec<u32>, n: u32 }
fn rd(p: &P) -> u32 { p.n + p.v.len() as u32 }
fn wr(mut p: P) -> u32 { p.v.push(1); p.n += 1; p.n + p.v.len() as u32 }
struct Q { p: P, t: (Vec<u32>, u32) }
fn rt(t: &(Vec<u32>, u32)) -> u32 { t.0.len() as u32 + t.1 }
pub fn d1(n: u8) -> u32 { let mut p = P { v: v(n), n: 3 }; let a = rd(&p); p.v.push(4); p.n += 1; let b = rd(&p); let c = wr(p.clone()); a + b * 3 + c * 7 + rd(&p) }
pub fn d2(n: u8) -> u32 { let mut q = Q { p: P { v: v(n), n: 3 }, t: (v(n), 2) }; let a = rd(&q.p) + rt(&q.t); q.p.n = 9; q.t.0.push(1); let b = rd(&q.p) + rt(&q.t); let p = q.p; a + b + rd(&p) + rt(&q.t) }
pub fn d3(n: u8) -> u32 { let p = P { v: v(n), n: 3 }; let mut s = 0; for _ in 0..3 { s += rd(&p); } let c = |k: u32| rd(&p) + k; s + c(1) + c(2) }
pub fn e1(n: u8) -> u32 { let ps = vec![P { v: v(n), n: 1 }, P { v: v(3), n: 2 }]; let mut qs: Vec<P> = ps.iter().map(|p| p.clone()).collect(); qs[0].v.push(5); qs[0].n = 8; rd(&ps[0]) + rd(&qs[0]) * 5 }
pub fn t1(n: u8) -> u32 { let mut s = String::from("ab"); if n > 5 { s.push('c'); } let mut t = s.to_string(); t.push('d'); let u = s.as_str().to_string() + &t; (s.len() + t.len() * 10 + u.len() * 100) as u32 }
pub fn rv1(n: u8) -> u64 { let x = v(n); let mut c = 0u64; let s: u64 = x.iter().map(|e| { c = c * 3 % 991 + *e as u64; *e as u64 }).rev().sum(); s * 1000 + c % 997 }
pub fn rv2(n: u8) -> u64 { let mut h = 1u64; for e in (0..n).map(|i| i as u64 * 300).filter(|e| e % 7 != 0).rev() { h = h * 31 % 1000003 + e; } h }
pub fn rv3(n: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().map(|e| (*e as u64, *e % 3 == 0)).rev().skip(1) { h = h * 31 % 1000003 + e.0 + e.1 as u64; } h }
pub fn rv4(n: u8) -> u64 { let mut h = n as u64; for e in "aé日b".chars().map(|c| c as u64).rev() { h = h * 31 % 1000003 + e; } h }
pub fn rv5(n: u8) -> u64 { let x = v(n); let mut h = 1u64; for e in x.iter().copied().rev().map(|e| e as u64).take(3) { h = h * 31 % 1000003 + e; } h }
