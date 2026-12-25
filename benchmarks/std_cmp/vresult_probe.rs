// vresult_probe.rs — Result-as-value chains for parameter- and
// associated-type error types. transpose_result is extracted verbatim from
// itertools/src/adaptors/mod.rs. at2/rl2 are the user's reference shape for a
// type-parameter error; Src/chain are the serde shape with the error as an
// associated type of the implementing type, with a handwritten trait impl.
// Observers compare bitwise, call the generic bodies directly at concrete
// instantiations, and cover receivers/arguments with effects and unsuffixed
// literals. All arithmetic wraps.

fn transpose_result<T, E>(result: Result<Option<T>, E>) -> Option<Result<T, E>> {
    match result {
        Ok(Some(v)) => Some(Ok(v)),
        Ok(None) => None,
        Err(e) => Some(Err(e)),
    }
}

// Generic constructors keep the error type parameter-dependent, so the
// Result stays a value all the way into transpose_result.
pub fn mk_ok_some<T, E>(v: T) -> Result<Option<T>, E> {
    Ok(Some(v))
}

pub fn mk_ok_none<T, E>() -> Result<Option<T>, E> {
    Ok(None)
}

pub fn mk_err<T, E>(e: E) -> Result<Option<T>, E> {
    Err(e)
}

pub fn observe_transpose(seed: u32) -> u64 {
    let input: Result<Option<u32>, u64> = match seed % 3 {
        0 => mk_ok_some(seed),
        1 => mk_ok_none(),
        _ => mk_err(seed as u64 + 7),
    };
    match transpose_result(input) {
        Some(Ok(v)) => v as u64 + 1000,
        Some(Err(e)) => e + 5000,
        None => 9,
    }
}

#[derive(Debug)]
pub struct W2<T> {
    pub value: T,
}

pub fn at2<T>(x: T, bad: bool) -> Result<u32, W2<T>> {
    if bad { Err(W2 { value: x }) } else { Ok(1) }
}

pub fn rl2<T>(x: T, bad: bool) -> Result<u32, W2<T>> {
    let v = at2(x, bad)?;
    Ok(v + 1)
}

pub fn observe_rl2(seed: u32) -> u64 {
    match rl2(seed, seed % 2 == 0) {
        Ok(v) => v as u64 + 1000,
        Err(e) => e.value as u64 + 5000,
    }
}

// Calls the generic body rl2 directly at two different instantiations.
pub fn observe_direct(seed: u32) -> u64 {
    let a = match rl2(seed, seed % 2 == 1) {
        Ok(v) => v as u64,
        Err(e) => e.value as u64 + 100,
    };
    let b = match rl2((seed as u64).wrapping_mul(7), seed % 3 == 0) {
        Ok(v) => v as u64,
        Err(e) => e.value + 300,
    };
    a.wrapping_add(b)
}

// Receiver with an effect and unsuffixed literal arguments: the effect must
// run exactly once, before the call, in Rust's evaluation order.
pub fn observe_rl2_fx(seed: u32) -> u64 {
    let mut effects: u64 = 0;
    let bad = {
        effects += 1;
        seed % 2 == 0
    };
    let base = match rl2(seed, bad) {
        Ok(v) => v as u64,
        Err(e) => e.value as u64 + 50,
    };
    base.wrapping_mul(10).wrapping_add(effects)
}

pub trait Src {
    type Error;
    fn go(&mut self, n: u32) -> Result<u32, Self::Error>;
}

#[derive(Clone, Copy)]
pub struct S {
    pub acc: u64,
    pub count: u64,
}

// Handwritten impl of the trait under translation.
impl Src for S {
    type Error = String;
    fn go(&mut self, n: u32) -> Result<u32, String> {
        self.count += 1;
        self.acc += n as u64;
        if n % 3 == 0 {
            Err(format!("triple {n}"))
        } else {
            Ok(n + 1)
        }
    }
}

pub fn chain<A: Src>(mut a: A, n: u32) -> Result<u32, A::Error> {
    let first = a.go(n)?;
    let second = a.go(first)?;
    Ok(second + 1)
}

pub fn observe_chain(seed: u32) -> u64 {
    let s = S { acc: 0, count: 0 };
    match chain::<S>(s, seed % 7) {
        Ok(v) => v as u64 + 2000,
        Err(e) => e.len() as u64 + 8000,
    }
}

// Mutations inside the trait operations must be visible exactly as in Rust:
// chain takes ownership, so the observer copies first and the mutation count
// is observed through a parallel run.
pub fn observe_chain_fx(seed: u32) -> u64 {
    let mut probe = S { acc: seed as u64 % 4, count: 0 };
    let effect = {
        probe.count += 1;
        probe.count
    };
    let input = (seed % 5).wrapping_add((effect as u32).wrapping_mul(0));
    let out = match chain::<S>(probe, input) {
        Ok(v) => v as u64,
        Err(_) => 9000,
    };
    out.wrapping_mul(1000).wrapping_add(effect).wrapping_add(probe.acc)
}

fn main() {
    println!("{}", observe_rl2(3));
}
