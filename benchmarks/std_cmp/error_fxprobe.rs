// Effect and unsuffixed-literal probes: receiver/argument side effects must
// evaluate exactly once in Rust order.
use std::io::{self, ErrorKind};

fn bump_kind(seed: u64, log: &mut u64) -> ErrorKind {
    *log += 1;
    if seed % 2 == 0 { ErrorKind::InvalidData } else { ErrorKind::NotFound }
}

pub fn effectful_construction(seed: u64) -> u64 {
    let mut log = 0u64;
    let e = io::Error::new(bump_kind(seed, &mut log), "made");
    let kind_score = if e.kind() == ErrorKind::InvalidData { 21u64 } else { 1 };
    log.wrapping_mul(1000).wrapping_add(kind_score)
}

fn io_fail_lit(seed: u64) -> Result<u64, io::Error> {
    if seed % 2 == 0 {
        Ok(seed)
    } else {
        Err(io::Error::new(ErrorKind::InvalidData, "lit"))
    }
}

pub fn literal_arms(seed: u64) -> u64 {
    match io_fail_lit(seed) {
        Ok(v) => v.wrapping_add(10),
        Err(e) => (if e.kind() == ErrorKind::InvalidData { 3u64 } else { 4 })
            .wrapping_mul(100)
            .wrapping_add(e.to_string().len() as u64),
    }
}

fn make_counted(count: &mut u64) -> io::Error {
    *count += 1;
    io::Error::new(ErrorKind::NotFound, "eff")
}

pub fn effectful_kind_check(seed: u64) -> u64 {
    let mut count = 0u64;
    let score = if make_counted(&mut count).kind() == ErrorKind::NotFound { 7u64 } else { 9 };
    count.wrapping_mul(100).wrapping_add(score).wrapping_add(seed % 2)
}
