//! Rust-oracle proofs for path helpers built on filtered split fields.
use pz_lua_api::savefile::save_name;
use std::fmt::Write;
use std::path::Path;

// The module copy exposes grandparent_name and ModInfo's crate-private flags.
#[allow(dead_code)]
mod mods {
    include!("fs_mods.rs");

    pub(super) fn grandparent(input: &str) -> Option<String> {
        grandparent_name(input)
    }
}

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "\\u{24}")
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
            option_assert("grandparent_name", input, mods::grandparent(input))
        )
        .unwrap();
    }
    fs_tests.push_str("}\n\ntest \"mod info constructor path caller\" {\n");
    for (index, input) in [
        "/x/Contents/workshop/mod",
        "/x/cOnTeNtS/./workshop//mod",
        "/x/00000000000000000001/workshop/mod",
        "/x/18446744073709551615/workshop/mod",
        "/x/18446744073709551616/workshop/mod",
        "/x/plain/workshop/mod",
        "a",
    ]
    .into_iter()
    .enumerate()
    {
        let info = mods::ModInfo::new(input, "common".into(), "version".into());
        writeln!(
            fs_tests,
            "    let info{index} = mods__ModInfo_new({}, \"common\", \"version\")",
            q(input)
        )
        .unwrap();
        for (field, value) in [
            ("source", info.source),
            ("workshop_id", info.workshop_id),
            ("dir", info.dir),
            ("common_dir", info.common_dir),
            ("version_dir", info.version_dir),
            ("name", info.name),
            ("description", info.description),
            ("id", info.id),
        ] {
            writeln!(fs_tests, "    assert info{index}.{field} == {}", q(&value)).unwrap();
        }
        for (field, absent) in [
            ("require", info.require.is_none()),
            ("incompatible", info.incompatible.is_none()),
            ("load_after", info.load_after.is_none()),
            ("load_before", info.load_before.is_none()),
            ("url", info.url.is_none()),
            ("author", info.author.is_none()),
            ("mod_version", info.mod_version.is_none()),
            ("icon", info.icon.is_none()),
            ("category", info.category.is_none()),
            ("version_min", info.version_min.is_none()),
            ("version_max", info.version_max.is_none()),
            ("available", info.available.is_none()),
        ] {
            writeln!(
                fs_tests,
                "    assert info{index}.{field}.is_none() == {absent}"
            )
            .unwrap();
        }
        for (field, len) in [
            ("posters", info.posters.len()),
            ("packs", info.packs.len()),
            ("tile_defs", info.tile_defs.len()),
        ] {
            writeln!(fs_tests, "    assert info{index}.{field}.len() == {len}u64").unwrap();
        }
        writeln!(fs_tests, "    assert info{index}.read == {}", info.read).unwrap();
        writeln!(fs_tests, "    assert info{index}.valid == {}", info.valid).unwrap();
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
        "a/b/${mod}",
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
