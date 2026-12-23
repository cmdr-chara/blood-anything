pub fn add(left: i32, right: i32) -> i32 {
    left + right
}

pub fn copy_bytes(src: &[u8], dst: &mut [u8]) -> u64 {
    let n = src.len().min(dst.len());
    dst[..n].copy_from_slice(&src[..n]);
    n as u64
}
