//! Rust-oracle proofs for the private pinned pz-gpu pass-target classifier.
//!
//! Include from `pz_workspace_oracle.rs` as `mod pz_pass_target;` after
//! running `benchmarks/pz_pass_target.sh`, then invoke
//! `pz_pass_target::generate(output)?`.

use std::fmt::Write;
use std::path::Path;

#[path = "pass_target_extracted.rs"]
mod pass_target_probe;

use pass_target_probe::{PassTarget, kind_probe};

fn blood_target(target: PassTarget) -> String {
    match target {
        PassTarget::Main => "PassTarget.Main".into(),
        PassTarget::Chunk(id) => format!("PassTarget.Chunk {{ field0: {id}u64 }}"),
        PassTarget::Offscreen => "PassTarget.Offscreen".into(),
        PassTarget::Sky(id, index) => {
            format!("PassTarget.Sky {{ field0: {id}u32, field1: {index}u64 }}")
        }
        PassTarget::WeatherFx(index) => {
            format!("PassTarget.WeatherFx {{ field0: {index}u64 }}")
        }
        PassTarget::Atlas(id) => format!("PassTarget.Atlas {{ field0: {id}u64 }}"),
        PassTarget::Outline(index) => {
            format!("PassTarget.Outline {{ field0: {index}u8 }}")
        }
        PassTarget::VisBlur => "PassTarget.VisBlur".into(),
    }
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let cases = [
        PassTarget::Main,
        PassTarget::Chunk(u64::MAX),
        PassTarget::Offscreen,
        PassTarget::Sky(u32::MAX, usize::MAX),
        PassTarget::WeatherFx(usize::MAX),
        PassTarget::Atlas(0),
        PassTarget::Outline(u8::MAX),
        PassTarget::VisBlur,
    ];
    let mut test = String::from("namespace ba_pz_gpu\ntest \"pass target kinds\" {\n");
    for target in cases {
        let expected = kind_probe(target);
        writeln!(
            test,
            "    assert match PassTarget_kind({}) {{ .{expected:?} => true, _ => false }}",
            blood_target(target)
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("pass_target_test.blood"), test)
}
