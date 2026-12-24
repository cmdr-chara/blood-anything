
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricLengthUnit {
    Meter,
    Kilometer,
    Megameter,
    Gigameter,
    Terameter,
    Petameter,
    Exameter,
    Zettameter,
    Yottameter,
}

impl MetricLengthUnit {
    pub fn exponent(&self) -> i32 {
        match self {
            MetricLengthUnit::Meter => 0,
            MetricLengthUnit::Kilometer => 3,
            MetricLengthUnit::Megameter => 6,
            MetricLengthUnit::Gigameter => 9,
            MetricLengthUnit::Terameter => 12,
            MetricLengthUnit::Petameter => 15,
            MetricLengthUnit::Exameter => 18,
            MetricLengthUnit::Zettameter => 21,
            MetricLengthUnit::Yottameter => 24,
        }
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            MetricLengthUnit::Meter => "m",
            MetricLengthUnit::Kilometer => "km",
            MetricLengthUnit::Megameter => "Mm",
            MetricLengthUnit::Gigameter => "Gm",
            MetricLengthUnit::Terameter => "Tm",
            MetricLengthUnit::Petameter => "Pm",
            MetricLengthUnit::Exameter => "Em",
            MetricLengthUnit::Zettameter => "Zm",
            MetricLengthUnit::Yottameter => "Ym",
        }
    }
}

impl FromStr for MetricLengthUnit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let sanitized = s.to_lowercase().trim_end_matches('s').to_string();

        match sanitized.as_str() {
            "meter" | "metre" | "m" => Ok(MetricLengthUnit::Meter),
            "kilometer" | "kilometre" | "km" => Ok(MetricLengthUnit::Kilometer),
            "megameter" | "megametre" | "mm" => Ok(MetricLengthUnit::Megameter),
            "gigameter" | "gigametre" | "gm" => Ok(MetricLengthUnit::Gigameter),
            "terameter" | "terametre" | "tm" => Ok(MetricLengthUnit::Terameter),
            "petameter" | "petametre" | "pm" => Ok(MetricLengthUnit::Petameter),
            "exameter" | "exametre" | "em" => Ok(MetricLengthUnit::Exameter),
            "zettameter" | "zettametre" | "zm" => Ok(MetricLengthUnit::Zettameter),
            "yottameter" | "yottametre" | "ym" => Ok(MetricLengthUnit::Yottameter),
            _ => Err(format!(
                "Invalid unit: '{s}'. Valid units are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
            )),
        }
    }
}

impl fmt::Display for MetricLengthUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.symbol())
    }
}

pub fn convert_metric_length(value: f64, from: MetricLengthUnit, to: MetricLengthUnit) -> f64 {
    let from_exp = from.exponent();
    let to_exp = to.exponent();
    let exponent = from_exp - to_exp;

    value * 10_f64.powi(exponent)
}

pub fn metric_length_conversion(value: f64, from_type: &str, to_type: &str) -> Result<f64, String> {
    let from_unit = MetricLengthUnit::from_str(from_type).map_err(|_| {
        format!(
            "Invalid 'from_type' value: '{from_type}'.\nConversion abbreviations are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
        )
    })?;

    let to_unit = MetricLengthUnit::from_str(to_type).map_err(|_| {
        format!(
            "Invalid 'to_type' value: '{to_type}'.\nConversion abbreviations are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
        )
    })?;

    Ok(convert_metric_length(value, from_unit, to_unit))
}


// ---- io error machinery probes (hand-shaped), seeds hit every path ----
use std::io::{self, ErrorKind};

pub enum MyError { Io(io::Error), Parse }

impl From<io::Error> for MyError {
    fn from(e: io::Error) -> Self {
        MyError::Io(e)
    }
}

fn io_fail(seed: u64) -> Result<u64, io::Error> {
    if seed % 3 == 0 {
        Ok(seed.wrapping_mul(7))
    } else {
        let kind = if seed % 2 == 0 { ErrorKind::InvalidData } else { ErrorKind::NotFound };
        Err(io::Error::new(kind, "inner msg"))
    }
}

pub fn observe_kind(seed: u64) -> u64 {
    match io_fail(seed) {
        Ok(v) => v.wrapping_add(1000),
        Err(e) => {
            let base = if e.kind() == ErrorKind::InvalidData {
                21u64
            } else if e.kind() == ErrorKind::NotFound {
                1
            } else {
                99
            };
            base.wrapping_mul(100).wrapping_add(e.to_string().len() as u64)
        }
    }
}

fn convert_chain(seed: u64) -> Result<u64, MyError> {
    let v = io_fail(seed)?;
    Ok(v + 1)
}

pub fn observe_conversion(seed: u64) -> u64 {
    match convert_chain(seed) {
        Ok(v) => v.wrapping_add(2000),
        Err(e) => match e {
            MyError::Io(ioe) => {
                (if ioe.kind() == ErrorKind::InvalidData { 21u64 } else { 1 })
                    .wrapping_mul(100)
                    .wrapping_add(ioe.to_string().len() as u64)
            }
            MyError::Parse => 555,
        },
    }
}

fn map_err_chain(seed: u64) -> Result<u64, io::Error> {
    io_fail(seed).map_err(|e| io::Error::new(e.kind(), "tail wrapped"))
}

pub fn observe_map_err(seed: u64) -> u64 {
    match map_err_chain(seed) {
        Ok(v) => v.wrapping_add(3000),
        Err(e) => {
            (if e.kind() == ErrorKind::InvalidData { 21u64 } else { 1 })
                .wrapping_mul(100)
                .wrapping_add(e.to_string().len() as u64)
        }
    }
}

pub fn observe_fromkind(seed: u64) -> u64 {
    let e: io::Error = ErrorKind::NotFound.into();
    let base = if e.kind() == ErrorKind::NotFound { 1u64 } else { 0 };
    base.wrapping_mul(100).wrapping_add(e.to_string().len() as u64).wrapping_add(seed % 2)
}

pub fn observe_into(seed: u64) -> u64 {
    let raw = io_fail(seed).err();
    let some = match raw {
        Some(e) => e,
        None => return seed.wrapping_add(4000),
    };
    let mine: MyError = some.into();
    match mine {
        MyError::Io(ioe) => {
            (if ioe.kind() == ErrorKind::InvalidData { 21u64 } else { 1 })
                .wrapping_mul(100)
                .wrapping_add(ioe.to_string().len() as u64)
        }
        MyError::Parse => 555,
    }
}

pub fn validate_strerr(seed: u64) -> Result<u64, &'static str> {
    if seed % 2 == 0 {
        Ok(seed)
    } else {
        Err("bad seed")
    }
}

fn propagate_inner(seed: u64) -> Result<u64, &'static str> {
    let v = validate_strerr(seed)?;
    Ok(v + 1)
}

pub fn propagate_strerr(seed: u64) -> u64 {
    match propagate_inner(seed) {
        Ok(v) => v,
        Err(e) => e.len() as u64,
    }
}

// ---- numeric wrappers for the verbatim metric chain ----
const ML_NAMES: [&str; 9] = ["m", "km", "Mm", "Gm", "Tm", "Pm", "Em", "Zm", "Ym"];

pub fn metric_wrapper(seed: u64) -> u64 {
    let from = ML_NAMES[(seed % 9) as usize];
    let to = ML_NAMES[((seed / 3) % 9) as usize];
    let value = (seed % 1000) as f64 + 0.5;
    match metric_length_conversion(value, from, to) {
        Ok(v) => v.to_bits() % 1000003,
        Err(e) => 1000003 + e.len() as u64,
    }
}

pub fn metric_err_wrapper(seed: u64) -> u64 {
    let from = if seed % 2 == 0 { "furlong" } else { "m" };
    let to = if seed % 3 == 0 { "league" } else { "km" };
    match metric_length_conversion(1.0, from, to) {
        Ok(v) => v.to_bits() % 1000003,
        Err(e) => 1000003 + e.len() as u64 + e.bytes().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64)) % 100000,
    }
}

// ---- from_str_radix probes (parse radix machinery) ----
pub fn hex_to_octal_like(hex_str: &str) -> Result<u64, &'static str> {
    let decimal = u64::from_str_radix(hex_str, 16).map_err(|_| "Conversion error")?;
    Ok(decimal + 1)
}

fn hextext(seed: u64) -> String {
    let mut s = String::new();
    let mut n = seed % 100000;
    if n == 0 {
        n = 1;
    }
    while n > 0 {
        let d = (n % 16) as u8;
        let c = if d < 10 { b'0' + d } else { b'a' + d - 10 };
        s.insert(0, c as char);
        n /= 16;
    }
    if seed % 3 == 0 {
        s.push('z');
    }
    s
}

pub fn radix_hex(seed: u64) -> u64 {
    let text = hextext(seed);
    match u64::from_str_radix(&text, 16).ok() {
        Some(v) => v.wrapping_add(1),
        None => 777000 + (seed % 100),
    }
}

pub fn radix_octal_signed(seed: u64) -> u64 {
    let mut text = String::new();
    if seed % 4 == 0 {
        text.push('-');
    }
    let mut n = (seed % 500) + 1;
    let mut digits = String::new();
    while n > 0 {
        digits.insert(0, (b'0' + (n % 8) as u8) as char);
        n /= 8;
    }
    text.push_str(&digits);
    match i32::from_str_radix(&text, 8).ok() {
        Some(v) => (v as i64 + 1000) as u64,
        None => 555000 + (seed % 50),
    }
}

pub fn radix_overflow(seed: u64) -> u64 {
    let inputs = ["ffffffffffffffff", "ffffffffffffffffffff", "8000000000000000", "7fffffffffffffff"];
    let text = inputs[(seed % 4) as usize];
    u64::from_str_radix(text, 16).ok().unwrap_or(424241).wrapping_add(1)
}

pub fn radix_badinput(seed: u64) -> u64 {
    let inputs = ["zz", "", "12z", "0x1f", "+1f", "-3"];
    let text = inputs[(seed % 6) as usize];
    let unsigned = u64::from_str_radix(text, 16).ok().unwrap_or(1000);
    let signed = i64::from_str_radix(text, 16).ok().map(|v| v as u64).unwrap_or(2000);
    unsigned.wrapping_add(signed)
}

pub fn radix_u8_wrapper(seed: u64) -> u64 {
    let inputs = ["ff", "100", "1f", "0", "+a"];
    let text = inputs[(seed % 5) as usize];
    u8::from_str_radix(text, 16).ok().map(|v| v as u64).unwrap_or(888)
}

pub fn radix_maperr_probe(seed: u64) -> u64 {
    let text = hextext(seed);
    match hex_to_octal_like(&text) {
        Ok(v) => v,
        Err(e) => 9000 + e.len() as u64,
    }
}

// ---- verbatim extractions: Rust/src/conversions/hexadecimal_to_octal.rs and
// octal_to_decimal.rs (pre-test sections, comments stripped) ----
pub fn hexadecimal_to_octal(hex_str: &str) -> Result<String, &'static str> {
    let hex_str = hex_str.trim();
    if hex_str.is_empty() {
        return Err("Empty string");
    }
    if !hex_str.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid hexadecimal string");
    }
    let decimal = u64::from_str_radix(hex_str, 16).map_err(|_| "Conversion error")?;
    if decimal == 0 {
        return Ok("0".to_string());
    }
    let mut num = decimal;
    let mut octal = String::new();
    while num > 0 {
        let remainder = num % 8;
        octal.push_str(&remainder.to_string());
        num /= 8;
    }
    Ok(octal.chars().rev().collect())
}
pub fn octal_to_decimal(octal_str: &str) -> Result<u64, &'static str> {
    let octal_str = octal_str.trim();
    if octal_str.is_empty() {
        return Err("Empty");
    }
    if !octal_str.chars().all(|c| ('0'..='7').contains(&c)) {
        return Err("Non-octal Value");
    }
    u64::from_str_radix(octal_str, 8).map_err(|_| "Conversion error")
}
fn octtext(seed: u64) -> String {
    let mut s = String::new();
    let mut n = seed % 5000 + 1;
    while n > 0 {
        s.insert(0, (b'0' + (n % 8) as u8) as char);
        n /= 8;
    }
    if seed % 4 == 0 {
        s.push('9');
    }
    s
}

pub fn hex_octal_verbatim(seed: u64) -> u64 {
    let text = hextext(seed);
    match hexadecimal_to_octal(&text) {
        Ok(v) => v.bytes().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64)),
        Err(e) => 5000 + e.len() as u64,
    }
}

pub fn oct_dec_verbatim(seed: u64) -> u64 {
    let text = octtext(seed);
    match octal_to_decimal(&text) {
        Ok(v) => v.wrapping_add(3),
        Err(e) => 6000 + e.len() as u64,
    }
}
