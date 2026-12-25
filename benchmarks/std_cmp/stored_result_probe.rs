// Concrete Result values stored in variables and passed across the
// fail-channel / std.Result boundary, compared bitwise with Rust.
use std::io;

fn produce(n: u32) -> io::Result<u32> {
    if n & 1 == 0 { Ok(n + 10) } else { Err(io::Error::new(io::ErrorKind::InvalidData, "odd")) }
}

// A concrete io::Result stored in a local, then rewrapped: the exact
// LineColIterator shape that the stored-Result TODO rejected.
#[inline(never)]
pub fn probe_store_rewrap(n: u32) -> u64 {
    let stored = produce(n);
    let rewrapped = match stored {
        Ok(v) => Some(Ok(v)),
        Err(e) => Some(Err(e)),
    };
    match rewrapped {
        Some(Ok(v)) => v as u64,
        Some(Err(e)) => 1000 + e.to_string().len() as u64,
        None => 0,
    }
}

// Stored concrete Result passed into another function by value.
fn consume(stored: io::Result<u32>) -> u64 {
    match stored {
        Ok(v) => v as u64 * 3,
        Err(e) => e.to_string().len() as u64,
    }
}

#[inline(never)]
pub fn probe_store_pass(n: u32) -> u64 {
    let stored = produce(n);
    consume(stored)
}

// Stored concrete Result returned across two hops.
fn hop(n: u32) -> io::Result<u32> {
    let stored = produce(n);
    stored
}

#[inline(never)]
pub fn probe_store_return(n: u32) -> u64 {
    match hop(n) {
        Ok(v) => v as u64,
        Err(e) => e.to_string().len() as u64,
    }
}

// The fail-channel world calling the value world and storing the outcome.
#[inline(never)]
pub fn probe_effectful(n: u32) -> u64 {
    let first = produce(n);
    let second = produce(n.count_ones());
    let a = match first {
        Ok(v) => v,
        Err(e) => return 500 + e.to_string().len() as u64,
    };
    match second {
        Ok(b) => (a + b) as u64,
        Err(_) => a as u64,
    }
}
