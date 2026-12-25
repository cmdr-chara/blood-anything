pub fn f32_sin_probe(seed: u64) -> u64 {
    let x = (seed % 100) as f32 * 0.031;
    (x.sin() * 1000.0 + x.cos() * 2000.0) as u64
}
pub fn f32_sincos_probe(seed: u64) -> u64 {
    let mut order = 0u64;
    let (s, c) = { order += 1; (seed % 50) as f32 * 0.02 + order as f32 * 0.0 }.sin_cos();
    (s * 100.0 + c * 300.0) as u64 + order
}
pub fn f32_atan2_probe(seed: u64) -> u64 {
    let y = (seed % 10) as f32 + 0.5;
    (y.atan2(2.0) * 1000.0) as u64
}
pub fn f32_ln_probe(seed: u64) -> u64 {
    let x = (seed % 20) as f32 * 0.5 + 0.25;
    (x.ln() * -100.0 + x.log2() * 10.0 + x.exp2() + x.exp()) as u64
}
