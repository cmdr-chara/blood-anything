use std::borrow::Cow;
fn norm(k: u32) -> Cow<'static, str> {
    match k % 4 {
        0 => Cow::Borrowed("\u{2003}Straße \u{a0}"),
        1 => Cow::Owned("  aXb\u{85}".to_string()),
        2 => Cow::Borrowed(""),
        _ => Cow::Owned("a,b,ß".to_string()),
    }
}
fn h(s: &str) -> u32 {
    let mut n = 7u32;
    for &b in s.as_bytes() {
        n = n.wrapping_mul(31).wrapping_add(b as u32);
    }
    n
}
pub fn trim(k: u32) -> u32 {
    let c = norm(k);
    h(c.trim())
}
pub fn arg(k: u32) -> u32 {
    let c = norm(k);
    h(&c)
}
pub fn len(k: u32) -> u32 {
    let c = norm(k);
    c.len() as u32 + c.is_empty() as u32 * 100
}
pub fn cmp(k: u32) -> bool {
    norm(k) == "" || *"a,b,ß" == *norm(k)
}
pub fn bytes(k: u32) -> u32 {
    let c = norm(k);
    let mut n = 1u32;
    for &b in c.as_bytes() {
        n = n.wrapping_mul(3) ^ b as u32;
    }
    n
}
