//! Rust-oracle proofs for pinned pz-text `replace_digit_escapes`.
//!
//! Run `pz_digit_escapes.sh` first, include this file as
//! `mod pz_digit_escapes;`, then invoke
//! `pz_digit_escapes::generate(output)?`.

#[path = "digit_escapes_extracted.rs"]
mod digit_escapes_extracted;

use digit_escapes_extracted::replace_digit_escapes_oracle;
use std::fmt::Write;
use std::path::Path;

fn blood_string(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '$' => out.push_str("\\u{24}"),
            _ => out.push(c),
        }
    }
    format!("\"{out}\"")
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let cases = [
        "",
        "plain text",
        "%1 %%a %%",
        "%%12 %%%%1",
        "%%%%1",
        "%%%1",
        "%%",
        "%%1",
        "%%0 %%123x",
        "%%123456789012345 end",
        "é%%12λ",
        "🙂%%42é",
        "%%١٢3",
        "%%１２3",
        "x\n%%12\r\ny",
        "%%00123%%456",
        "%a%%b%%9",
    ];
    let mut test = String::from("namespace ba_pz_text\ntest \"digit escapes\" {\n");
    for input in cases {
        writeln!(
            test,
            "    assert replace_digit_escapes({}) == {}",
            blood_string(input),
            blood_string(&replace_digit_escapes_oracle(input))
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("digit_escapes_test.blood"), test)
}
