//! Direct Rust/Blood comparisons for the f32 tooltip value rewriter and the
//! private radio custom-air-time parser. Expected strings and float bits are
//! produced by running the real Rust implementations on the pinned sources.

use pz_radio::java::{float_to_string, parse_float, trim};
use pz_radio::script::RadioLine;
use pz_ui::tooltip::LayoutItem;
use std::fmt::Write;
use std::io;
use std::path::Path;

include!("air_timer_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}")
        .replace('$', "$$")
        .replace('}', r"\u{7d}")
}

fn f32_bits(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn emit_option_str_assert(test: &mut String, expr: &str, expected: &Option<String>) {
    match expected {
        Some(text) => writeln!(
            test,
            "    assert match {expr} {{ .Some(text) => text == {}, .None => false }}",
            q(text)
        )
        .unwrap(),
        None => writeln!(
            test,
            "    assert match {expr} {{ .Some(_) => false, .None => true }}"
        )
        .unwrap(),
    }
}

fn emit_layout_assert(test: &mut String, expr: &str, expected: &LayoutItem) {
    emit_option_str_assert(test, &format!("{expr}.label"), &expected.label);
    emit_option_str_assert(test, &format!("{expr}.value"), &expected.value);
    for (field, value) in [
        ("r0", expected.r0),
        ("g0", expected.g0),
        ("b0", expected.b0),
        ("a0", expected.a0),
        ("r1", expected.r1),
        ("g1", expected.g1),
        ("b1", expected.b1),
        ("a1", expected.a1),
        ("progress_fraction", expected.progress_fraction),
    ] {
        writeln!(
            test,
            "    assert {expr}.{field}.to_bits() == {}u32",
            value.to_bits()
        )
        .unwrap();
    }
    writeln!(test, "    assert {expr}.has_value == {}", expected.has_value).unwrap();
    writeln!(
        test,
        "    assert {expr}.could_have_value == {}",
        expected.could_have_value
    )
    .unwrap();
    writeln!(
        test,
        "    assert {expr}.right_justify == {}",
        expected.right_justify
    )
    .unwrap();
    for (field, value) in [
        ("label_width", expected.label_width),
        ("value_width", expected.value_width),
        ("value_width_right", expected.value_width_right),
        ("progress_width", expected.progress_width),
        ("height", expected.height),
    ] {
        writeln!(test, "    assert {expr}.{field} == {value}").unwrap();
    }
}

fn tooltip_tests() -> String {
    let mut test = String::from(
        "namespace ba_pz_ui\ntest \"layout item float values exact rounding and state\" {\n",
    );
    let values = [
        0.0f32,
        -0.0,
        1.234,
        -1.234,
        1.235,
        -1.235,
        2.675,
        0.0049,
        -0.0049,
        9999999.0,
        1.0e10,
        -1.0e10,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN_POSITIVE,
    ];
    for (index, value) in values.into_iter().enumerate() {
        let mut rust = LayoutItem::default();
        rust.label = Some("keep".into());
        rust.r0 = 0.125;
        rust.g0 = 0.25;
        rust.b0 = 0.5;
        rust.a0 = 0.75;
        rust.could_have_value = true;
        rust.value = Some("old".into());
        rust.progress_fraction = 0.625;
        rust.label_width = 11;
        rust.value_width = 22;
        rust.value_width_right = 33;
        rust.progress_width = 44;
        rust.height = 55;
        rust.set_value_right_no_plus_float(value);

        writeln!(test, "    let item{index} = tooltip__LayoutItem_default()").unwrap();
        writeln!(test, "    item{index}.label = Option<str>.Some(\"keep\")").unwrap();
        for (field, val) in [
            ("r0", 0.125f32),
            ("g0", 0.25),
            ("b0", 0.5),
            ("a0", 0.75),
            ("progress_fraction", 0.625),
        ] {
            writeln!(test, "    item{index}.{field} = {}", f32_bits(val)).unwrap();
        }
        writeln!(test, "    item{index}.could_have_value = true").unwrap();
        writeln!(test, "    item{index}.value = Option<str>.Some(\"old\")").unwrap();
        for (field, val) in [
            ("label_width", 11),
            ("value_width", 22),
            ("value_width_right", 33),
            ("progress_width", 44),
            ("height", 55),
        ] {
            writeln!(test, "    item{index}.{field} = {val}").unwrap();
        }
        writeln!(
            test,
            "    tooltip__LayoutItem_set_value_right_no_plus_float(mut item{index}, {})",
            f32_bits(value)
        )
        .unwrap();
        emit_layout_assert(&mut test, &format!("item{index}"), &rust);
    }
    test.push_str("}\n");
    test
}

fn emit_radio_assert(test: &mut String, expr: &str, expected: &RadioLine, output: &str) {
    writeln!(test, "    assert result{expr} == {}", q(output)).unwrap();
    for (field, value) in [
        ("r", expected.r()),
        ("g", expected.g()),
        ("b", expected.b()),
        ("air_time", expected.air_time()),
    ] {
        writeln!(
            test,
            "    assert line{expr}.{field}.to_bits() == {}u32",
            value.to_bits()
        )
        .unwrap();
    }
    writeln!(
        test,
        "    assert line{expr}.text == {}",
        q(expected.text())
    )
    .unwrap();
    writeln!(
        test,
        "    assert line{expr}.effects == {}",
        q(expected.effects())
    )
    .unwrap();
    writeln!(
        test,
        "    assert script__RadioLine_air_time(line{expr}).to_bits() == {}u32",
        expected.air_time().to_bits()
    )
    .unwrap();
}

fn radio_tests() -> String {
    let mut test = String::from(
        "namespace ba_pz_radio\ntest \"custom air timer parsing rewriting and malformed fields\" {\n",
    );
    let inputs = [
        "${t:2} Hi there",
        "  ${t: 2f }  Hi  ",
        "${t:} a ${t:x} b",
        "missing close ${t:2",
        "noise ${t:abc} tail",
        "${t:-1} negative",
        "${t:NaN} nan",
        "${t:Infinity} infinite",
        "${t:-Infinity} negative infinite",
        "${t:1e-2} scientific",
        "${t:2d} suffix",
        "${t:+3.5F} plus",
        "multi ${t:1} ${t:2} end",
        "${t:} x ${t:2} y",
    ];
    for (index, input) in inputs.into_iter().enumerate() {
        let mut rust = RadioLine::new(Some(" original "), 0.25, 0.5, 0.75, Some("fx"));
        let output = check_for_custom_air_timer(input, &mut rust);
        writeln!(
            test,
            "    let line{index} = script__RadioLine_new(Option<str>.Some(\" original \"), {}, {}, {}, Option<str>.Some(\"fx\"))",
            f32_bits(0.25),
            f32_bits(0.5),
            f32_bits(0.75)
        )
        .unwrap();
        writeln!(
            test,
            "    let result{index} = check_for_custom_air_timer({}, mut line{index})",
            q(input)
        )
        .unwrap();
        emit_radio_assert(&mut test, &index.to_string(), &rust, &output);
    }
    test.push_str("}\n");
    test
}

pub fn generate(output: &Path) -> io::Result<()> {
    std::fs::write(output.join("tooltip_float_test.blood"), tooltip_tests())?;
    std::fs::write(output.join("radio_air_timer_test.blood"), radio_tests())
}
