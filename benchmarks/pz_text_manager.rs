//! Rust-oracle proofs for pinned pz-text `TextManager` font fallback methods.
//!
//! Include from `pz_workspace_oracle.rs` as `mod pz_text_manager;`, then
//! invoke `pz_text_manager::generate(output)?`. No private source extraction
//! is needed: the oracle uses the pinned public `Default`, `set_font`,
//! `AngelCodeFont::parse`, `line_height` and `set_sdf` API, while `normal` is
//! a public field of the pinned `TextManager` struct.

use pz_text::{AngelCodeFont, TextManager, UIFont};
use std::fmt::Write;
use std::path::Path;
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Metrics {
    line_height: i32,
    sdf: bool,
}

fn parsed_font(height: i16, yoffset: i16, sdf: bool) -> AngelCodeFont {
    let source = format!(
        "info\ncommon\nchar id=65 x=0 y=0 width=5 height={height} xoffset=0 yoffset={yoffset} xadvance=6 page=0\n"
    );
    let mut font = AngelCodeFont::parse(&source).expect("probe font parses");
    font.set_sdf(sdf);
    font
}

fn metrics(font: &AngelCodeFont) -> Metrics {
    Metrics {
        line_height: font.line_height(),
        sdf: font.is_sdf(),
    }
}

fn blood_font(metrics: Metrics) -> String {
    format!(
        "AngelCodeFont {{ chars: [], line_height: {}i32, font_image: .None, pages: Map.new(), image_sizes: Map.new(), fnt_file: .None, sdf: {} }}",
        metrics.line_height, metrics.sdf
    )
}

fn blood_ui(font: UIFont) -> String {
    format!("UIFont.{font:?}")
}

fn blood_option_ui(font: Option<UIFont>) -> String {
    match font {
        Some(font) => format!("Option<UIFont>.Some({})", blood_ui(font)),
        None => "Option<UIFont>.None".into(),
    }
}

fn assert_font(test: &mut String, call: String, expected: Option<&AngelCodeFont>) {
    if let Some(font) = expected {
        writeln!(
            test,
            "    assert match {call} {{ .Some(got) => (got.line_height == {}i32) && (got.sdf == {}), .None => false }}",
            font.line_height(),
            font.is_sdf()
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

fn manager_cases(test: &mut String, variable: &str, manager: &TextManager) {
    assert_font(
        test,
        format!("text_manager__TextManager_font({variable})"),
        manager.font(),
    );
    let variants = [None, Some(UIFont::Small), Some(UIFont::Medium), Some(UIFont::Large)];
    for font in variants {
        let option = blood_option_ui(font);
        assert_font(
            test,
            format!("text_manager__TextManager_get_font_from_enum({variable}, {option})"),
            manager.get_font_from_enum(font),
        );
        writeln!(
            test,
            "    assert text_manager__TextManager_get_font_height({variable}, {option}) == {}i32",
            manager.get_font_height(font)
        )
        .unwrap();
        writeln!(
            test,
            "    assert text_manager__TextManager_is_sdf({variable}, {option}) == {}",
            manager.is_sdf(font)
        )
        .unwrap();
    }
    for points in [10, 11, 12, 24, 25] {
        assert_font(
            test,
            format!("text_manager__TextManager_get_normal_from_font_size({variable}, {points}i32)"),
            manager.get_normal_from_font_size(points),
        );
    }
    for font in [
        None,
        Some(UIFont::Small),
        Some(UIFont::Medium),
        Some(UIFont::Dialogue),
        Some(UIFont::Large),
        Some(UIFont::Massive),
        Some(UIFont::MainMenu1),
        Some(UIFont::MainMenu2),
        Some(UIFont::Code),
    ] {
        writeln!(
            test,
            "    assert text_manager__TextManager_measure_font({variable}, {}) == {}i32",
            blood_option_ui(font),
            manager.measure_font(font)
        )
        .unwrap();
    }
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let small = parsed_font(10, 3, false);
    let medium = parsed_font(18, 3, true);
    let small_metrics = metrics(&small);
    let medium_metrics = metrics(&medium);
    assert_ne!(small_metrics.line_height, medium_metrics.line_height);
    assert_ne!(small_metrics.sdf, medium_metrics.sdf);

    let empty = TextManager::default();
    let mut populated = TextManager::default();
    populated.set_font(UIFont::Small, small);
    populated.set_font(UIFont::Medium, medium);
    populated.normal[0] = Some(Rc::new(parsed_font(18, 3, true)));

    let mut test = String::from("namespace ba_pz_text\ntest \"text manager font fallbacks\" {\n");
    test.push_str("    let empty = text_manager__TextManager_default()\n");
    manager_cases(&mut test, "empty", &empty);

    writeln!(test, "    let small = {}", blood_font(small_metrics)).unwrap();
    writeln!(test, "    let medium = {}", blood_font(medium_metrics)).unwrap();
    test.push_str("    let populated = text_manager__TextManager_default()\n");
    test.push_str("    text_manager__TextManager_set_font(mut populated, UIFont.Small, small)\n");
    test.push_str("    text_manager__TextManager_set_font(mut populated, UIFont.Medium, medium.clone())\n");
    test.push_str("    populated.normal[0] = Option<AngelCodeFont>.Some(medium)\n");
    manager_cases(&mut test, "populated", &populated);

    test.push_str("}\n");
    std::fs::write(output.join("text_manager_test.blood"), test)
}
