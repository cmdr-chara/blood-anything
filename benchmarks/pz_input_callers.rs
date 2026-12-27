//! Generate direct Rust/Blood comparisons for the unlocked pz-input callers.
use crate::blood_string;
use pz_input::bindings::{BindingSet, Entry, to_xml};
use pz_input::controller::pz_java_float;
use std::fmt::Write;
use std::io;
use std::path::Path;

include!("input_java_float_extracted.rs");

fn bits32(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn opt(text: &Option<String>) -> String {
    match text {
        Some(text) => format!("Option<str>.Some({})", blood_string(text)),
        None => "Option<str>.None".into(),
    }
}

fn entry(entry: &Entry) -> String {
    match entry {
        Entry::Button { binding, button } => format!(
            "Entry.Button {{ binding: {}, button: {} }}",
            opt(binding),
            opt(button)
        ),
        Entry::ButtonAxis1d {
            binding,
            axis,
            min,
            max,
        } => format!(
            "Entry.ButtonAxis1d {{ binding: {}, axis: {}, min: {}, max: {} }}",
            opt(binding),
            opt(axis),
            bits32(*min),
            bits32(*max)
        ),
        Entry::ButtonAxis2d {
            binding,
            axis,
            min,
            max,
        } => format!(
            "Entry.ButtonAxis2d {{ binding: {}, axis: {}, min: {}, max: {} }}",
            opt(binding),
            opt(axis),
            bits32(*min),
            bits32(*max)
        ),
        Entry::Axis2d { binding, axis } => format!(
            "Entry.Axis2d {{ binding: {}, axis: {} }}",
            opt(binding),
            opt(axis)
        ),
    }
}

fn set_value(set: &BindingSet) -> String {
    let entries = set.entries.iter().map(entry).collect::<Vec<_>>().join(", ");
    format!(
        "BindingSet {{ name: {}, description: {}, entries: [{}] }}",
        blood_string(&set.name),
        opt(&set.description),
        entries
    )
}

fn java_float_tests() -> String {
    let values = [
        0.0,
        -0.0,
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        0.001f32.next_down(),
        0.001,
        0.001f32.next_up(),
        -0.0000125,
        -2.5,
        1.0,
        0.2,
        2_097_152.25,
        -2_097_152.25,
        1e7f32.next_down(),
        1e7,
        1e7f32.next_up(),
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::from_bits(0xffc0_0042),
    ];
    let mut out = String::from("namespace ba_pz_input\ntest \"private java_float caller\" {\n");
    for value in values {
        writeln!(
            out,
            "    assert java_float({}) == {}",
            bits32(value),
            blood_string(&java_float(value))
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

fn xml_tests() -> String {
    let sets = [
        BindingSet {
            name: "empty".into(),
            description: None,
            entries: vec![],
        },
        BindingSet {
            name: "escaped".into(),
            description: Some("A&B ${test} <text> \"quoted\" é".into()),
            entries: vec![
                Entry::Button {
                    binding: Some("walk".into()),
                    button: Some("A&B \"button\"".into()),
                },
                Entry::Button {
                    binding: Some("unbound".into()),
                    button: None,
                },
                Entry::ButtonAxis1d {
                    binding: Some("run".into()),
                    axis: Some("LeftStickX".into()),
                    min: -1.0,
                    max: 2_097_152.25,
                },
                Entry::ButtonAxis2d {
                    binding: Some("aim".into()),
                    axis: Some("RightStick".into()),
                    min: f32::from_bits(1),
                    max: 1e7f32.next_up(),
                },
                Entry::ButtonAxis2d {
                    binding: Some("special".into()),
                    axis: Some("Trigger".into()),
                    min: f32::NAN,
                    max: f32::NEG_INFINITY,
                },
                Entry::Axis2d {
                    binding: Some("move".into()),
                    axis: None,
                },
            ],
        },
        BindingSet {
            name: "decimal".into(),
            description: Some("ranges".into()),
            entries: vec![
                Entry::ButtonAxis1d {
                    binding: Some("tie".into()),
                    axis: Some("Axis".into()),
                    min: -2_097_152.25,
                    max: 0.2,
                },
                Entry::ButtonAxis2d {
                    binding: Some("limits".into()),
                    axis: Some("Axis2".into()),
                    min: -0.0,
                    max: f32::MAX,
                },
            ],
        },
    ];
    let mut out = String::from("namespace ba_pz_input\ntest \"to_xml float caller\" {\n");
    for (index, set) in sets.iter().enumerate() {
        writeln!(out, "    let set{index}: BindingSet = {}", set_value(set)).unwrap();
        writeln!(
            out,
            "    assert to_xml(set{index}) == {}",
            blood_string(&to_xml(set))
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

pub fn generate(output: &Path) -> io::Result<()> {
    std::fs::write(
        output.join("input_java_float_test.blood"),
        java_float_tests(),
    )?;
    std::fs::write(output.join("input_to_xml_test.blood"), xml_tests())
}
