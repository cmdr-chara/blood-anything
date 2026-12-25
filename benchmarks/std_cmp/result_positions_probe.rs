// Every position a Result can take besides leaving the function.
fn chk(x: u32) -> Result<u32, u32> {
    if x % 3 == 0 { Err(x) } else { Ok(x) }
}
fn t1(x: u32) -> Result<u32, u32> {
    let r: Result<u32, u32> = Err(3);
    let k = match r {
        Ok(v) => v,
        Err(e) => e + 10,
    };
    Ok(k + x)
}
pub fn p1(x: u32) -> u32 {
    match t1(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t2(x: u32) -> Result<u32, u32> {
    let mut r = chk(x);
    if x > 50 {
        r = Err(4);
    }
    let k = match r {
        Ok(v) => v,
        Err(e) => e + 10,
    };
    Ok(k)
}
pub fn p2(x: u32) -> u32 {
    match t2(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t3(x: u32) -> Result<u32, u32> {
    let r = if x > 50 { chk(x) } else { Err(8) };
    let k = match r {
        Ok(v) => v,
        Err(e) => e + 10,
    };
    Ok(k)
}
pub fn p3(x: u32) -> u32 {
    match t3(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t4(x: u32) -> Result<u32, u32> {
    let r = match x % 4 {
        0 => Err(8),
        1 => Ok(2),
        _ => chk(x),
    };
    match r {
        Ok(v) => Ok(v),
        Err(e) => Ok(e + 10),
    }
}
pub fn p4(x: u32) -> u32 {
    match t4(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
struct S {
    r: Result<u32, u32>,
}
fn t5(x: u32) -> Result<u32, u32> {
    let s = S { r: chk(x) };
    match s.r {
        Ok(v) => Ok(v),
        Err(e) => Ok(e + 10),
    }
}
pub fn p5(x: u32) -> u32 {
    match t5(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn take(r: Result<u32, u32>) -> u32 {
    match r {
        Ok(v) => v,
        Err(e) => e + 10,
    }
}
fn t6(x: u32) -> Result<u32, u32> {
    Ok(take(chk(x)) + take(Err(5)) + take(Ok(1)))
}
pub fn p6(x: u32) -> u32 {
    match t6(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t7(x: u32) -> Result<u32, u32> {
    let v = vec![chk(x), Err(2), Ok(3)];
    let mut s = 0;
    for r in v {
        s += take(r);
    }
    Ok(s)
}
pub fn p7(x: u32) -> u32 {
    match t7(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t8(x: u32) -> Result<u32, u32> {
    let t = (chk(x), 4u32);
    let o = Some(chk(x + 1));
    let a = take(t.0);
    let b = match o {
        Some(r) => take(r),
        None => 0,
    };
    Ok(a + b + t.1)
}
pub fn p8(x: u32) -> u32 {
    match t8(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t9(x: u32) -> Result<u32, u32> {
    let r = {
        let y = x + 1;
        chk(y)
    };
    let z = r?;
    Ok(z * 2)
}
pub fn p9(x: u32) -> u32 {
    match t9(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t10(x: u32) -> Result<u32, u32> {
    let s = S { r: chk(x) };
    let v = s.r?;
    Ok(v + 1)
}
pub fn p10(x: u32) -> u32 {
    match t10(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t11(x: u32) -> Result<u32, u32> {
    let r = chk(x);
    if x % 2 == 0 {
        r
    } else {
        match r {
            Ok(v) => Err(v),
            Err(e) => Ok(e),
        }
    }
}
pub fn p11(x: u32) -> u32 {
    match t11(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t12(x: u32) -> Result<u32, u32> {
    let s = S { r: chk(x) };
    s.r
}
pub fn p12(x: u32) -> u32 {
    match t12(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
pub fn p13(x: u32) -> u32 {
    let mut r = Ok(1);
    for i in 0..x % 7 {
        r = if i == 4 { Err(9) } else { Ok(i) };
    }
    take(r)
}
fn t16(x: u32) -> Result<u32, String> {
    let r: Result<u32, u32> = Err(x);
    let q = chk(x);
    let k = take(r) + take(q);
    if k > 50 {
        return Err("big".to_string());
    }
    Ok(k)
}
pub fn p16(x: u32) -> u32 {
    match t16(x % 99) {
        Ok(v) => v,
        Err(e) => e.len() as u32 + 7000,
    }
}
fn log(x: u32, n: &mut u32) -> Result<u32, u32> {
    *n = *n * 7 + x;
    if x % 3 == 0 { Err(x) } else { Ok(x) }
}
fn first<T: Clone, E>(r: Result<Option<T>, E>, d: T) -> Result<T, E> {
    Ok(r?.unwrap_or(d))
}
fn mk(x: u32) -> Result<Option<u32>, u32> {
    if x % 3 == 0 {
        Err(x)
    } else if x % 3 == 1 {
        Ok(None)
    } else {
        Ok(Some(x))
    }
}
fn t21(x: u32) -> Result<u32, u32> {
    first(mk(x), 8)
}
pub fn p21(x: u32) -> u32 {
    match t21(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t22(x: u32) -> Result<u32, u32> {
    let _ = chk(x);
    let _k = chk(x + 1);
    Ok(x)
}
pub fn p22(x: u32) -> u32 {
    match t22(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn t23(x: u32) -> Result<u32, u32> {
    let mut n = 1;
    let r = log(log(x, &mut n)?, &mut n);
    let s = log(n % 50, &mut n);
    let a = r?;
    let b = s?;
    Ok(a * 1000 + b + n)
}
pub fn p23(x: u32) -> u32 {
    match t23(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
fn words(x: u32) -> Result<Vec<u32>, String> {
    if x % 4 == 0 {
        Err("no".to_string())
    } else {
        Ok(vec![x, x + 1])
    }
}
fn t24(x: u32) -> Result<Vec<u32>, String> {
    let r = words(x);
    if x % 5 == 0 {
        return r;
    }
    let mut v = r?;
    v.push(9);
    Ok(v)
}
pub fn p24(x: u32) -> u32 {
    match t24(x % 99) {
        Ok(v) => v.len() as u32 * 100 + v[0],
        Err(e) => e.len() as u32 + 7000,
    }
}
pub fn p25(x: u32) -> u32 {
    let r = words(x % 99);
    let k = r.clone();
    let a = match r {
        Ok(v) => v.len() as u32,
        Err(e) => e.len() as u32 + 50,
    };
    a * 100
        + match k {
            Ok(v) => v[1],
            Err(_) => 0,
        }
}
fn wide(x: u64) -> Result<u128, u8> {
    if x % 2 == 0 {
        Err(1)
    } else {
        Ok(x as u128 * u64::MAX as u128)
    }
}
fn t26(x: u64) -> Result<u64, u8> {
    let r = wide(x);
    let w = r?;
    Ok((w >> 64) as u64 ^ w as u64)
}
pub fn p26(x: u64) -> u64 {
    match t26(x) {
        Ok(v) => v,
        Err(e) => e as u64,
    }
}
fn nested(x: u32) -> Result<Result<u32, u32>, u32> {
    if x % 5 == 0 { Err(x) } else { Ok(chk(x)) }
}
pub fn p27(x: u32) -> u32 {
    match nested(x % 99) {
        Ok(i) => match i {
            Ok(v) => v,
            Err(e) => e + 100,
        },
        Err(e) => e + 7000,
    }
}
fn t28(x: u32) -> Result<(), u32> {
    let r = if x > 9 { Err(x) } else { Ok(()) };
    r?;
    if x == 3 {
        return Err(77);
    }
    Ok(())
}
pub fn p28(x: u32) -> u32 {
    match t28(x % 13) {
        Ok(()) => 1,
        Err(e) => e + 7000,
    }
}
fn t29(x: u32) -> Result<u32, u32> {
    let mut i = 0;
    loop {
        let r = chk(x + i);
        i += 1;
        match r {
            Ok(v) => {
                if v > 20 {
                    return Ok(v);
                }
            }
            Err(e) => {
                if e > 30 {
                    return Err(e);
                }
            }
        }
    }
}
pub fn p29(x: u32) -> u32 {
    match t29(x % 99) {
        Ok(v) => v,
        Err(e) => e + 7000,
    }
}
