// Methods outside the verified transcendental set must stay TODO: they are
// not part of the system-libm dispatch (hypot, exp_m1, ln_1p, log with base)
// at either width.
pub fn hypot_f64_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f64 + 1.0).hypot(2.0) as u64
}
pub fn hypot_f32_must_stay_todo(seed: u64) -> u64 {
    ((seed % 5) as f32 + 1.0).hypot(2.0) as u64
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
