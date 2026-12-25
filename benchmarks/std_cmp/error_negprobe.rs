// Negative probes: shapes that must stay TODO because Blood cannot represent
// them exactly.
use std::io::{self, ErrorKind};

pub struct Outer;

// io::Error::new with a non-text payload: the Display text of an arbitrary
// error value cannot be captured eagerly in general.
pub fn payload_error(seed: u64) -> u64 {
    let inner = io::Error::new(ErrorKind::Other, "inner");
    let outer = io::Error::new(ErrorKind::InvalidData, inner);
    if outer.kind() == ErrorKind::InvalidData {
        seed
    } else {
        0
    }
}

// Matching a nested error variant directly inside Err(..): enum variant
// destructuring in error position is unsupported.
pub enum Wrap { Io(io::Error), Other }

fn fail_io(seed: u64) -> Result<u64, Wrap> {
    if seed % 2 == 0 {
        Ok(seed)
    } else {
        Err(Wrap::Io(io::Error::new(ErrorKind::NotFound, "x")))
    }
}

pub fn nested_destructure(seed: u64) -> u64 {
    match fail_io(seed) {
        Ok(v) => v,
        Err(Wrap::Io(e)) => e.to_string().len() as u64,
        Err(Wrap::Other) => 9,
    }
}

fn uses_payload(e: std::num::ParseIntError) -> &'static str {
    let _ = e;
    "used"
}

// map_err on a parse with a conversion that READS the error payload:
// ParseIntError has no Blood representation, so this must stay TODO.
pub fn parse_payload_read(seed: u64) -> Result<u64, &'static str> {
    let v = u64::from_str_radix("1f", 16).map_err(|e| {
        let _ = e;
        "read"
    })?;
    Ok(v + seed)
}

// A function-path conversion needs the payload value: stays TODO on parse.
pub fn parse_fnpath(seed: u64) -> Result<u64, &'static str> {
    let v = u64::from_str_radix("1f", 16).map_err(uses_payload)?;
    Ok(v + seed)
}
