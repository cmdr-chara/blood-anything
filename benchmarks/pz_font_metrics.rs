//! Rust-oracle proofs for pinned pz-text font and text measurement methods.
//!
//! Run `pz_font_metrics.sh` first, include this file as
//! `mod pz_font_metrics;`, then invoke `pz_font_metrics::generate(output)?`.
//! The generated expectations come from the pinned Rust implementation; the
//! two private probes are extracted into `font_metrics_extracted.rs` at
//! generation time.

#[path = "font_metrics_extracted.rs"]
mod font_metrics_extracted;

use font_metrics_extracted::{font_char_def, manager_measure_x16};
use pz_text::{AngelCodeFont, CharDef, TextManager, UIFont};
use std::fmt::Write;
use std::path::Path;

fn parsed_font(lines: &[&str]) -> AngelCodeFont {
    let mut source = String::from("info\ncommon\n");
    for line in lines {
        source.push_str(line);
        source.push('\n');
    }
    AngelCodeFont::parse(&source).expect("probe font parses")
}

fn small_font() -> AngelCodeFont {
    parsed_font(&[
        "char id=32 x=0 y=0 width=0 height=0 xoffset=0 yoffset=20 xadvance=4 page=0",
        "char id=65 x=1 y=2 width=8 height=10 xoffset=1 yoffset=3 xadvance=9 page=0",
        "char id=66 x=10 y=2 width=7 height=11 xoffset=0 yoffset=2 xadvance=8 page=0",
        "char id=86 x=20 y=2 width=9 height=10 xoffset=0 yoffset=3 xadvance=9 page=0",
        "char id=233 x=30 y=2 width=5 height=8 xoffset=0 yoffset=-1 xadvance=6 page=0",
        "char id=955 x=40 y=2 width=6 height=9 xoffset=0 yoffset=4 xadvance=7 page=0",
        "kerning first=65 second=66 amount=1",
        "kerning first=65 second=86 amount=-2",
    ])
}

fn medium_font() -> AngelCodeFont {
    parsed_font(&[
        "char id=32 x=0 y=0 width=0 height=0 xoffset=0 yoffset=24 xadvance=5 page=0",
        "char id=65 x=1 y=2 width=10 height=14 xoffset=1 yoffset=5 xadvance=11 page=0",
        "char id=66 x=10 y=2 width=9 height=13 xoffset=0 yoffset=4 xadvance=10 page=0",
        "char id=233 x=30 y=2 width=7 height=10 xoffset=0 yoffset=1 xadvance=8 page=0",
    ])
}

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

fn blood_u16s(text: &str) -> String {
    let units: Vec<String> = text.encode_utf16().map(|u| format!("{u}u16")).collect();
    format!("[{}]", units.join(", "))
}

fn blood_i16s(values: &[i16]) -> String {
    let parts: Vec<String> = values.iter().map(|v| format!("{v}i16")).collect();
    format!("[{}]", parts.join(", "))
}

fn blood_char_def(def: &CharDef) -> String {
    let kerning_second = match &def.kerning_second {
        Some(values) => format!(".Some({})", blood_i16s(values)),
        None => ".None".into(),
    };
    format!(
        "CharDef {{ id: {}i32, x: {}i16, y: {}i16, width: {}i16, height: {}i16, xoffset: {}i16, yoffset: {}i16, xadvance: {}i16, page: {}i16, kerning_second: {}, kerning_amount: {}, image: .None }}",
        def.id,
        def.x,
        def.y,
        def.width,
        def.height,
        def.xoffset,
        def.yoffset,
        def.xadvance,
        def.page,
        kerning_second,
        blood_i16s(&def.kerning_amount)
    )
}

fn emit_font(test: &mut String, name: &str, font: &AngelCodeFont) {
    let chars = format!("{name}_chars");
    writeln!(test, "    let {chars}: Vec<Option<CharDef>> = []").unwrap();
    writeln!(
        test,
        "    while {chars}.len() < {} {{ {chars}.push(Option<CharDef>.None) }}",
        font.chars.len()
    )
    .unwrap();
    for (index, def) in font.chars.iter().enumerate() {
        if let Some(def) = def {
            writeln!(
                test,
                "    {chars}[{index}] = Option<CharDef>.Some({})",
                blood_char_def(def)
            )
            .unwrap();
        }
    }
    writeln!(
        test,
        "    let {name} = AngelCodeFont {{ chars: {chars}, line_height: {}i32, font_image: .None, pages: Map.new(), image_sizes: Map.new(), fnt_file: .None, sdf: {} }}",
        font.line_height(),
        font.is_sdf()
    )
    .unwrap();
}

fn assert_i32(test: &mut String, call: String, expected: i32) {
    writeln!(test, "    assert {call} == {expected}i32").unwrap();
}

fn font_option(font: Option<UIFont>) -> String {
    match font {
        Some(font) => format!("Option<UIFont>.Some(UIFont.{font:?})"),
        None => "Option<UIFont>.None".into(),
    }
}

fn string_option(text: Option<&str>) -> String {
    match text {
        Some(text) => format!("Option<str>.Some({})", blood_string(text)),
        None => "Option<str>.None".into(),
    }
}

fn assert_char_def(test: &mut String, font_var: &str, expected: Option<&CharDef>, id: u16) {
    let call = format!("font__AngelCodeFont_char_def({font_var}.clone(), {id}u16)");
    if let Some(def) = expected {
        writeln!(
            test,
            "    assert match {call} {{ .Some(got) => (((got.id == {}i32) && (got.width == {}i16)) && (got.yoffset == {}i16)) && (got.xadvance == {}i16), .None => false }}",
            def.id, def.width, def.yoffset, def.xadvance
        )
        .unwrap();
    } else {
        writeln!(
            test,
            "    assert match {call} {{ .Some(_) => false, .None => true }}"
        )
        .unwrap();
    }
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let small = small_font();
    let medium = medium_font();
    assert_ne!(small.line_height(), medium.line_height());
    assert!(small.chars.len() > 955);

    let mut test = String::from("namespace ba_pz_text\ntest \"font and text metrics\" {\n");
    emit_font(&mut test, "small_font", &small);
    emit_font(&mut test, "medium_font", &medium);

    for text in ["AB", "AV", "éλ", "A🙂B", "AB\nA", "", "🙂"] {
        assert_i32(
            &mut test,
            format!(
                "font__AngelCodeFont_width(small_font.clone(), {})",
                blood_string(text)
            ),
            small.width(text),
        );
        assert_i32(
            &mut test,
            format!(
                "font__AngelCodeFont_height(small_font.clone(), {})",
                blood_string(text)
            ),
            small.height(text),
        );
    }

    for (text, start, end, xadvance) in [
        ("AB", 0, 1, false),
        ("AB", 0, 1, true),
        ("ABAVéλ", 1, 3, false),
        ("ABAVéλ", 2, 5, true),
        ("A🙂B", 0, 3, false),
        ("A\nB", 0, 2, false),
    ] {
        assert_i32(
            &mut test,
            format!(
                "font__AngelCodeFont_get_width(small_font.clone(), {}, {start}i32, {end}i32, {xadvance})",
                blood_u16s(text)
            ),
            small.get_width(&text.encode_utf16().collect::<Vec<_>>(), start, end, xadvance),
        );
    }

    for text in ["Aé", "Bλ", "A\nBé", "🙂", " ", "éλ"] {
        let units: Vec<u16> = text.encode_utf16().collect();
        for (actual, offset) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_i32(
                &mut test,
                format!(
                    "font__AngelCodeFont_get_height(small_font.clone(), {}, {actual}, {offset})",
                    blood_u16s(text)
                ),
                small.get_height(&units, actual, offset),
            );
        }
    }

    for id in [65, 955, 0xD83D, 60_000] {
        assert_char_def(&mut test, "small_font", font_char_def(&small, id), id);
    }

    test.push_str("    let manager = text_manager__TextManager_default()\n");
    test.push_str("    text_manager__TextManager_set_font(mut manager, UIFont.Small, small_font.clone())\n");
    test.push_str("    text_manager__TextManager_set_font(mut manager, UIFont.Medium, medium_font.clone())\n");

    let mut manager = TextManager::default();
    manager.set_font(UIFont::Small, small);
    manager.set_font(UIFont::Medium, medium);

    let font_cases = [None, Some(UIFont::Small), Some(UIFont::Medium), Some(UIFont::Large), Some(UIFont::Code)];
    let strings = ["AB", "éλ", "A🙂B", "AB\nA", ""];
    for font in font_cases {
        for text in strings {
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_measure_string_x(manager, {}, {})",
                    font_option(font),
                    string_option(Some(text))
                ),
                manager.measure_string_x(font, Some(text)),
            );
        }
        assert_i32(
            &mut test,
            format!(
                "text_manager__TextManager_measure_string_x(manager, {}, Option<str>.None)",
                font_option(font)
            ),
            manager.measure_string_x(font, None),
        );
    }

    for font in [None, Some(UIFont::Small), Some(UIFont::Medium), Some(UIFont::Large)] {
        for text in ["AB", "éλ", "A🙂B"] {
            let units: Vec<u16> = text.encode_utf16().collect();
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_measure_x16(manager, {}, {})",
                    font_option(font),
                    blood_u16s(text)
                ),
                manager_measure_x16(&manager, font, &units),
            );
        }
    }

    for (actual, offset) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_i32(
            &mut test,
            format!(
                "text_manager__TextManager_measure_string_y_ex(manager, Option<UIFont>.None, {}, {actual}, {offset})",
                string_option(Some("Aé"))
            ),
            manager.measure_string_y_ex(None, Some("Aé"), actual, offset),
        );
    }

    for font in [Some(UIFont::Small), Some(UIFont::Medium), Some(UIFont::Large)] {
        for text in ["Aé", "Bλ", "A\nBé", "🙂", ""] {
            for (actual, offset) in [(false, false), (true, false), (false, true), (true, true)] {
                assert_i32(
                    &mut test,
                    format!(
                        "text_manager__TextManager_measure_string_y_ex(manager, {}, {}, {actual}, {offset})",
                        font_option(font),
                        string_option(Some(text))
                    ),
                    manager.measure_string_y_ex(font, Some(text), actual, offset),
                );
            }
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_measure_string_y(manager, {}, {})",
                    font_option(font),
                    string_option(Some(text))
                ),
                manager.measure_string_y(font, Some(text)),
            );
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_measure_string_y_real(manager, {}, {})",
                    font_option(font),
                    string_option(Some(text))
                ),
                manager.measure_string_y_real(font, Some(text)),
            );
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_measure_string_y_offset(manager, {}, {})",
                    font_option(font),
                    string_option(Some(text))
                ),
                manager.measure_string_y_offset(font, Some(text)),
            );
            assert_i32(
                &mut test,
                format!(
                    "text_manager__TextManager_centre_string_y_offset(manager, {}, {})",
                    font_option(font),
                    string_option(Some(text))
                ),
                manager.centre_string_y_offset(font, Some(text)),
            );
        }
        assert_i32(
            &mut test,
            format!(
                "text_manager__TextManager_measure_string_y(manager, {}, Option<str>.None)",
                font_option(font)
            ),
            manager.measure_string_y(font, None),
        );
    }

    manager.server_without_gui = true;
    test.push_str("    manager.server_without_gui = true\n");
    assert_i32(
        &mut test,
        format!(
            "text_manager__TextManager_measure_string_x(manager, Option<UIFont>.Some(UIFont.Small), {})",
            string_option(Some("AB"))
        ),
        manager.measure_string_x(Some(UIFont::Small), Some("AB")),
    );
    assert_i32(
        &mut test,
        format!(
            "text_manager__TextManager_measure_x16(manager, Option<UIFont>.Some(UIFont.Small), {})",
            blood_u16s("AB")
        ),
        manager_measure_x16(&manager, Some(UIFont::Small), &[65, 66]),
    );
    assert_i32(
        &mut test,
        format!(
            "text_manager__TextManager_measure_string_y_ex(manager, Option<UIFont>.Some(UIFont.Small), {}, true, true)",
            string_option(Some("Aé"))
        ),
        manager.measure_string_y_ex(Some(UIFont::Small), Some("Aé"), true, true),
    );
    assert_i32(
        &mut test,
        format!(
            "text_manager__TextManager_centre_string_y_offset(manager, Option<UIFont>.Some(UIFont.Small), {})",
            string_option(Some("Aé"))
        ),
        manager.centre_string_y_offset(Some(UIFont::Small), Some("Aé")),
    );

    test.push_str("}\n");
    std::fs::write(output.join("font_metrics_test.blood"), test)
}
