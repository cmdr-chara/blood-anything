// Check methods outside the verified platform libm dispatch at both widths.
pub fn exp_m1_f32_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f32 * 0.1).exp_m1() as u64
}
pub fn ln_1p_f32_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f32 * 0.1).ln_1p() as u64
}
pub fn log_base_f32_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f32 + 1.0).log(2.0) as u64
}
pub fn exp_m1_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f64 * 0.1).exp_m1() as u64
}
pub fn ln_1p_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f64 * 0.1).ln_1p() as u64
}
pub fn log_base_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f64 + 1.0).log(2.0) as u64
}
