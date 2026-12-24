// One-shot kind conversion, radix edge cases, err() payloads and From impls
// that differ only by reference.
use std::io::{self, ErrorKind};
fn bump(n: &mut u64, k: ErrorKind) -> ErrorKind {
    *n += 1;
    k
}
pub fn twice_into(a: u64) -> u64 {
    let mut n = 0u64;
    let e: io::Error = bump(&mut n, ErrorKind::TimedOut).into();
    n * 100 + e.to_string().len() as u64 + a % 3
}
pub fn kind_match(a: u8) -> u8 {
    let k = if a % 3 == 0 {
        ErrorKind::NotFound
    } else if a % 3 == 1 {
        ErrorKind::Other
    } else {
        ErrorKind::UnexpectedEof
    };
    match k {
        ErrorKind::NotFound => 1,
        ErrorKind::Other => 2,
        _ => 3,
    }
}
#[derive(Clone, Copy)]
pub struct A(pub u32);
pub struct B(pub u32);
impl From<A> for B {
    fn from(a: A) -> B {
        B(a.0.wrapping_add(1))
    }
}
impl From<&A> for B {
    fn from(a: &A) -> B {
        B(a.0.wrapping_add(1000))
    }
}
pub fn into_ref(x: u32) -> u32 {
    let a = A(x);
    let b: B = (&a).into();
    let c: B = a.into();
    b.0.wrapping_mul(7).wrapping_add(c.0)
}
fn odd(x: u32) -> Result<u32, u32> {
    if x % 2 == 0 { Ok(x) } else { Err(x) }
}
pub fn me_block(x: u32) -> Result<u32, String> {
    let mut n = 0u32;
    let v = odd(x).map_err(|e| {
        n += 1;
        let t = e / 2;
        format!("{}-{}", t, n)
    })?;
    Ok(v.wrapping_add(n))
}
pub fn me_panic(x: u32) -> Result<u32, u32> {
    odd(x).map_err(|e| {
        let z = e % 2;
        10 / z
    })
}
pub fn me_cap(x: u32) -> Result<u32, u32> {
    let k = x / 3;
    let v = odd(x).map_err(|e| e / 2 + k)?;
    Ok(v / 2)
}
pub fn rad(x: u32) -> Option<u8> {
    let t = [
        "ff", "-1", "+7f", "", "+", "100", "0", "Zz", "z", "é1", "1_0",
    ][(x % 11) as usize];
    u8::from_str_radix(t, 2 + (x / 11) % 35).ok()
}
pub fn rads(x: u32) -> i8 {
    let t = [
        "7f", "-80", "-81", "80", "-", "+0", "-0", "12", "zz", "-1", "aA",
    ][(x % 11) as usize];
    i8::from_str_radix(t, 2 + (x / 11) % 35).unwrap_or(-5)
}
pub fn errm(x: u32) -> u32 {
    match odd(x).err() {
        Some(e) => e / 2,
        None => 7,
    }
}
pub fn unw(x: u32) -> u32 {
    odd(x).err().unwrap_or(9)
}
fn sfail(x: u32) -> Result<u32, String> {
    if x % 2 == 0 {
        Ok(x)
    } else {
        Err(format!("e{}", x))
    }
}
pub fn serr(x: u32) -> Option<String> {
    sfail(x).err()
}
pub fn serrl(x: u32) -> usize {
    let r = sfail(x).err();
    match r {
        Some(s) => s.len(),
        None => 0,
    }
}
pub struct Ee {
    pub m: String,
    pub n: u32,
}
impl From<String> for Ee {
    fn from(m: String) -> Ee {
        let n = m.len() as u32;
        Ee { m, n }
    }
}
fn conv(x: u32) -> Result<u32, Ee> {
    let v = sfail(x)?;
    Ok(v / 2)
}
pub fn convo(x: u32) -> String {
    match conv(x) {
        Ok(v) => format!("ok{}", v),
        Err(e) => format!("{}:{}", e.m, e.n),
    }
}
pub fn moved(x: u32) -> String {
    let s = format!("q{}", x);
    let e: Ee = s.into();
    e.m
}
pub fn tailf(x: u32) -> Result<u32, String> {
    sfail(x).map_err(|e| e + "!")
}
fn wrapio(x: u32) -> io::Error {
    io::Error::new(
        if x % 2 == 0 {
            ErrorKind::NotFound
        } else {
            ErrorKind::Other
        },
        format!("m{}", x),
    )
}
pub fn iotxt(x: u32) -> String {
    wrapio(x).to_string()
}
pub fn iok(x: u32) -> bool {
    wrapio(x).kind() == ErrorKind::NotFound
}
pub fn effrad(x: u32) -> u32 {
    let mut n = 0u32;
    let v = u32::from_str_radix(
        {
            n += 1;
            "12"
        },
        {
            n *= 3;
            n + 2 + x % 30
        },
    )
    .unwrap_or(1);
    v.wrapping_add(n)
}
fn h(s: &str) -> u64 {
    let mut a = 7u64;
    for b in s.bytes() {
        a = a.wrapping_mul(31).wrapping_add(b as u64);
    }
    a
}
pub fn w1(x: u32) -> u64 {
    match me_block(x) {
        Ok(v) => v as u64,
        Err(e) => h(&e),
    }
}
pub fn w2(x: u32) -> u64 {
    match me_panic(x) {
        Ok(v) => v as u64,
        Err(e) => 1000 + e as u64,
    }
}
pub fn w3(x: u32) -> u64 {
    match me_cap(x) {
        Ok(v) => v as u64,
        Err(e) => 5_000_000_000 + e as u64,
    }
}
pub fn w4(x: u32) -> u64 {
    match rad(x) {
        Some(v) => v as u64,
        None => 999,
    }
}
pub fn w5(x: u32) -> u64 {
    match serr(x) {
        Some(v) => h(&v),
        None => 999,
    }
}
pub fn w6(x: u32) -> u64 {
    h(&convo(x))
}
pub fn w7(x: u32) -> u64 {
    h(&moved(x))
}
pub fn w8(x: u32) -> u64 {
    match tailf(x) {
        Ok(v) => v as u64,
        Err(e) => h(&e),
    }
}
pub fn w9(x: u32) -> u64 {
    h(&iotxt(x)) + iok(x) as u64
}
pub fn w10(x: u32) -> u64 {
    serrl(x) as u64
}

// A program's own `std::io` module must keep its own types.
pub mod shadow {
    pub mod std {
        pub mod io {
            #[derive(Clone, Copy, PartialEq)]
            pub enum ErrorKind {
                NotFound,
                Mine,
            }
            pub struct Error {
                pub code: u32,
            }
            impl Error {
                pub fn new(kind: ErrorKind, code: u32) -> Error {
                    Error {
                        code: if kind == ErrorKind::Mine { code / 2 } else { 3 },
                    }
                }
                pub fn kind(&self) -> u32 {
                    self.code % 7
                }
            }
        }
    }
}

pub fn shadowed(x: u32) -> u32 {
    use shadow::std::io::{Error, ErrorKind};
    let kind = if x % 2 == 0 {
        ErrorKind::Mine
    } else {
        ErrorKind::NotFound
    };
    Error::new(kind, x).kind()
}
