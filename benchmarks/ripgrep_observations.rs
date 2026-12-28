// Append to crates/ignore/src/dir.rs in a scratch checkout for access to hidden().
#[test]
fn compare_matches() {
    use crate::Match;
    use std::{fmt::Write, fs};

    let mut out = String::from("namespace ba_ignore\n");
    for (name, value, constructor) in [
        ("absent", Match::None, ".None"),
        (
            "ignored",
            Match::Ignore(IgnoreMatch::hidden()),
            ".Ignore { field0: item }",
        ),
        (
            "allowed",
            Match::Whitelist(IgnoreMatch::hidden()),
            ".Whitelist { field0: item }",
        ),
    ] {
        writeln!(out, "test \"{name}\" {{").unwrap();
        if !value.is_none() {
            out.push_str("    let item = IgnoreMatch { field0: .Hidden }\n");
        }
        writeln!(out, "    let m: Match<IgnoreMatch> = {constructor}").unwrap();
        for (method, expected) in [
            ("is_none", value.is_none()),
            ("is_ignore", value.is_ignore()),
            ("is_whitelist", value.is_whitelist()),
        ] {
            writeln!(
                out,
                "    assert Match_T__{method}<IgnoreMatch>(m) == {expected}"
            )
            .unwrap();
        }
        let expected = value.is_ignore();
        writeln!(
            out,
            "    assert Match_T__is_ignore__dir__IgnoreMatch____(m) == {expected}"
        )
        .unwrap();
        out.push_str("}\n");
    }
    fs::write(std::env::var("BA_OBSERVATIONS").unwrap(), out).unwrap();
}
