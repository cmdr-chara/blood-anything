//! Rust-oracle proofs for path helpers built on filtered split fields.
use std::fmt::Write;
use std::path::Path;

include!("path_filters_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

fn option_assert(function: &str, input: &str, expected: Option<String>) -> String {
    match expected {
        Some(value) => format!(
            "    assert match {function}({}) {{ .Some(v) => v == {}, .None => false }}",
            q(input),
            q(&value)
        ),
        None => format!(
            "    assert match {function}({}) {{ .Some(_) => false, .None => true }}",
            q(input)
        ),
    }
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let grandparent_cases = [
        "mods/user/mod",
        "/a/b/c",
        "a/b",
        "a",
        "",
        "./a/./b/c",
        "a//b/c",
        "../x/y",
        "../..",
        "mods/猫/mod",
    ];
    let mut fs_tests =
        String::from("namespace ba_pz_fs\ntest \"grandparent filtered path parts\" {\n");
    for input in grandparent_cases {
        writeln!(
            fs_tests,
            "{}",
            option_assert("grandparent_name", input, grandparent_name(input))
        )
        .unwrap();
    }
    fs_tests.push_str("}\n\ntest \"mod info constructor path caller\" {\n");
    for input in [
        "/x/Contents/workshop/mod",
        "/x/00000000000000000001/workshop/mod",
        "/x/18446744073709551615/workshop/mod",
        "/x/18446744073709551616/workshop/mod",
        "/x/plain/workshop/mod",
        "a",
    ] {
        let info = ModInfo::new(input, "common".into(), "version".into());
        writeln!(
            fs_tests,
            "    assert match mods__ModInfo_new({}, \"common\", \"version\") {{ info => info.source == {} && info.workshop_id == {} && info.dir == {} && info.common_dir == \"common\" && info.version_dir == \"version\" && info.name == \"Unnamed Mod\" && info.id == \"undefined_id\" && info.read == false && info.valid == false }}",
            q(input),
            q(&info.source),
            q(&info.workshop_id),
            q(&info.dir)
        )
        .unwrap();
    }
    fs_tests.push_str("}\n");
    std::fs::write(output.join("path_filters_test.blood"), fs_tests)?;

    let save_cases = [
        "a/b/c",
        "a/b",
        "a",
        "",
        "/a//b/",
        "./a/./b",
        "a/猫/世界",
        "../x/y",
    ];
    let mut save_tests =
        String::from("namespace ba_pz_lua_api\ntest \"save name filtered path parts\" {\n");
    for input in save_cases {
        writeln!(
            save_tests,
            "    assert save_name({}) == {}",
            q(input),
            q(&save_name(input))
        )
        .unwrap();
    }
    save_tests.push_str("}\n");
    std::fs::write(output.join("save_name_test.blood"), save_tests)
}
