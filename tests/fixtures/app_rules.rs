use std::io::{self, BufReader, Read, Write};
use std::num::ParseIntError;

#[derive(Debug, Clone, PartialEq)]
pub enum Bad {
    Empty,
    Lone,
    Sign(char),
    Num(ParseIntError),
    Text(String),
}

fn small(n: &str) -> Result<i8, Bad> {
    let v = n.parse::<i8>().map_err(Bad::Num)?;
    Ok(v)
}

fn byte(n: &str) -> Result<u8, Bad> {
    let v = n.parse::<u8>().map_err(|e| if n.is_empty() { Bad::Text(n.to_owned()) } else { Bad::Num(e) })?;
    Ok(v)
}

fn long(n: &str) -> Result<i64, Bad> {
    let v = n.parse::<i64>().map_err(Bad::Num)?;
    Ok(v)
}

fn unsigned(n: &str) -> Result<u64, Bad> {
    let v = n.parse::<u64>().map_err(Bad::Num)?;
    Ok(v)
}

fn hex(n: &str) -> Option<Result<i64, Bad>> {
    n.strip_prefix("0x").map(|num| {
        let mut chars = num.chars();
        match chars.next() {
            Some(c @ '+') | Some(c @ '-') => {
                return if chars.next().is_none() { Err(Bad::Lone) } else { Err(Bad::Sign(c)) }
            }
            _ => (),
        }
        i64::from_str_radix(num, 16).map_err(Bad::Num)
    })
}

fn sign(n: &str) -> Result<(&str, bool), Bad> {
    let mut chars = n.chars();
    let first = chars.next();
    let rest = || if chars.clone().next().is_none() { Err(Bad::Lone) } else { Ok(chars.as_str()) };
    match first {
        Some('+') => Ok((rest()?, false)),
        Some('-') => Ok((rest()?, true)),
        None => Err(Bad::Empty),
        _ => Ok((n, false)),
    }
}

fn doubled(n: &str) -> Result<i64, Bad> {
    let (n, negative) = sign(n)?;
    let finish = |value: i64| Ok(if negative { value.wrapping_neg() } else { value });
    if let Some(number) = hex(n) {
        return number.map(finish)?;
    }
    long(n)?.checked_mul(2).ok_or(Bad::Lone).and_then(finish)
}

pub fn small_text(n: &str) -> String {
    match small(n) { Ok(v) => format!("{v} {}", v.is_negative()), Err(e) => format!("{e:?}") }
}
pub fn byte_text(n: &str) -> String {
    match byte(n) { Ok(v) => format!("{v}"), Err(e) => format!("{e:?}") }
}
pub fn long_text(n: &str) -> String {
    match long(n) { Ok(v) => format!("{v} {}", v.is_positive()), Err(e) => format!("{e:?}") }
}
pub fn unsigned_text(n: &str) -> String {
    match unsigned(n) { Ok(v) => format!("{v}"), Err(e) => format!("{e:?}") }
}
pub fn doubled_text(n: &str) -> String {
    match doubled(n) { Ok(v) => format!("{v}"), Err(e) => format!("{e:?}") }
}

pub struct Steps { pub data: Vec<u8>, pub at: usize, pub step: usize, pub fail: usize, pub calls: usize }
impl Read for Steps {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls == self.fail { return Err(io::Error::new(io::ErrorKind::InvalidData, "broken")); }
        let mut n = 0;
        while n < self.step && n < buf.len() && self.at < self.data.len() {
            buf[n] = self.data[self.at];
            self.at += 1;
            n += 1;
        }
        Ok(n)
    }
}

// Fills a block with as many reads as it takes, then folds it.
pub fn blocks<R: Read>(reader: R, size: usize) -> io::Result<u64> {
    let mut reader = BufReader::new(reader);
    let mut block = vec![0u8; size];
    let mut hash = 7u64;
    loop {
        let mut have = 0;
        while have < size {
            let n = reader.read(&mut block[have..])?;
            if n == 0 { break; }
            have += n;
        }
        if have == 0 { return Ok(hash); }
        for i in 0..have { hash = hash.wrapping_mul(31).wrapping_add(block[i] as u64); }
        hash = hash.wrapping_mul(17);
    }
}

pub struct Sink { pub bytes: Vec<u8> }
impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut n = 0;
        while n < data.len() { self.bytes.push(data[n]); n += 1; }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

pub fn columns<W: Write>(w: &mut W, text: &str) -> io::Result<()> {
    write!(w, "[{0:9}|{0:<4}|{0:>7}|{0:^6}]", text)
}

pub struct Form<W: Write> { pub out: W, pub width: u64, pub loud: bool }
impl<W: Write> Form<W> {
    pub fn width(&mut self, width: u64) -> &mut Self {
        self.width = width;
        self
    }
}
pub fn set_width<W: Write>(form: &mut Form<W>, width: u64) -> u64 {
    form.width(width);
    form.width + form.loud as u64
}

fn raised(n: &str) -> Result<(), Bad> {
    match small(n) { Ok(_) => Ok(()), Err(e) => Err(e)? }
}
pub fn raised_text(n: &str) -> String {
    match raised(n) { Ok(()) => "ok".to_owned(), Err(e) => format!("{e:?}") }
}
