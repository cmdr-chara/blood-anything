// cow_probe.rs — variant-preserving Cow<str> machinery. Shapes mirror the
// serde_json usage: construct Borrowed/Owned, match on the variant,
// into_owned, deref-read, equality (which in Rust compares contents across
// variants), clone of both variants, From conversions. Observers compare
// bitwise; receivers/arguments appear with effects and unsuffixed literals.

use std::borrow::Cow;

pub fn mk_borrowed(s: &str) -> Cow<'_, str> {
    Cow::Borrowed(s)
}

pub fn mk_owned(s: String) -> Cow<'static, str> {
    Cow::Owned(s)
}

// match on the variant: the serde deserialize_any shape.
pub fn observe_variant(c: Cow<str>) -> u64 {
    match c {
        Cow::Borrowed(s) => s.len() as u64 + 100,
        Cow::Owned(s) => s.len() as u64 + 200,
    }
}

pub fn probe_match(seed: u32) -> u64 {
    let a = mk_borrowed("abcd");
    let b = mk_owned(format!("{}", seed % 100));
    if seed % 2 == 0 { observe_variant(a) } else { observe_variant(b) }
}

pub fn cow_is_borrowed(c: &Cow<str>) -> bool {
    matches!(c, Cow::Borrowed(_))
}

pub fn cow_is_owned(c: &Cow<str>) -> bool {
    matches!(c, Cow::Owned(_))
}

pub fn probe_is_borrowed(seed: u32) -> u64 {
    let c = if seed % 2 == 0 {
        Cow::Borrowed("xy")
    } else {
        Cow::Owned(String::from("xyz"))
    };
    let mut out = cow_is_borrowed(&c) as u64 * 10 + cow_is_owned(&c) as u64;
    out += c.len() as u64;
    out
}

// into_owned yields the payload regardless of variant.
pub fn probe_into_owned(seed: u32) -> u64 {
    let c = if seed % 3 == 0 {
        Cow::Borrowed("static text")
    } else {
        Cow::Owned(format!("{seed}"))
    };
    let owned: String = c.into_owned();
    owned.len() as u64 + owned.bytes().fold(0u64, |a, b| a + b as u64)
}

// deref reads: len/bytes through auto-deref, plus explicit double-deref.
pub fn probe_deref(seed: u32) -> u64 {
    let c = if seed % 2 == 0 {
        Cow::Borrowed("hello")
    } else {
        Cow::Owned(String::from("world!"))
    };
    let direct: &str = &*c;
    direct.len() as u64 + c.len() as u64 + u64::from(c.starts_with("h"))
}

// equality compares CONTENTS across variants: Borrowed("ab") == Owned("ab").
pub fn probe_eq(seed: u32) -> u64 {
    let borrowed: Cow<str> = Cow::Borrowed("same");
    let owned: Cow<str> = Cow::Owned(String::from("same"));
    let other: Cow<str> = Cow::Borrowed("different");
    let mut out = u64::from(borrowed == owned) * 100;
    out += u64::from(borrowed == other) * 10;
    out += u64::from(borrowed != other);
    out += seed as u64 % 2;
    out
}

// clone preserves the variant.
pub fn probe_clone(seed: u32) -> u64 {
    let b: Cow<str> = Cow::Borrowed("btext");
    let o: Cow<str> = Cow::Owned(String::from("otext"));
    let bc = b.clone();
    let oc = o.clone();
    let mut out = u64::from(cow_is_borrowed(&bc)) * 1000;
    out += u64::from(cow_is_owned(&oc)) * 100;
    out += bc.len() as u64 * 10 + oc.len() as u64;
    out += seed as u64 % 2;
    out
}

// From conversions both ways.
pub fn probe_from(seed: u32) -> u64 {
    let a: Cow<str> = Cow::from("borrowed form");
    let b: Cow<str> = Cow::from(String::from("owned form"));
    let pick = seed % 2;
    let c = if pick == 0 { a } else { b };
    c.len() as u64 + u64::from(cow_is_borrowed(&c)) * 100
}

// receiver with an effect and unsuffixed literal sizes.
pub fn probe_fx(seed: u32) -> u64 {
    let mut log = 0u64;
    fn effectful(seed: u32, log: &mut u64) -> Cow<'static, str> {
        *log += 1;
        if seed % 2 == 0 { Cow::Borrowed("eff") } else { Cow::Owned(String::from("eff2")) }
    }
    let c = effectful(seed, &mut log);
    let l = c.len() as u64;
    log * 1000 + l * 10 + u64::from(cow_is_borrowed(&c))
}
