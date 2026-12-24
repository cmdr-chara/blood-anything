pub fn sincos_effect_probe(seed: u64) -> u64 {
    let mut i = 0u64;
    // receiver with a side effect: must evaluate exactly once in both languages
    let (s, c) = { i += 1; (seed % 50) as f64 * 0.3 + 0.1 + i as f64 * 0.0 }.sin_cos();
    let twice = { i += 1; i };
    (s * 100.0 + c * 200.0 + twice as f64) as u64
}

pub fn literal_probe(seed: u64) -> u64 {
    // untyped float literals as receivers and arguments
    // unsuffixed literals with type inferred from use
    let x = 0.75f64;
    let a = x.sin() + x.cos();
    let y: f64 = 2.0;
    let b = y.ln() + y.log2();
    let z: f64 = 1.0;
    let c = z.atan2(if seed % 2 == 0 { 2.0 } else { 3.0 });
    (a * 100.0 + b * 10.0 + c * 1000.0) as u64 + seed % 3
}

pub fn atan2_effect_probe(seed: u64) -> u64 {
    let mut order = 0u64;
    // receiver evaluated before the argument in both languages
    let r = { order = order * 10 + 1; (seed % 10) as f64 + 1.0 }
        .atan2({ order = order * 10 + 2; 2.0 });
    (r * 1000.0) as u64 + order
}
