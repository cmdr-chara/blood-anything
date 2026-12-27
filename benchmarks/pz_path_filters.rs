//! Rust-oracle proofs for path helpers built on filtered split fields.
use std::fmt::Write;
use std::path::Path;

use pz_fs::ModInfo;
use pz_lua_api::savefile::save_name;

include!("grandparent_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

fn debug_flag(debug: &str, field: &str) -> bool {
    let needle = format!(", {field}: ");
    let at = debug
        .rfind(&needle)
        .unwrap_or_else(|| panic!("missing {field} in {debug}"));
    let rest = &debug[at + needle.len()..];
    if rest.starts_with("true") {
        true
    } else if rest.starts_with("false") {
        false
    } else {
        panic!("non-boolean {field} in {debug}")
    }
}

fn debug_option_bool_is_none(debug: &str, field: &str) -> bool {
    let needle = format!(", {field}: ");
    let at = debug
        .rfind(&needle)
        .unwrap_or_else(|| panic!("missing {field} in {debug}"));
    let rest = &debug[at + needle.len()..];
    if rest.starts_with("None") {
        true
    } else if rest.starts_with("Some(") {
        false
    } else {
        panic!("non-option {field} in {debug}")
    }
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

fn mod_info_assert(input: &str, info: &ModInfo) -> String {
    let debug = format!("{info:?}");
    let available_is_none = debug_option_bool_is_none(&debug, "available");
    let read = debug_flag(&debug, "read");
    let valid = debug_flag(&debug, "valid");
    let checks = [
        format!("info.dir == {}", q(&info.dir)),
        format!("info.common_dir == {}", q(&info.common_dir)),
        format!("info.version_dir == {}", q(&info.version_dir)),
        format!("info.posters.len() == {}", info.posters.len()),
        format!("info.require.is_none() == {}", info.require.is_none()),
        format!(
            "info.incompatible.is_none() == {}",
            info.incompatible.is_none()
        ),
        format!("info.load_after.is_none() == {}", info.load_after.is_none()),
        format!(
            "info.load_before.is_none() == {}",
            info.load_before.is_none()
        ),
        format!("info.name == {}", q(&info.name)),
        format!("info.description == {}", q(&info.description)),
        format!("info.id == {}", q(&info.id)),
        format!("info.url.is_none() == {}", info.url.is_none()),
        format!("info.author.is_none() == {}", info.author.is_none()),
        format!(
            "info.mod_version.is_none() == {}",
            info.mod_version.is_none()
        ),
        format!("info.icon.is_none() == {}", info.icon.is_none()),
        format!("info.category.is_none() == {}", info.category.is_none()),
        format!("info.workshop_id == {}", q(&info.workshop_id)),
        format!("info.source == {}", q(&info.source)),
        format!(
            "info.version_min.is_none() == {}",
            info.version_min.is_none()
        ),
        format!(
            "info.version_max.is_none() == {}",
            info.version_max.is_none()
        ),
        format!("info.packs.len() == {}", info.packs.len()),
        format!("info.tile_defs.len() == {}", info.tile_defs.len()),
        format!("info.available.is_none() == {available_is_none}"),
        format!("info.read == {read}"),
        format!("info.valid == {valid}"),
    ];
    format!(
        "    assert match mods__ModInfo_new({}, {}, {}) {{ info => {} }}",
        q(input),
        q(&info.common_dir),
        q(&info.version_dir),
        checks.join(" && ")
    )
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
        writeln!(fs_tests, "{}", mod_info_assert(input, &info)).unwrap();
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
