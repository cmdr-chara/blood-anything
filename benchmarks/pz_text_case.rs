//! Rust-oracle proofs for case-insensitive text lookup and font blocks.
use pz_script_parser as script_parser;
use pz_script_parser::java::trim as java_trim;
use pz_text::text_manager::FontsFileFont;
use pz_text::translator::Languages;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

include!("text_case_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

fn option_assert(map: &str, key: &str, field: &str, value: Option<&str>, out: &mut String) {
    if let Some(value) = value {
        writeln!(
            out,
            "    assert match (try {map}.get({})) {{ .Ok(v) => match v.{field} {{ .Some(x) => x == {}, .None => false }}, .Err(_) => false }}",
            q(key),
            q(value),
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    assert match (try {map}.get({})) {{ .Ok(v) => match v.{field} {{ .Some(_) => false, .None => true }}, .Err(_) => false }}",
            q(key),
        )
        .unwrap();
    }
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_text\n");

    tests.push_str("test \"case insensitive direct comparison\" {\n");
    for (a, b) in [
        ("hello", "HELLO"),
        ("Éclair", "éclair"),
        ("🙂a", "🙂A"),
        ("abc", "abcd"),
        ("ß", "SS"),
        ("İ", "i"),
        ("Σ", "σ"),
        ("Σ", "ς"),
    ] {
        writeln!(
            tests,
            "    assert equals_ignore_case({}, {}) == {}",
            q(a),
            q(b),
            equals_ignore_case(a, b)
        )
        .unwrap();
    }
    tests.push_str("}\n");

    let languages = Languages::default();
    tests.push_str("test \"language lookup by case insensitive name\" {\n");
    tests.push_str("    let languages = translator__Languages_default()\n");
    for name in ["EN", "en", "eN", "english", "missing", "é🙂"] {
        writeln!(
            tests,
            "    assert translator__Languages_index_by_name((languages).clone(), {}) == {}",
            q(name),
            languages.index_by_name(name)
        )
        .unwrap();
        if let Some(language) = languages.by_name(name) {
            writeln!(
                tests,
                "    assert match translator__Languages_by_name((languages).clone(), {}) {{ .Some(v) => v.name == {} && v.text == {}, .None => false }}",
                q(name),
                q(&language.name),
                q(&language.text),
            )
            .unwrap();
        } else {
            writeln!(
                tests,
                "    assert match translator__Languages_by_name((languages).clone(), {}) {{ .Some(_) => false, .None => true }}",
                q(name),
            )
            .unwrap();
        }
    }
    tests.push_str("}\n");

    tests.push_str("service FontLogCount { fn count() -> u64; }\n");
    tests.push_str("layer FontLog: BaStderr, FontLogCount {\n");
    tests.push_str("    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)\n");
    tests.push_str("    fn count() -> u64 { seen.load(std.sync.Ordering.Acquire) }\n");
    tests.push_str(
        "    fn write(text: str) {\n        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)\n        if n == 0u64 { assert text == \"WARN: missing or empty value \\\"fnt\\\"\\n\" }\n    }\n",
    );
    tests.push_str("}\n");

    let font_cases = [
        (
            "VERSION = 1,font Small{    fnt = a.fnt,    img = a_0.png,}font Title{    fnt = t.fnt,    type = sdf,}",
            0,
        ),
        (
            "VERSION = 1,font Unicode🙂{ fnt = \"  é.fnt  \", img = \"  image🙂.png  \", type = \"  sdf  \",}",
            0,
        ),
        ("font X {fnt = x,}", 0),
        ("VERSION = 1,wrong X {fnt = x,}", 0),
        (
            "VERSION = 1,font Good{fnt = good.fnt,}wrong X {fnt = x,}",
            0,
        ),
        ("VERSION = 1,font MissingFnt{}", 1),
    ];
    for (case, (input, warnings)) in font_cases.into_iter().enumerate() {
        let mut fonts = HashMap::new();
        let result = fonts_from_string(input, &mut fonts);
        writeln!(tests, "test \"font block state {case}\" {{").unwrap();
        tests.push_str("    provide { FontLog } {\n");
        writeln!(
            tests,
            "        let fonts: Map<str, FontsFileFont> = Map.new()"
        )
        .unwrap();
        if let Err(error) = &result {
            writeln!(
                tests,
                "        assert match (try fonts_from_string({}, mut fonts)) {{ .Ok(_) => false, .Err(e) => e.value == {} }}",
                q(input),
                q(error),
            )
            .unwrap();
        } else {
            writeln!(
                tests,
                "        assert match (try fonts_from_string({}, mut fonts)) {{ .Ok(_) => true, .Err(_) => false }}",
                q(input),
            )
            .unwrap();
        }
        writeln!(tests, "        assert fonts.len() == {}u64", fonts.len()).unwrap();
        let mut keys: Vec<_> = fonts.keys().collect();
        keys.sort();
        for key in keys {
            let font = &fonts[key];
            writeln!(
                tests,
                "        assert match (try fonts.get({})) {{ .Ok(v) => v.id == {} && v.fnt == {}, .Err(_) => false }}",
                q(key),
                q(&font.id),
                q(&font.fnt),
            )
            .unwrap();
            let mut line = String::new();
            option_assert("fonts", key, "img", font.img.as_deref(), &mut line);
            tests.push_str(&line.replacen("    assert", "        assert", 1));
            let mut line = String::new();
            option_assert("fonts", key, "r#type", font.r#type.as_deref(), &mut line);
            tests.push_str(&line.replacen("    assert", "        assert", 1));
        }
        writeln!(
            tests,
            "        assert FontLogCount.count() == {}u64",
            warnings
        )
        .unwrap();
        tests.push_str("    }\n}\n");
    }
    std::fs::write(output.join("text_case_test.blood"), tests)
}
