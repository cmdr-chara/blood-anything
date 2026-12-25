pub fn rot13(text: &str) -> String {
    let to_enc = text.to_uppercase();
    to_enc
        .chars()
        .map(|c| match c {
            'A'..='M' => ((c as u8) + 13) as char,
            'N'..='Z' => ((c as u8) - 13) as char,
            _ => c,
        })
        .collect()
}


pub fn vernam_encrypt(plaintext: &str, key: &str) -> String {
    assert!(!key.is_empty(), "Key cannot be empty");

    let plaintext = plaintext.to_uppercase();
    let key = key.to_uppercase();

    let plaintext_bytes: Vec<u8> = plaintext
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| (c as u8) - b'A')
        .collect();

    let key_bytes: Vec<u8> = key
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| (c as u8) - b'A')
        .collect();

    assert!(
        !key_bytes.is_empty(),
        "Key must contain at least one letter"
    );

    plaintext_bytes
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let k = key_bytes[i % key_bytes.len()];
            let encrypted = (p + k) % 26;
            (encrypted + b'A') as char
        })
        .collect()
}

pub fn vernam_decrypt(ciphertext: &str, key: &str) -> String {
    assert!(!key.is_empty(), "Key cannot be empty");

    let ciphertext = ciphertext.to_uppercase();
    let key = key.to_uppercase();

    let ciphertext_bytes: Vec<u8> = ciphertext
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| (c as u8) - b'A')
        .collect();

    let key_bytes: Vec<u8> = key
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| (c as u8) - b'A')
        .collect();

    assert!(
        !key_bytes.is_empty(),
        "Key must contain at least one letter"
    );

    ciphertext_bytes
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let k = key_bytes[i % key_bytes.len()];
            // Add 26 before modulo to handle negative numbers properly
            let decrypted = (c + 26 - k) % 26;
            (decrypted + b'A') as char
        })
        .collect()
}


#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimeUnit {
    Seconds,
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
    Years,
}

impl TimeUnit {
    fn to_seconds(self) -> f64 {
        match self {
            TimeUnit::Seconds => 1.0,
            TimeUnit::Minutes => 60.0,
            TimeUnit::Hours => 3600.0,
            TimeUnit::Days => 86400.0,
            TimeUnit::Weeks => 604800.0,
            TimeUnit::Months => 2_629_800.0, // Approximate value
            TimeUnit::Years => 31_557_600.0, // Approximate value
        }
    }

    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "seconds" => Ok(TimeUnit::Seconds),
            "minutes" => Ok(TimeUnit::Minutes),
            "hours" => Ok(TimeUnit::Hours),
            "days" => Ok(TimeUnit::Days),
            "weeks" => Ok(TimeUnit::Weeks),
            "months" => Ok(TimeUnit::Months),
            "years" => Ok(TimeUnit::Years),
            _ => Err(format!(
                "Invalid unit {s} is not in seconds, minutes, hours, days, weeks, months, years."
            )),
        }
    }
}

pub fn convert_time(time_value: f64, unit_from: &str, unit_to: &str) -> Result<f64, String> {
    // Validate that time_value is non-negative
    if time_value < 0.0 || time_value.is_nan() || time_value.is_infinite() {
        return Err("'time_value' must be a non-negative number.".to_string());
    }

    // Parse units
    let from_unit = TimeUnit::from_str(unit_from)?;
    let to_unit = TimeUnit::from_str(unit_to)?;

    // Convert: time_value -> seconds -> target unit
    let seconds = time_value * from_unit.to_seconds();
    let result = seconds / to_unit.to_seconds();

    // Round to 3 decimal places
    Ok((result * 1000.0).round() / 1000.0)
}


const ROMAN_NUMERALS: [(u32, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

pub fn roman_to_int(roman: &str) -> Result<u32, String> {
    if roman.is_empty() {
        return Err("Roman numeral cannot be empty".to_string());
    }

    // Convert to uppercase for case-insensitive processing
    let roman = roman.to_uppercase();
    let chars: Vec<char> = roman.chars().collect();

    // Validate that all characters are valid Roman numerals
    for ch in &chars {
        if !matches!(ch, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M') {
            return Err(format!("Invalid Roman numeral character: '{ch}'"));
        }
    }

    let mut total: u32 = 0;
    let mut place = 0;

    while place < chars.len() {
        let current_val = char_to_value(chars[place]);

        // Check if we need to use subtractive notation
        if place + 1 < chars.len() {
            let next_val = char_to_value(chars[place + 1]);

            if current_val < next_val {
                // Subtractive case (e.g., IV, IX, XL, XC, CD, CM)
                total += next_val - current_val;
                place += 2;
                continue;
            }
        }

        // Normal case - just add the value
        total += current_val;
        place += 1;
    }

    if total == 0 || total > 3999 {
        return Err(format!(
            "Result {total} is out of valid range (1-3999) for Roman numerals"
        ));
    }

    Ok(total)
}

pub fn int_to_roman(mut number: u32) -> Result<String, String> {
    if number == 0 || number > 3999 {
        return Err(format!(
            "Number {number} is out of valid range (1-3999) for Roman numerals"
        ));
    }

    let mut result = String::new();

    for (value, numeral) in ROMAN_NUMERALS.iter() {
        let count = number / value;
        if count > 0 {
            result.push_str(&numeral.repeat(count as usize));
            number %= value;
        }

        if number == 0 {
            break;
        }
    }

    Ok(result)
}

fn char_to_value(ch: char) -> u32 {
    match ch {
        'I' => 1,
        'V' => 5,
        'X' => 10,
        'L' => 50,
        'C' => 100,
        'D' => 500,
        'M' => 1000,
        _ => panic!("Invalid Roman numeral character: {ch}"),
    }
}


use std::cmp::max;

pub fn score_function(
    source_char: char,
    target_char: char,
    match_score: i32,
    mismatch_score: i32,
    gap_score: i32,
) -> i32 {
    if source_char == '-' || target_char == '-' {
        gap_score
    } else if source_char == target_char {
        match_score
    } else {
        mismatch_score
    }
}

pub fn smith_waterman(
    query: &str,
    subject: &str,
    match_score: i32,
    mismatch_score: i32,
    gap_score: i32,
) -> Vec<Vec<i32>> {
    let query_upper: Vec<char> = query.to_uppercase().chars().collect();
    let subject_upper: Vec<char> = subject.to_uppercase().chars().collect();

    let m = query_upper.len();
    let n = subject_upper.len();

    // Initialize scoring matrix with zeros
    let mut score = vec![vec![0; n + 1]; m + 1];

    // Fill the scoring matrix using dynamic programming
    for i in 1..=m {
        for j in 1..=n {
            // Calculate score for match/mismatch
            let match_or_mismatch = score[i - 1][j - 1]
                + score_function(
                    query_upper[i - 1],
                    subject_upper[j - 1],
                    match_score,
                    mismatch_score,
                    gap_score,
                );

            // Calculate score for deletion (gap in subject)
            let delete = score[i - 1][j] + gap_score;

            // Calculate score for insertion (gap in query)
            let insert = score[i][j - 1] + gap_score;

            // Take maximum of all options, but never go below 0 (local alignment)
            score[i][j] = max(0, max(match_or_mismatch, max(delete, insert)));
        }
    }

    score
}

pub fn traceback(
    score: &[Vec<i32>],
    query: &str,
    subject: &str,
    match_score: i32,
    mismatch_score: i32,
    gap_score: i32,
) -> String {
    let query_upper: Vec<char> = query.to_uppercase().chars().collect();
    let subject_upper: Vec<char> = subject.to_uppercase().chars().collect();

    // Find the cell with maximum score
    let mut max_value = 0;
    let (mut i_max, mut j_max) = (0, 0);

    for (i, row) in score.iter().enumerate() {
        for (j, &value) in row.iter().enumerate() {
            if value > max_value {
                max_value = value;
                i_max = i;
                j_max = j;
            }
        }
    }

    // If no significant alignment found, return empty string
    if max_value <= 0 {
        return String::new();
    }

    // Traceback from the maximum scoring cell
    let (mut i, mut j) = (i_max, j_max);
    let mut align1 = Vec::new();
    let mut align2 = Vec::new();

    // Continue tracing back until we hit a cell with score 0
    while i > 0 && j > 0 && score[i][j] > 0 {
        let current_score = score[i][j];

        // Check if we came from diagonal (match/mismatch)
        if current_score
            == score[i - 1][j - 1]
                + score_function(
                    query_upper[i - 1],
                    subject_upper[j - 1],
                    match_score,
                    mismatch_score,
                    gap_score,
                )
        {
            align1.push(query_upper[i - 1]);
            align2.push(subject_upper[j - 1]);
            i -= 1;
            j -= 1;
        }
        // Check if we came from above (deletion/gap in subject)
        else if current_score == score[i - 1][j] + gap_score {
            align1.push(query_upper[i - 1]);
            align2.push('-');
            i -= 1;
        }
        // Otherwise we came from left (insertion/gap in query)
        else {
            align1.push('-');
            align2.push(subject_upper[j - 1]);
            j -= 1;
        }
    }

    // Reverse the sequences (we built them backwards)
    align1.reverse();
    align2.reverse();

    format!(
        "{}\n{}",
        align1.into_iter().collect::<String>(),
        align2.into_iter().collect::<String>()
    )
}
fn hash_str(s: &str) -> u64 {
    let mut h = 0u64;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h
}

pub fn rot13_probe(seed: u64) -> u64 {
    let words = ["hello world", "Grüße ABC", "xyz MNO", "😀test zzz"];
    hash_str(&rot13(words[(seed % 4) as usize]))
}

pub fn vernam_probe(seed: u64) -> u64 {
    let pt = ["HELLO", "attackatdawn", "XYZ"];
    let ks = ["KEY", "lemon", "Q"];
    let a = vernam_encrypt(pt[(seed % 3) as usize], ks[(seed % 3) as usize]);
    let b = vernam_decrypt(&a, ks[(seed % 3) as usize]);
    hash_str(&a).wrapping_add(hash_str(&b))
}

pub fn time_probe(seed: u64) -> u64 {
    let units = ["second", "minute", "hour", "day", "sec", "min"];
    let f = units[(seed % 6) as usize];
    let t = units[((seed / 2) % 6) as usize];
    match convert_time((seed % 100) as f64 + 0.5, f, t) {
        Ok(v) => (v * 1000.0) as u64,
        Err(_) => 99999,
    }
}

pub fn roman_probe(seed: u64) -> u64 {
    let numerals = ["XIV", "mmxxiv", "ic", "MCMXCIX", "iiii"];
    match roman_to_int(numerals[(seed % 5) as usize]) {
        Ok(v) => v as u64 + 5000,
        Err(_) => 1,
    }
}

pub fn smith_probe(seed: u64) -> u64 {
    let a = ["ACACACTA", "agcacaca", "GATTACA"];
    let b = ["AGCACACA", "acacacta", "GCATGCU"];
    let x = a[(seed % 3) as usize];
    let y = b[(seed % 3) as usize];
    let matrix = smith_waterman(x, y, 2, -1, -1);
    let aligned = traceback(&matrix, x, y, 2, -1, -1);
    let mut h = hash_str(&aligned);
    for row in &matrix {
        for v in row {
            h = h.wrapping_mul(31).wrapping_add(*v as u64);
        }
    }
    h
}
