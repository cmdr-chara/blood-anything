//! Rust-oracle proofs for the client spawn coordinate parser.
use std::fmt::Write;
use std::path::Path;

include!("parse_spawn_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let cases = [
        "1,2,3",
        " 1 , -2 , +3 ",
        "\u{2003}4\u{2003},5,6",
        "1,2",
        "1,2,3,4",
        "1,x,3",
        "",
        "2147483648,2,3",
        "-2147483648,2147483647,0",
    ];
    let mut tests =
        String::from("namespace ba_bin_pz_client__pz_client\ntest \"spawn coordinate parser\" {\n");
    for input in cases {
        match parse_spawn(input) {
            Some((x, y, z)) => writeln!(
                tests,
                "    assert match parse_spawn({}) {{ .Some(t) => t.0 == {}i32 && t.1 == {}i32 && t.2 == {}i32, .None => false }}",
                q(input),
                x,
                y,
                z
            )
            .unwrap(),
            None => writeln!(
                tests,
                "    assert match parse_spawn({}) {{ .Some(_) => false, .None => true }}",
                q(input)
            )
            .unwrap(),
        }
    }
    tests.push_str("}\n");
    std::fs::write(output.join("client_spawn_test.blood"), tests)
}
