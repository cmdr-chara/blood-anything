pub fn factors(number: u64) -> Vec<u64> {
    let mut factors: Vec<u64> = Vec::new();

    for i in 1..=((number as f64).sqrt() as u64) {
        if number.is_multiple_of(i) {
            factors.push(i);
            if i != number / i {
                factors.push(number / i);
            }
        }
    }

    factors.sort();
    factors
}

pub fn factors_check(seed: u64) -> u64 {
    let number = seed % 100000 + 1;
    let result = factors(number);
    let mut total = result.len() as u64;
    for (i, &f) in result.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(f).wrapping_add(i as u64);
    }
    total
}
