#[derive(PartialOrd, PartialEq, Eq)]
pub enum Colors {
    Red,   // \
    White, //  | Define the three colors of the Dutch Flag: 🇳🇱
    Blue,  // /
}
use Colors::{Blue, Red, White};

// Algorithm implementation
pub fn dutch_national_flag_sort(mut sequence: Vec<Colors>) -> Vec<Colors> {
    // We take ownership of `sequence` because the original `sequence` will be modified and then returned
    let length = sequence.len();
    if length <= 1 {
        return sequence; // Arrays of length 0 or 1 are automatically sorted
    }
    let mut low = 0;
    let mut mid = 0;
    let mut high = length - 1;
    while mid <= high {
        match sequence[mid] {
            Red => {
                sequence.swap(low, mid);
                low += 1;
                mid += 1;
            }
            White => {
                mid += 1;
            }
            Blue => {
                sequence.swap(mid, high);
                high -= 1;
            }
        }
    }
    sequence
}

pub fn dutch_check(seed: u64) -> u64 {
    let len = (seed % 6 + 5) as usize;
    let mut sequence = Vec::new();
    let mut x = seed | 1;
    for _ in 0..len {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        sequence.push(match (x >> 33) % 3 {
            0 => Red,
            1 => White,
            _ => Blue,
        });
    }
    let sorted = dutch_national_flag_sort(sequence);
    let mut total = sorted.len() as u64;
    for (i, c) in sorted.iter().enumerate() {
        let v = match c {
            Red => 1u64,
            White => 2,
            Blue => 3,
        };
        total = total.wrapping_mul(31).wrapping_add(v).wrapping_add(i as u64);
    }
    total
}
