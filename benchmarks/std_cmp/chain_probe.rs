use std::fmt;

#[derive(Debug)]
pub struct First(pub u32);
#[derive(Debug)]
pub struct Dim(pub u32);
#[derive(Debug)]
pub struct Second(pub u32);
#[derive(Debug)]
pub enum Outer {
    Wrapped(Second),
}

fn base(x: u32) -> Result<u32, First> {
    if x % 3 == 0 {
        Err(First(x.wrapping_add(1)))
    } else {
        Ok(x.wrapping_mul(2))
    }
}

pub fn chained(x: u32) -> Result<u32, Outer> {
    base(x)
        .map_err(|e| Second(e.0.wrapping_add(100)))
        .map_err(Outer::Wrapped)
}

pub fn chained_mixed(x: u32) -> Result<u32, Outer> {
    let r = base(x).map_err(|e| Second(e.0.wrapping_add(100))).map_err(Outer::Wrapped)?;
    Ok(r.wrapping_add(1))
}

fn second_code(o: Outer) -> u32 {
    match o {
        Outer::Wrapped(inner) => inner.0,
    }
}

pub fn observe(x: u32) -> u64 {
    match chained(x) {
        Ok(v) => v as u64,
        Err(e) => 10000u64 + second_code(e) as u64,
    }
}

pub fn observe_mixed(x: u32) -> u64 {
    match chained_mixed(x) {
        Ok(v) => v as u64,
        Err(e) => 20000u64 + second_code(e) as u64,
    }
}


fn bump(counter: &mut u64) -> u32 {
    *counter += 1;
    *counter as u32
}

fn chained_tail_fx(x: u32, counter: &mut u64) -> Result<u32, Outer> {
    base(x)
        .map_err(|e| {
            *counter += 10;
            Second(e.0.wrapping_add(bump(counter)))
        })
        .map_err(Outer::Wrapped)
}

pub fn chained_effects(x: u32, counter: &mut u64) -> u64 {
    match chained_tail_fx(x, counter) {
        Ok(v) => v as u64,
        Err(e) => 30000u64 + second_code(e) as u64,
    }
}

fn chained_tail_lit(x: u32) -> Result<u32, Outer> {
    base(x)
        .map_err(|e| Second(e.0.wrapping_add(7)))
        .map_err(Outer::Wrapped)
}

pub fn chained_literal(x: u32) -> u64 {
    match chained_tail_lit(x) {
        Ok(v) => v as u64,
        Err(e) => 40000u64 + second_code(e) as u64,
    }
}

pub fn observe_fx(seed: u32) -> u64 {
    let mut counter: u64 = 0;
    let a = chained_effects(seed, &mut counter);
    a * 100 + counter
}

pub fn observe_lit(seed: u32) -> u64 {
    chained_literal(seed)
}


fn try_chain(x: u64) -> Result<u32, Outer> {
    use std::convert::TryInto;
    x.try_into()
        .map_err(|_| Second(555u32))
        .map_err(Outer::Wrapped)
}

pub fn observe_try(x: u64) -> u64 {
    match try_chain(x) {
        Ok(v) => v as u64,
        Err(e) => 99000u64 + match e { Outer::Wrapped(inner) => inner.0 } as u64,
    }
}

fn try_chain_lit(x: u64) -> Result<u32, Outer> {
    use std::convert::TryInto;
    x.try_into()
        .map_err(|_| Second(7))
        .map_err(Outer::Wrapped)
}

pub fn observe_try_lit(x: u64) -> u64 {
    match try_chain_lit(x) {
        Ok(v) => v as u64,
        Err(e) => 88000u64 + match e { Outer::Wrapped(inner) => inner.0 } as u64,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let x: u32 = args.get(1).map(|s| s.parse().unwrap()).unwrap_or(7);
    println!("{}", observe(x));
    println!("{}", observe_mixed(x));
}
