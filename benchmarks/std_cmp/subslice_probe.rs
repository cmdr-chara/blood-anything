pub fn copy_sub(seed: u64) -> u64 {
    let mut digest = [0u32; 8];
    let words = [0x12345678u32, 0x9abcdef0, 0xfeedface, 0x0badf00d];
    let i = (seed % 2) as usize;
    digest[i * 4..i * 4 + 4].copy_from_slice(&words);
    let mut total = 0u64;
    for (k, &w) in digest.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(w as u64).wrapping_add(k as u64);
    }
    total
}

pub fn copy_sub_to(seed: u64) -> u64 {
    let mut w = [0u32; 20];
    let m = [7u32, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22];
    w[..16].copy_from_slice(&m);
    let mut total = seed;
    for (k, &x) in w.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}

pub fn copy_sub_from(seed: u64) -> u64 {
    let mut tmp = [0u8; 4];
    let start = (seed % 3) as usize;
    tmp[..2].copy_from_slice(&[117u8, 112]);
    let mut total = start as u64;
    for (k, &x) in tmp.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}

pub fn sort_sub(seed: u64) -> u64 {
    let mut v = vec![9u32, 7, 5, 3, 1, 8, 6, 4, 2, 0];
    let a = (seed % 3) as usize;
    v[a + 1..a + 5].sort();
    let mut total = 0u64;
    for (k, &x) in v.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}

pub fn sort_unstable_check(seed: u64) -> u64 {
    let mut v = vec![9u32, 7, 5, 3, 1, 8, 6, 4, 2, 0];
    v.sort_unstable();
    let mut total = seed;
    for (k, &x) in v.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}

pub fn sort_strs(seed: u64) -> u64 {
    let mut v: Vec<&str> = vec!["pear", "apple", "banana", "apple"];
    v.sort();
    let mut total = seed;
    for (k, s) in v.iter().enumerate() {
        for b in s.bytes() {
            total = total.wrapping_mul(31).wrapping_add(b as u64);
        }
        total = total.wrapping_add(k as u64);
    }
    total
}

pub fn fill_check(seed: u64) -> u64 {
    let mut v = vec![0u32; 6];
    let value = (seed % 100) as u32;
    v.fill(value);
    v[2..4].fill(value.wrapping_add(1));
    let mut total = 0u64;
    for (k, &x) in v.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}

pub fn swap_check(seed: u64) -> u64 {
    let mut v = vec![10u32, 20, 30, 40, 50];
    let a = (seed % 5) as usize;
    let b = ((seed / 5) % 5) as usize;
    v.swap(a, b);
    let mut total = 0u64;
    for (k, &x) in v.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(x as u64).wrapping_add(k as u64);
    }
    total
}
