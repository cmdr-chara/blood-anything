const BLOCK_BITS: usize = 512;
const BLOCK_BYTES: usize = BLOCK_BITS / 8;
const BLOCK_WORDS: usize = BLOCK_BYTES / 4;

fn pad(message: &[u8]) -> Vec<u8> {
    let bit_len = (message.len() as u64).wrapping_mul(8);

    let mut padded = message.to_vec();
    padded.push(0x80); // append the '1' bit followed by seven '0' bits

    // Append zero bytes until length ≡ 56 (mod 64)
    while padded.len() % BLOCK_BYTES != 56 {
        padded.push(0x00);
    }

    // Append original length as 64-bit big-endian
    padded.extend_from_slice(&bit_len.to_be_bytes());

    debug_assert!(padded.len().is_multiple_of(BLOCK_BYTES));
    padded
}

fn parse_block(block: &[u8]) -> [u32; BLOCK_WORDS] {
    debug_assert_eq!(block.len(), BLOCK_BYTES);

    let mut words = [0u32; BLOCK_WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        *word = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
    }
    words
}

pub fn pad_check(seed: u64) -> u64 {
    let n = ((seed % 200) + 1) as usize;
    let mut msg = Vec::new();
    for i in 0..n {
        msg.push((seed as u32).wrapping_add(i as u32) as u8);
    }
    let padded = pad(&msg);
    let mut acc = padded.len() as u64;
    for i in 0..padded.len() {
        acc = acc.wrapping_mul(31).wrapping_add(padded[i] as u64);
    }
    acc
}

pub fn parse_check(seed: u64) -> u64 {
    let mut block = Vec::new();
    for i in 0..64 {
        block.push((seed as u32).wrapping_mul(97).wrapping_add(i as u32) as u8);
    }
    let words = parse_block(&block);
    let mut acc = 0u64;
    for i in 0..16 {
        acc = acc.wrapping_mul(31).wrapping_add(words[i] as u64);
    }
    acc
}
