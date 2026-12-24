fn fallible(x: u32) -> Result<u32, String> {
    if x > 100 {
        return Err("too big".to_string());
    }
    Ok(x.wrapping_mul(3))
}

pub fn unwrap_or_else_check(seed: u64) -> u64 {
    let x = (seed % 200) as u32;
    fallible(x).unwrap_or_else(|e| (e.len() as u32).wrapping_mul(7)) as u64
}
