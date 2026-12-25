const BLOCK_WORDS: usize = 16;
const ROUNDS: usize = 80;

fn schedule(m: [u32; BLOCK_WORDS]) -> [u32; ROUNDS] {
    let mut w = [0u32; ROUNDS];
    w[..BLOCK_WORDS].copy_from_slice(&m);

    for t in BLOCK_WORDS..ROUNDS {
        w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
    }
    w
}

pub fn schedule_check(seed: u64) -> u64 {
    let mut m = [0u32; BLOCK_WORDS];
    let mut x = seed | 1;
    for slot in m.iter_mut() {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *slot = (x >> 33) as u32;
    }
    let w = schedule(m);
    let mut total = 0u64;
    for (i, &v) in w.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(v as u64).wrapping_add(i as u64);
    }
    total
}
