//! Rust-oracle filesystem proofs for translator_credits_list.
use super::pz_bytes::check_items;
use super::pz_reads::input;
use pz_lua_api::bind_credits::translator_credits_list;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

enum Content {
    Missing,
    Bytes(&'static [u8]),
    Directory,
}

struct Case {
    name: &'static str,
    lang: &'static str,
    content: Content,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "missing",
            lang: "IT",
            content: Content::Missing,
        },
        Case {
            name: "unicode lines",
            lang: "DÉ🙂",
            content: Content::Bytes(
                b"{\"Translator\":\"Anna\\nB\xc3\xa9n \xf0\x9f\x99\x82\\n\\n\"}",
            ),
        },
        Case {
            name: "empty",
            lang: "EN",
            content: Content::Bytes(br#"{"Translator":""}"#),
        },
        Case {
            name: "lenient empty",
            lang: "FR",
            content: Content::Bytes(b"{ Translator: '' }"),
        },
        Case {
            name: "missing key",
            lang: "DE",
            content: Content::Bytes(br#"{"Other":1}"#),
        },
        Case {
            name: "number value",
            lang: "ES",
            content: Content::Bytes(br#"{"Translator":7}"#),
        },
        Case {
            name: "malformed",
            lang: "PL",
            content: Content::Bytes(b"{ bad"),
        },
        Case {
            name: "invalid utf8",
            lang: "RU",
            content: Content::Bytes(&[
                b'{', b'"', b'T', b'r', b'a', b'n', b's', b'l', b'a', b't', b'o', b'r', b'"', b':',
                b'"', 0xff, b'"', b'}',
            ]),
        },
        Case {
            name: "read error",
            lang: "JP",
            content: Content::Directory,
        },
    ]
}

fn credit_file(root: &Path, lang: &str) -> PathBuf {
    root.join("media/lua/shared/Translate")
        .join(lang)
        .join("Credits_Translator.json")
}

fn read_result(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => format!(".Ok({bytes:?})"),
        Err(error) => format!(
            ".Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})",
            error.kind(),
            error.to_string()
        ),
    }
}

fn result_body(
    case: usize,
    root: &Path,
    lang: &str,
    expected: &Result<Vec<String>, pz_lua_api::bind_credits::JavaError>,
) -> String {
    let call = format!("translator_credits_list({}, {lang:?})", input(root));
    let mut body = String::new();
    match expected {
        Ok(lines) => {
            writeln!(body, "    let lines{case} = match (try {call}) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}").unwrap();
            check_items(&mut body, &format!("lines{case}"), lines);
        }
        Err(error) => {
            writeln!(body, "    let err{case} = match (try {call}) {{ .Ok(_) => {{ assert false }}, .Err(e) => e.value }}").unwrap();
            writeln!(body, "    assert err{case}.class == {:?}", error.class).unwrap();
            writeln!(body, "    assert err{case}.message == {:?}", error.message).unwrap();
        }
    }
    body
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_lua_api\n");
    for (case_index, case) in cases().into_iter().enumerate() {
        // Keep the temporary filesystem isolated and emit reproducible paths.
        let game_dir = Path::new("game");
        let root = output.join(format!("credits-{case_index}-{}", std::process::id()));
        fs::create_dir(&root)?;
        let expected_path = credit_file(game_dir, case.lang);
        let file = credit_file(&root, case.lang);
        match &case.content {
            Content::Missing => {
                fs::create_dir_all(file.parent().unwrap())?;
            }
            Content::Bytes(bytes) => {
                fs::create_dir_all(file.parent().unwrap())?;
                fs::write(&file, bytes)?;
            }
            Content::Directory => {
                fs::create_dir_all(&file)?;
            }
        }
        let expected = translator_credits_list(&root, case.lang);
        let exists = file.exists();
        let reads = if exists { 1 } else { 0 };
        let operations = 1 + reads;
        let service = format!("CreditOps{case_index}");
        let layer = format!("CreditFs{case_index}");
        writeln!(tests, "service {service} {{ fn total() -> u64; }}").unwrap();
        writeln!(
            tests,
            "layer {layer}: BaFileRead, BaPathMetadata, {service} {{"
        )
        .unwrap();
        tests.push_str("    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)\n");
        tests.push_str("    fn total() -> u64 { seen.load(std.sync.Ordering.Acquire) }\n");
        tests.push_str("    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError> {\n");
        if reads == 0 {
            tests.push_str("        assert false\n");
        } else {
            tests.push_str(
                "        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 1u64\n",
            );
            let mut checks = String::new();
            check_items(
                &mut checks,
                "path",
                expected_path.as_os_str().as_encoded_bytes(),
            );
            tests.push_str(&checks);
            writeln!(tests, "        {}", read_result(&file)).unwrap();
        }
        tests.push_str("    }\n");
        tests.push_str(
            "    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError> { assert false }\n",
        );
        tests.push_str("    fn exists(path: [u8]) -> bool {\n");
        tests.push_str("        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 0u64\n");
        let mut checks = String::new();
        check_items(
            &mut checks,
            "path",
            expected_path.as_os_str().as_encoded_bytes(),
        );
        tests.push_str(&checks);
        writeln!(tests, "        {exists}").unwrap();
        tests.push_str("    }\n");
        tests.push_str("    fn is_dir(path: [u8]) -> bool { assert false }\n");
        tests.push_str("    fn is_file(path: [u8]) -> bool { assert false }\n");
        tests.push_str("}\n");
        writeln!(tests, "test \"translator credits {}\" {{", case.name).unwrap();
        writeln!(tests, "    provide {{ {layer} }} {{").unwrap();
        tests.push_str(&result_body(case_index, game_dir, case.lang, &expected));
        writeln!(tests, "        assert {service}.total() == {operations}u64").unwrap();
        tests.push_str("    }\n}\n");
        fs::remove_dir_all(&root)?;
    }
    fs::write(output.join("translator_credits_test.blood"), tests)
}
