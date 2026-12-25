use std::convert::TryInto;

#[derive(Debug)]
pub struct Dim(pub u32);
#[derive(Debug)]
pub struct Pair(pub u32, pub u32);
#[derive(Debug)]
pub enum Outer {
    Wrapped(Dim),
    Two(Pair),
}

fn conv_reads(x: u64) -> Result<u32, Outer> {
    x.try_into()
        .map_err(|e: std::num::TryFromIntError| { let held = e; drop(held); Dim(1u32) })
        .map_err(Outer::Wrapped)
}

fn dim_from_interror(e: std::num::TryFromIntError) -> Dim {
    Dim(format!("{e}").len() as u32)
}

fn conv_fnpath_first(x: u64) -> Result<u32, Outer> {
    x.try_into()
        .map_err(dim_from_interror)
        .map_err(Outer::Wrapped)
}

fn multi_field(x: u64) -> Result<u32, Outer> {
    if x > 9 {
        return Err(Outer::Two(Pair(1, 2)));
    }
    Ok(x as u32)
}

pub fn observe_neg(x: u64) -> u64 {
    match conv_reads(x) {
        Ok(v) => v as u64,
        Err(_) => 5,
    }
}

fn main() {}
