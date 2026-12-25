// Original bodies of the text, sort and copy functions, with numeric wrappers.
type Byte = u8;
const AES_WORD_SIZE: usize = 4;
const AES_BLOCK_SIZE: usize = 16;
const AES_NUM_BLOCK_WORDS: usize = AES_BLOCK_SIZE / AES_WORD_SIZE;

pub fn cycle_sort(arr: &mut [i32]) {
    for cycle_start in 0..arr.len() {
        let mut item = arr[cycle_start];
        let mut pos = cycle_start;
        for i in arr.iter().skip(cycle_start + 1) {
            if *i < item {
                pos += 1;
            }
        }
        if pos == cycle_start {
            continue;
        }
        while item == arr[pos] {
            pos += 1;
        }
        std::mem::swap(&mut arr[pos], &mut item);
        while pos != cycle_start {
            pos = cycle_start;
            for i in arr.iter().skip(cycle_start + 1) {
                if *i < item {
                    pos += 1;
                }
            }
            while item == arr[pos] {
                pos += 1;
            }
            std::mem::swap(&mut arr[pos], &mut item);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfixToPostfixError {
    UnknownCharacter(char),
    UnmatchedParent,
}
pub fn infix_to_postfix(infix: &str) -> Result<String, InfixToPostfixError> {
    let mut postfix = String::new();
    let mut stack: Vec<char> = Vec::new();
    let precedence = |op: char| -> u8 {
        match op {
            '+' | '-' => 1,
            '*' | '/' => 2,
            '^' => 3,
            _ => 0,
        }
    };

    for token in infix.chars() {
        match token {
            c if c.is_alphanumeric() => {
                postfix.push(c);
            }
            '(' => {
                stack.push('(');
            }
            ')' => {
                while let Some(top) = stack.pop() {
                    if top == '(' {
                        break;
                    }
                    postfix.push(top);
                }
            }
            '+' | '-' | '*' | '/' | '^' => {
                while let Some(top) = stack.last() {
                    if *top == '(' || precedence(*top) < precedence(token) {
                        break;
                    }
                    postfix.push(stack.pop().unwrap());
                }
                stack.push(token);
            }
            other => return Err(InfixToPostfixError::UnknownCharacter(other)),
        }
    }

    while let Some(top) = stack.pop() {
        if top == '(' {
            return Err(InfixToPostfixError::UnmatchedParent);
        }

        postfix.push(top);
    }

    Ok(postfix)
}

pub fn mex_using_sort(arr: &[i64]) -> i64 {
    let mut arr = arr.to_vec();
    arr.sort();
    let mut mex = 0;
    for x in arr {
        if x == mex {
            mex += 1;
        }
    }
    mex
}

pub fn zellers_congruence_algorithm(date: i32, month: i32, year: i32, as_string: bool) -> String {
    let q = date;
    let (m, y) = if month < 3 {
        (month + 12, year - 1)
    } else {
        (month, year)
    };
    let day: i32 =
        (q + (26 * (m + 1) / 10) + (y % 100) + ((y % 100) / 4) + ((y / 100) / 4) + (5 * (y / 100)))
            % 7;
    if as_string {
        number_to_day(day)
    } else {
        day.to_string()
    }
    /* Note that the day follows the following guidelines:
    0 = Saturday
    1 = Sunday
    2 = Monday
    3 = Tuesday
    4 = Wednesday
    5 = Thursday
    6 = Friday
    */
}

fn number_to_day(number: i32) -> String {
    let days = [
        "Saturday",
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
    ];
    String::from(days[number as usize])
}

fn transpose_block(block: &mut [u8]) {
    let mut src_block = [0u8; AES_BLOCK_SIZE];
    src_block.copy_from_slice(block);
    for row in 0..4 {
        for col in 0..4 {
            block[row * 4 + col] = src_block[col * 4 + row];
        }
    }
}

fn next(x: u64) -> u64 {
    x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
}

fn text_sum(s: &str) -> u64 {
    let mut total = s.len() as u64;
    for b in s.bytes() {
        total = total.wrapping_mul(31).wrapping_add(b as u64);
    }
    total
}

pub fn cycle_sort_check(seed: u64) -> u64 {
    let mut x = seed;
    let mut values = Vec::new();
    for _ in 0..(seed % 9) {
        x = next(x);
        values.push(((x >> 33) % 7) as i32 - 3);
    }
    cycle_sort(&mut values);
    let mut total = values.len() as u64;
    for v in values.iter() {
        total = total.wrapping_mul(31).wrapping_add(*v as u64);
    }
    total
}

pub fn infix_check(seed: u64) -> u64 {
    let mut x = seed;
    let mut text = String::new();
    for _ in 0..(seed % 12) {
        x = next(x);
        text.push(match (x >> 33) % 13 {
            0 | 1 => '(',
            2 | 3 => ')',
            4 => '+',
            5 => '-',
            6 => '*',
            7 => '/',
            8 => '^',
            9 => 'é',
            10 => if x >> 60 == 0 { '?' } else { '7' },
            _ => 'a',
        });
    }
    match infix_to_postfix(&text) {
        Ok(out) => text_sum(&out),
        Err(_) => 3,
    }
}

pub fn mex_check(seed: u64) -> i64 {
    let mut x = seed;
    let mut values = Vec::new();
    for _ in 0..(seed % 10) {
        x = next(x);
        values.push(((x >> 33) % 8) as i64 - 1);
    }
    mex_using_sort(&values)
}

pub fn zellers_check(seed: u64) -> u64 {
    let x = next(seed) >> 20;
    let (day, month) = ((x % 31) as i32 + 1, (x / 31 % 12) as i32 + 1);
    let year = (x / 372 % 3000) as i32 + 1;
    text_sum(&zellers_congruence_algorithm(day, month, year, true))
        ^ text_sum(&zellers_congruence_algorithm(day, month, year, false))
}

pub fn transpose_check(seed: u64) -> u64 {
    let mut x = seed;
    let mut block = [0u8; 16];
    for slot in block.iter_mut() {
        x = next(x);
        *slot = (x >> 33) as u8;
    }
    transpose_block(&mut block);
    let mut total = 0u64;
    for b in block.iter() {
        total = total.wrapping_mul(31).wrapping_add(*b as u64);
    }
    total
}
