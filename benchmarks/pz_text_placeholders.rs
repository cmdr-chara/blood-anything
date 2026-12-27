//! Rust-oracle proofs for the extracted placeholder scanner.
use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;

include!("placeholders_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let cases = [
        "",
        "abc",
        "%1 of %2, 5%% %x %",
        "%é + %🙂 + %% + %1 + %1",
        "%%%x",
    ];
    let mut tests = String::from("namespace ba_pz_text\n");
    for (case, input) in cases.into_iter().enumerate() {
        let expected: HashSet<String> = extract_placeholders(input);
        writeln!(tests, "test \"placeholder extraction {case}\" {{").unwrap();
        writeln!(tests, "    let out = extract_placeholders({})", q(input)).unwrap();
        writeln!(tests, "    assert out.len() == {}u64", expected.len()).unwrap();
        let mut sorted: Vec<_> = expected.iter().collect();
        sorted.sort_unstable();
        for value in sorted {
            writeln!(tests, "    assert out.contains({})", q(value)).unwrap();
        }
        for absent in ["", "%0", "%absent", "é"] {
            if !expected.contains(absent) {
                writeln!(tests, "    assert out.contains({absent:?}) == false").unwrap();
            }
        }
        tests.push_str("}\n");
    }
    std::fs::write(output.join("text_placeholders_test.blood"), tests)
}
