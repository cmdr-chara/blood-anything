//! Rust-oracle comparisons for small lookup tables exposed by the workspace.
use pz_characters::character::state::CharVar;
use std::fmt::Write;
use std::path::Path;

include!("lookup_extracted.rs");

fn blood_variant(value: pz_anim::vars::AnimationVariableType) -> &'static str {
    match value {
        pz_anim::vars::AnimationVariableType::String => "String",
        pz_anim::vars::AnimationVariableType::Float => "Float",
        pz_anim::vars::AnimationVariableType::Int => "Int",
        pz_anim::vars::AnimationVariableType::Boolean => "Boolean",
    }
}

fn char_vars() -> String {
    let cases = [
        (CharVar::IsRendered, "IsRendered"),
        (CharVar::HitReaction, "HitReaction"),
        (CharVar::BumpDone, "BumpDone"),
        (CharVar::ChopTreeSpeed, "ChopTreeSpeed"),
        (CharVar::MoveDelta, "MoveDelta"),
        (CharVar::TurnDelta, "TurnDelta"),
        (CharVar::MaxTwist, "MaxTwist"),
        (CharVar::NumTwistBones, "NumTwistBones"),
        (CharVar::BeenMovingFor, "BeenMovingFor"),
        (CharVar::CombatSpeed, "CombatSpeed"),
        (CharVar::SneakLimpSpeedScale, "SneakLimpSpeedScale"),
        (CharVar::ZHitHeadType, "ZHitHeadType"),
        (CharVar::ZTurnDirection, "ZTurnDirection"),
        (CharVar::ZCrawlerType, "ZCrawlerType"),
    ];
    let mut tests =
        String::from("namespace ba_pz_characters\ntest \"character variable lookup tables\" {\n");
    for (var, blood) in cases {
        writeln!(
            tests,
            "    assert character__state__vars__CharVar_name(CharVar.{blood}) == {:?}",
            var.name()
        )
        .unwrap();
        writeln!(
            tests,
            "    assert match character__state__vars__CharVar_kind(CharVar.{blood}) {{ .{} => true, _ => false }}",
            blood_variant(var.kind())
        )
        .unwrap();
        match var.default_value() {
            pz_anim::vars::VariableValue::String(value) => writeln!(
                tests,
                "    assert match character__state__vars__CharVar_default_value(CharVar.{blood}) {{ .String {{ field0: x }} => x == {value:?}, _ => false }}"
            ),
            pz_anim::vars::VariableValue::Float(value) => writeln!(
                tests,
                "    assert match character__state__vars__CharVar_default_value(CharVar.{blood}) {{ .Float {{ field0: x }} => x.to_bits() == {}u32, _ => false }}",
                value.to_bits()
            ),
            pz_anim::vars::VariableValue::Int(value) => writeln!(
                tests,
                "    assert match character__state__vars__CharVar_default_value(CharVar.{blood}) {{ .Int {{ field0: x }} => x == {value}, _ => false }}"
            ),
            pz_anim::vars::VariableValue::Bool(value) => writeln!(
                tests,
                "    assert match character__state__vars__CharVar_default_value(CharVar.{blood}) {{ .Bool {{ field0: x }} => x == {value}, _ => false }}"
            ),
        }
        .unwrap();
    }
    // These methods are pure table lookups: repeating the same call must not
    // depend on or mutate shared state.
    writeln!(
        tests,
        "    assert character__state__vars__CharVar_name(CharVar.IsRendered) == {:?}",
        CharVar::IsRendered.name()
    )
    .unwrap();
    let pz_anim::vars::VariableValue::Float(max_twist) = CharVar::MaxTwist.default_value() else {
        unreachable!("Rust table kind changed")
    };
    writeln!(
        tests,
        "    assert match character__state__vars__CharVar_default_value(CharVar.MaxTwist) {{ .Float {{ field0: x }} => x.to_bits() == {}u32, _ => false }}",
        max_twist.to_bits()
    )
    .unwrap();
    tests.push_str("}\n");
    tests
}

fn radio_decompose() -> String {
    let mut cases = Vec::new();
    for scalar in 0u32..=0x7f {
        cases.push(char::from_u32(scalar).expect("ASCII scalar"));
    }
    for scalar in [0xe9, 0xdf, 0x4e2d, 0x1f642] {
        cases.push(char::from_u32(scalar).expect("Unicode scalar"));
    }
    for c in '\u{c0}'..='\u{17f}' {
        if decompose(c) != vec![c] {
            cases.push(c);
        }
    }
    cases.sort_unstable();
    cases.dedup();
    let mut tests = String::from("namespace ba_pz_radio\n");
    for (part, chunk) in cases.chunks(64).enumerate() {
        writeln!(tests, "test \"radio character decomposition {part}\" {{").unwrap();
        for &c in chunk {
            let expected = decompose(c);
            writeln!(
                tests,
                "    let out{} = decompose({}u32)",
                c as u32, c as u32
            )
            .unwrap();
            writeln!(
                tests,
                "    assert out{}.len() == {}u64",
                c as u32,
                expected.len()
            )
            .unwrap();
            for (index, value) in expected.iter().enumerate() {
                writeln!(
                    tests,
                    "    assert out{}[{}] == {}u32",
                    c as u32, index, *value as u32
                )
                .unwrap();
            }
        }
        tests.push_str("}\n");
    }
    tests
}

fn face_ids() -> String {
    let mut tests = String::from("namespace ba_pz_scripts\ntest \"sprite face lookup\" {\n");
    for face in [
        "", "n", "N", "n_open", "N_Open", "e", "E", "s", "w", "W_OPEN", "single", "SINGLE",
        "north", "unknown", "é", "n open",
    ] {
        writeln!(
            tests,
            "    assert get_face_id_for_string({face:?}) == {}",
            pz_scripts::objects::entity::components::spriteconfig::get_face_id_for_string(face)
        )
        .unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn key_classes() -> String {
    let mut tests = String::from("namespace ba_pz_lua_api\ntest \"registry key classes\" {\n");
    for registry in [
        "",
        "character_profession",
        "character_trait",
        "game_mode",
        "item_type",
        "item_tag",
        "item_body_location",
        "weapon_category",
        "ammo_type",
        "moodle_type",
        "missing",
        "Character_Trait",
    ] {
        match pz_lua_api::bind_registry::key_class(registry) {
            Some(class) => writeln!(
                tests,
                "    assert match key_class({registry:?}) {{ .Some(x) => x == {class:?}, .None => false }}"
            ),
            None => writeln!(tests, "    assert key_class({registry:?}).is_none()"),
        }
        .unwrap();
    }
    // Pure lookup: a repeated miss and a repeated hit keep the same state.
    assert!(pz_lua_api::bind_registry::key_class("missing").is_none());
    tests.push_str("    assert key_class(\"missing\").is_none()\n");
    let ammo = pz_lua_api::bind_registry::key_class("ammo_type").expect("Rust key table entry");
    writeln!(
        tests,
        "    assert match key_class(\"ammo_type\") {{ .Some(x) => x == {ammo:?}, .None => false }}"
    )
    .unwrap();
    tests.push_str("}\n");
    tests
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    std::fs::write(output.join("char_vars_test.blood"), char_vars())?;
    std::fs::write(output.join("radio_decompose_test.blood"), radio_decompose())?;
    std::fs::write(output.join("face_ids_test.blood"), face_ids())?;
    std::fs::write(output.join("key_classes_test.blood"), key_classes())
}
