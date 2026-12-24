// Verbatim macro expansions of TupleCollect::left_shift_push for tuple widths 2..12,
// instantiated at u64 for numeric verification.
pub fn shift2(t: &mut (u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b,) = t;

    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift2_probe(x: u32) -> u64 {
    let mut t = (10, 20);
    shift2(&mut t, x as u64 % 17);
    t.1 * 10 + t.0 * 1
}

pub fn shift3(t: &mut (u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c,) = t;

    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift3_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30);
    shift3(&mut t, x as u64 % 17);
    t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift4(t: &mut (u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d,) = t;

    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift4_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40);
    shift4(&mut t, x as u64 % 17);
    t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift5(t: &mut (u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e,) = t;

    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift5_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50);
    shift5(&mut t, x as u64 % 17);
    t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift6(t: &mut (u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f,) = t;

    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift6_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60);
    shift6(&mut t, x as u64 % 17);
    t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift7(t: &mut (u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g,) = t;

    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift7_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70);
    shift7(&mut t, x as u64 % 17);
    t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift8(t: &mut (u64, u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g, ref mut h,) = t;

    item = replace(h, item);
    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift8_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70, 80);
    shift8(&mut t, x as u64 % 17);
    t.7 * 10000000 + t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift9(t: &mut (u64, u64, u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g, ref mut h, ref mut i,) = t;

    item = replace(i, item);
    item = replace(h, item);
    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift9_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70, 80, 90);
    shift9(&mut t, x as u64 % 17);
    t.8 * 100000000 + t.7 * 10000000 + t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift10(t: &mut (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g, ref mut h, ref mut i, ref mut j,) = t;

    item = replace(j, item);
    item = replace(i, item);
    item = replace(h, item);
    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift10_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70, 80, 90, 100);
    shift10(&mut t, x as u64 % 17);
    t.9 * 1000000000 + t.8 * 100000000 + t.7 * 10000000 + t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift11(t: &mut (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g, ref mut h, ref mut i, ref mut j, ref mut k,) = t;

    item = replace(k, item);
    item = replace(j, item);
    item = replace(i, item);
    item = replace(h, item);
    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift11_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110);
    shift11(&mut t, x as u64 % 17);
    t.10 * 10000000000 + t.9 * 1000000000 + t.8 * 100000000 + t.7 * 10000000 + t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub fn shift12(t: &mut (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64), mut item: u64) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b, ref mut c, ref mut d, ref mut e, ref mut f, ref mut g, ref mut h, ref mut i, ref mut j, ref mut k, ref mut l,) = t;

    item = replace(l, item);
    item = replace(k, item);
    item = replace(j, item);
    item = replace(i, item);
    item = replace(h, item);
    item = replace(g, item);
    item = replace(f, item);
    item = replace(e, item);
    item = replace(d, item);
    item = replace(c, item);
    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift12_probe(x: u32) -> u64 {
    let mut t = (10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120);
    shift12(&mut t, x as u64 % 17);
    t.11 * 100000000000 + t.10 * 10000000000 + t.9 * 1000000000 + t.8 * 100000000 + t.7 * 10000000 + t.6 * 1000000 + t.5 * 100000 + t.4 * 10000 + t.3 * 1000 + t.2 * 100 + t.1 * 10 + t.0 * 1
}

pub struct NonCopy(u64);

pub fn shift2_noncopy(t: &mut (NonCopy, NonCopy), mut item: NonCopy) {
    use std::mem::replace;
    let &mut (ref mut a, ref mut b,) = t;

    item = replace(b, item);
    item = replace(a, item);
    drop(item);
}

pub fn shift2_noncopy_probe(x: u32) -> u64 {
    let mut t = (NonCopy(10), NonCopy(20));
    shift2_noncopy(&mut t, NonCopy(x as u64 % 17));
    t.1.0 * 10 + t.0.0
}

pub trait TupleCollectProbe {
    type Item;
    fn left_shift_push(&mut self, item: Self::Item);
}

impl<A> TupleCollectProbe for (A, A) {
    type Item = A;

    fn left_shift_push(&mut self, mut item: A) {
        use std::mem::replace;
        let &mut (ref mut a, ref mut b,) = self;

        item = replace(b, item);
        item = replace(a, item);
        drop(item);
    }
}

pub fn shift2_generic_trait_probe(x: u32) -> u64 {
    let mut t = (10u64, 20u64);
    TupleCollectProbe::left_shift_push(&mut t, x as u64 % 17);
    t.1 * 10 + t.0
}
