const AES_WORD_SIZE: usize = 4;
type Byte = u8;
type AesWord = [Byte; AES_WORD_SIZE];

enum AesMode {
    Encryption,
    Decryption,
}

fn shift_rows(block: &mut [Byte], mode: AesMode) {
    // skip the first row, index begin from 1
    for row in 1..4 {
        let mut row_word: AesWord = [0u8; 4];
        row_word.copy_from_slice(&block[row * 4..row * 4 + 4]);
        for col in 0..4 {
            block[row * 4 + col] = match mode {
                AesMode::Encryption => row_word[(col + row) % 4],
                AesMode::Decryption => row_word[(col + 4 - row) % 4],
            }
        }
    }
}

fn shift_rows_pub(block: &mut [Byte], encrypt: bool) {
    if encrypt {
        shift_rows(block, AesMode::Encryption);
    } else {
        shift_rows(block, AesMode::Decryption);
    }
}

pub fn shift_rows_check(seed: u64) -> u64 {
    let mut block = [0u8; 16];
    let mut x = seed | 1;
    for slot in block.iter_mut() {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *slot = (x >> 33) as u8;
    }
    let encrypt = seed % 2 == 0;
    shift_rows_pub(&mut block, encrypt);
    let mut total = 0u64;
    for (i, &b) in block.iter().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(b as u64).wrapping_add(i as u64);
    }
    total
}
