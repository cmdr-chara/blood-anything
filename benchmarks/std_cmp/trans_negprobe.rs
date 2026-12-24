pub fn f32_sin_must_stay_todo(seed: u64) -> u64 {
    let x = (seed % 10) as f32 * 0.3;
    (x.sin() * 100.0) as u64
}
pub fn f32_exp_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f32 * 0.1).exp() as u64
}
pub fn f32_atan2_must_stay_todo(seed: u64) -> u64 {
    ((seed % 3) as f32 + 1.0).atan2(2.0) as u64
}
pub fn f32_sincos_must_stay_todo(seed: u64) -> u64 {
    let (s, _c) = ((seed % 7) as f32 * 0.2).sin_cos();
    (s * 100.0) as u64
}
