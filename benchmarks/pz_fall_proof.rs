//! Rust-backed proofs for fall damage reset state in the workspace translation.
//!
//! `GameCharacterView` is the translated data projection of the much larger Rust
//! character object. The zero value below is structural scaffolding for otherwise
//! irrelevant fields; the reset expectations are computed by running the pinned
//! Rust implementation in this oracle.

use pz_characters::character::fall::{FallDamage, FallSeverity};
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_scripts::ScriptManager;
use std::fmt::Write;
use std::path::Path;

use crate::pz_structural_zero::zero_value;

fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn severity_variant(name: &str) -> &'static str {
    match name {
        "None" => ".None",
        "Light" => ".Light",
        "Hard" => ".Hard",
        "Severe" => ".Severe",
        "Lethal" => ".Lethal",
        other => panic!("unknown fall severity {other}"),
    }
}

fn character_kind_variant(kind: CharacterKind) -> &'static str {
    match kind {
        CharacterKind::Player => ".Player",
        CharacterKind::Survivor => ".Survivor",
        CharacterKind::Zombie => ".Zombie",
        CharacterKind::Animal => ".Animal",
    }
}

fn f32_text(value: f32) -> String {
    format!("f32.from_bits({})", value.to_bits())
}

pub fn tests(output: &Path) -> Vec<(&'static str, String)> {
    let zero_character = zero_value(output, "ba_pz_characters", "GameCharacterView")
        .expect("GameCharacterView structural zero");
    let input = FallDamage {
        impact_iso_speed: 7.25,
        damaging_fall: true,
        severity: FallSeverity::Lethal,
    };

    let mut rust_damage = input;
    rust_damage.reset();
    let first_damage = rust_damage;
    rust_damage.reset();
    let second_damage = rust_damage;

    let scripts = ScriptManager::new();
    let mut rust_character = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
    let character_id = 4242;
    rust_character.id = character_id;
    let character_kind = rust_character.kind;
    rust_character.fall_damage = input;
    rust_character.vars.fall_damaging = true;
    rust_character.vars.fall_light = true;
    rust_character.vars.fall_hard = true;
    rust_character.vars.fall_more_than_hard = true;
    rust_character.vars.fall_impact_severity = "Lethal";
    rust_character.clear_fall_damage();
    let first_character = (
        rust_character.id,
        rust_character.kind,
        rust_character.fall_damage,
        rust_character.vars.fall_damaging,
        rust_character.vars.fall_light,
        rust_character.vars.fall_hard,
        rust_character.vars.fall_more_than_hard,
        rust_character.vars.fall_impact_severity,
    );
    rust_character.clear_fall_damage();
    let second_character = (
        rust_character.id,
        rust_character.kind,
        rust_character.fall_damage,
        rust_character.vars.fall_damaging,
        rust_character.vars.fall_light,
        rust_character.vars.fall_hard,
        rust_character.vars.fall_more_than_hard,
        rust_character.vars.fall_impact_severity,
    );

    let mut text = String::from(
        "namespace ba_pz_characters

fn fallTestHash(s: str) -> i32 {
    ba_pz_scripts.string_hash(s)
}

fn fallTestCharacter() -> GameCharacterView {
    ",
    );
    text.push_str(&zero_character);
    text.push_str("
}

");

    writeln!(
        text,
        r#"test "FallDamage reset and GameCharacter clear match Rust" {{
    let f = FallDamage {{ impact_iso_speed: {}, damaging_fall: {}, severity: FallSeverity.Lethal }}
    character__fall__FallDamage_reset(mut f)"#,
        f32_text(input.impact_iso_speed),
        bool_text(input.damaging_fall),
    )
    .unwrap();
    writeln!(text, "    assert f.impact_iso_speed.to_bits() == {}", first_damage.impact_iso_speed.to_bits()).unwrap();
    writeln!(text, "    assert f.damaging_fall == {}", bool_text(first_damage.damaging_fall)).unwrap();
    writeln!(
        text,
        "    assert match f.severity {{ {} => true, _ => false }}",
        severity_variant(first_damage.severity.name()),
    )
    .unwrap();
    text.push_str("    character__fall__FallDamage_reset(mut f)
");
    writeln!(text, "    assert f.impact_iso_speed.to_bits() == {}", second_damage.impact_iso_speed.to_bits()).unwrap();
    writeln!(text, "    assert f.damaging_fall == {}", bool_text(second_damage.damaging_fall)).unwrap();
    writeln!(
        text,
        "    assert match f.severity {{ {} => true, _ => false }}
",
        severity_variant(second_damage.severity.name()),
    )
    .unwrap();

    writeln!(
        text,
        "    let c = fallTestCharacter()
    c.id = {}
    c.kind = CharacterKind{}
    c.fall_damage = FallDamage {{ impact_iso_speed: {}, damaging_fall: {}, severity: FallSeverity.Lethal }}
    c.vars.fall_damaging = true
    c.vars.fall_light = true
    c.vars.fall_hard = true
    c.vars.fall_more_than_hard = true
    c.vars.fall_impact_severity = \"Lethal\"
    character__GameCharacter_I__clear_fall_damage<()>(mut c)",
        character_id,
        character_kind_variant(character_kind),
        f32_text(input.impact_iso_speed),
        bool_text(input.damaging_fall),
    )
    .unwrap();
    for (index, state) in [first_character, second_character].iter().enumerate() {
        if index == 1 {
            text.push_str("    character__GameCharacter_I__clear_fall_damage<()>(mut c)
");
        }
        let (rust_id, rust_kind, damage, damaging, light, hard, more_than_hard, severity) = state;
        writeln!(text, "    assert c.id == {}\n    assert match c.kind {{ {} => true, _ => false }}", rust_id, character_kind_variant(*rust_kind)).unwrap();
        writeln!(text, "    assert c.fall_damage.impact_iso_speed.to_bits() == {}", damage.impact_iso_speed.to_bits()).unwrap();
        writeln!(text, "    assert c.fall_damage.damaging_fall == {}", bool_text(damage.damaging_fall)).unwrap();
        writeln!(
            text,
            "    assert match c.fall_damage.severity {{ {} => true, _ => false }}",
            severity_variant(damage.severity.name()),
        )
        .unwrap();
        writeln!(text, "    assert c.vars.fall_damaging == {}", bool_text(*damaging)).unwrap();
        writeln!(text, "    assert c.vars.fall_light == {}", bool_text(*light)).unwrap();
        writeln!(text, "    assert c.vars.fall_hard == {}", bool_text(*hard)).unwrap();
        writeln!(text, "    assert c.vars.fall_more_than_hard == {}", bool_text(*more_than_hard)).unwrap();
        writeln!(text, "    assert c.vars.fall_impact_severity == {:?}", severity).unwrap();
    }
    text.push_str("}
");
    vec![("fall_damage_test.blood", text)]
}
