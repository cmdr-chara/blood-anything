pub fn vigenere(plain_text: &str, key: &str) -> String {
    // Remove all unicode and non-ascii characters from key
    let key: String = key.chars().filter(|&c| c.is_ascii_alphabetic()).collect();
    let key = key.to_ascii_lowercase();

    let key_len = key.len();
    if key_len == 0 {
        return String::from(plain_text);
    }

    let mut index = 0;

    plain_text
        .chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                let first = if c.is_ascii_lowercase() { b'a' } else { b'A' };
                let shift = key.as_bytes()[index % key_len] - b'a';
                index += 1;
                // modulo the distance to keep character range
                (first + (c as u8 + shift - first) % 26) as char
            } else {
                c
            }
        })
        .collect()
}

fn build_text(seed: u64, len: usize) -> String {
    let mut x = seed | 1;
    let mut out = String::new();
    for _ in 0..len {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r = (x >> 33) % 60;
        let c = match r {
            0..=25 => (b'a' + r as u8) as char,
            26..=51 => (b'A' + (r - 26) as u8) as char,
            52 => ' ',
            53 => '.',
            54 => ',',
            55 => '!',
            _ => '0',
        };
        out.push(c);
    }
    out
}

fn checksum_str(s: &str) -> u64 {
    let mut total = s.len() as u64;
    for (i, b) in s.bytes().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(b as u64).wrapping_add(i as u64);
    }
    total
}

pub fn vigenere_check(seed: u64) -> u64 {
    let plain = build_text(seed, 40);
    let key = build_text(seed.wrapping_add(7), 6);
    let result = vigenere(&plain, &key);
    checksum_str(&result)
}

pub fn vigenere_empty_key_check(seed: u64) -> u64 {
    let plain = build_text(seed, 20);
    let result = vigenere(&plain, "1.!");
    checksum_str(&result)
}
