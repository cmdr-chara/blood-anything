#![feature(case_ignorable, titlecase)]
// Generates Unicode case tables using the pinned Rust toolchain's own std.
use std::fmt::Write as _;

fn main() {
    let mut up: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut lo: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut cased: Vec<u32> = Vec::new();
    let mut ignorable: Vec<u32> = Vec::new();
    for cp in 0u32..0x110000 {
        let Some(c) = char::from_u32(cp) else { continue };
        let u: Vec<u32> = c.to_uppercase().map(|x| x as u32).collect();
        if u != [cp] { up.push((cp, u)); }
        let l: Vec<u32> = c.to_lowercase().map(|x| x as u32).collect();
        if l != [cp] { lo.push((cp, l)); }
        if c.is_cased() { cased.push(cp); }
        if c.is_case_ignorable() { ignorable.push(cp); }
    }
    eprintln!("up {} lo {} cased {} ignorable {}", up.len(), lo.len(), cased.len(), ignorable.len());
    let mut s = String::new();
    for (cp, m) in &up {
        writeln!(s, "{:x}|{}", cp, m.iter().map(|c| format!("{:x}", c)).collect::<Vec<_>>().join(",")).unwrap();
    }
    std::fs::write("/tmp/up-table.txt", s).unwrap();
    let mut s = String::new();
    for (cp, m) in &lo {
        writeln!(s, "{:x}|{}", cp, m.iter().map(|c| format!("{:x}", c)).collect::<Vec<_>>().join(",")).unwrap();
    }
    std::fs::write("/tmp/lo-table.txt", s).unwrap();
    // compress cased/ignorable into ranges
    std::fs::write("/tmp/cased.txt", compress(&cased)).unwrap();
    std::fs::write("/tmp/ignorable.txt", compress(&ignorable)).unwrap();
}

fn compress(v: &[u32]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < v.len() {
        let start = v[i];
        let mut end = start;
        while i + 1 < v.len() && v[i + 1] == end + 1 { i += 1; end = v[i]; }
        writeln!(out, "{:x},{:x}", start, end).unwrap();
        i += 1;
    }
    out
}
