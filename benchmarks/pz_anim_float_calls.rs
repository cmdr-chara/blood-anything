//! Differential proofs for pinned pz-anim/pz-characters f32 callers.

use std::fmt::Write;
use std::fs;
use std::path::Path;

use crate::blood_string;
use pz_anim::VariableValue;
use pz_anim::vars::AnimationVariableType;
use pz_characters::character::safety::Safety;
use pz_characters::character::state::vars::CharVar;
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_scripts::ScriptManager;

use crate::pz_fall_proof::{initial_value, workspace_modules};

fn blood_f32(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn variable_value(value: &VariableValue, qualified: bool) -> String {
    let owner = if qualified { "ba_pz_anim." } else { "" };
    match value {
        VariableValue::String(s) => format!(
            "{owner}VariableValue.String {{ field0: {} }}",
            blood_string(s)
        ),
        VariableValue::Float(f) => {
            format!("{owner}VariableValue.Float {{ field0: {} }}", blood_f32(*f))
        }
        VariableValue::Int(i) => format!("{owner}VariableValue.Int {{ field0: {i}i32 }}"),
        VariableValue::Bool(b) => format!("{owner}VariableValue.Bool {{ field0: {b} }}"),
    }
}

fn write_variable_assert(out: &mut String, expression: &str, expected: &VariableValue) {
    match expected {
        VariableValue::String(s) => writeln!(
            out,
            "    assert match {expression} {{ .String {{ field0: value }} => value == {}, _ => false }}",
            blood_string(s)
        )
        .unwrap(),
        VariableValue::Float(f) => writeln!(
            out,
            "    assert match {expression} {{ .Float {{ field0: value }} => value.to_bits() == {}u32, _ => false }}",
            f.to_bits()
        )
        .unwrap(),
        VariableValue::Int(i) => writeln!(
            out,
            "    assert match {expression} {{ .Int {{ field0: value }} => value == {i}i32, _ => false }}"
        )
        .unwrap(),
        VariableValue::Bool(b) => writeln!(
            out,
            "    assert match {expression} {{ .Bool {{ field0: value }} => value == {b}, _ => false }}"
        )
        .unwrap(),
    }
}

fn anim_tests() -> String {
    let floats = [
        0.0f32,
        -0.0,
        1.5,
        -2.25,
        0.1,
        1.0e-6,
        1.0e20,
        2_097_152.25,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    let mut values = vec![
        VariableValue::String("already text $anim".to_string()),
        VariableValue::Int(-123456),
        VariableValue::Bool(true),
        VariableValue::Bool(false),
    ];
    values.extend(floats.into_iter().map(VariableValue::Float));

    let mut out = String::new();
    for (index, value) in values.iter().enumerate() {
        let expected = value.as_string();
        writeln!(out, "test \"variable as string {index}\" {{").unwrap();
        writeln!(
            out,
            "    let result = vars__VariableValue_as_string({})",
            variable_value(value, false)
        )
        .unwrap();
        writeln!(out, "    assert result == {}", blood_string(&expected)).unwrap();
        out.push_str("}\n");
    }

    let inputs = [
        VariableValue::String(" 17.5 ".to_string()),
        VariableValue::String("not-a-number".to_string()),
        VariableValue::Float(-0.0),
        VariableValue::Float(2.75),
        VariableValue::Int(-17),
        VariableValue::Bool(true),
        VariableValue::Bool(false),
    ];
    let kinds = [
        AnimationVariableType::String,
        AnimationVariableType::Float,
        AnimationVariableType::Int,
        AnimationVariableType::Boolean,
    ];
    for (input_index, input) in inputs.into_iter().enumerate() {
        for kind in kinds {
            let expected = input.converted_to(kind);
            writeln!(
                out,
                "test \"convert {:?} {input_index} to {kind:?}\" {{",
                input.kind()
            )
            .unwrap();
            writeln!(
                out,
                "    let result = vars__VariableValue_converted_to({}, {})",
                variable_value(&input, false),
                format_args!("AnimationVariableType.{kind:?}")
            )
            .unwrap();
            write_variable_assert(&mut out, "result", &expected);
            out.push_str("}\n");
        }
    }
    out
}

fn write_f32_assert(out: &mut String, expression: &str, expected: f32) {
    writeln!(
        out,
        "    assert {expression}.to_bits() == {}u32",
        expected.to_bits()
    )
    .unwrap();
}

fn safety_tests() -> String {
    let cases = [
        (true, true, 0.0, -0.0),
        (true, false, 1.5, 0.1),
        (false, true, f32::NAN, f32::INFINITY),
        (false, false, -2.25, 1.0e20),
    ];
    let mut out = String::new();
    for (index, (enabled, last, cooldown, toggle)) in cases.into_iter().enumerate() {
        let safety = Safety {
            enabled,
            last,
            cooldown,
            toggle,
        };
        let expected = safety.description();
        writeln!(out, "test \"safety description {index}\" {{").unwrap();
        writeln!(
            out,
            "    let safety = Safety {{ enabled: {enabled}, last: {last}, cooldown: {}, toggle: {} }}",
            blood_f32(cooldown),
            blood_f32(toggle)
        )
        .unwrap();
        writeln!(
            out,
            "    assert character__safety__Safety_description(safety) == {}",
            blood_string(&expected)
        )
        .unwrap();
        out.push_str("}\n");
    }
    out
}

fn write_string_assign(out: &mut String, target: &str, value: &str) {
    writeln!(out, "    {target} = {}", blood_string(value)).unwrap();
}

fn charvar_tests(modules: &[String]) -> String {
    let view = initial_value(modules, "ba_pz_characters", "GameCharacterView");
    let scripts = ScriptManager::new();
    let cases = [
        (
            "move delta from string",
            CharVar::MoveDelta,
            VariableValue::String("2.5".into()),
        ),
        (
            "move delta negative zero",
            CharVar::MoveDelta,
            VariableValue::Float(-0.0),
        ),
        (
            "on floor from integer",
            CharVar::OnFloor,
            VariableValue::Int(-2),
        ),
        (
            "hit reaction from float",
            CharVar::HitReaction,
            VariableValue::Float(1.5),
        ),
        (
            "angle updates direction",
            CharVar::Angle,
            VariableValue::Float(37.5),
        ),
        (
            "read only keeps state",
            CharVar::BeenMovingFor,
            VariableValue::Float(9.5),
        ),
        (
            "zombie unbalanced through charvar",
            CharVar::ZUnbalancedLevel,
            VariableValue::String("3.5".into()),
        ),
    ];
    let mut out = String::new();
    for (label, var, value) in cases {
        let mut c = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
        c.vars.been_moving_for = 4.25;
        c.vars.move_delta = -7.25;
        c.vars.on_floor = false;
        c.vars.hit_reaction = "before".to_string();
        let initial_dir = c.vars.dir;
        let initial_forward_x = c.vars.forward_x;
        let initial_forward_y = c.vars.forward_y;
        let done = var.set(&mut c, value.clone());
        writeln!(
            out,
            "test \"char var set {label}\" {{\n    provide {{ BaFfi }} {{"
        )
        .unwrap();
        writeln!(out, "    let c = {view}").unwrap();
        writeln!(out, "    c.kind = CharacterKind.Zombie").unwrap();
        writeln!(out, "    c.vars.move_delta = {}", blood_f32(-7.25)).unwrap();
        writeln!(out, "    c.vars.on_floor = false").unwrap();
        writeln!(out, "    c.vars.been_moving_for = {}", blood_f32(4.25)).unwrap();
        writeln!(
            out,
            "    c.vars.dir = ba_pz_world.IsoDirections.{initial_dir:?}"
        )
        .unwrap();
        write_string_assign(&mut out, "c.vars.hit_reaction", "before");
        writeln!(
            out,
            "    c.vars.forward_x = {}",
            blood_f32(initial_forward_x)
        )
        .unwrap();
        writeln!(
            out,
            "    c.vars.forward_y = {}",
            blood_f32(initial_forward_y)
        )
        .unwrap();
        writeln!(
            out,
            "    let done = character__state__vars__CharVar_set<()>(CharVar.{var:?}, mut c, {})",
            variable_value(&value, true)
        )
        .unwrap();
        writeln!(out, "    assert done == {done}").unwrap();
        write_f32_assert(&mut out, "c.vars.been_moving_for", c.vars.been_moving_for);
        write_f32_assert(&mut out, "c.vars.move_delta", c.vars.move_delta);
        writeln!(out, "    assert c.vars.on_floor == {}", c.vars.on_floor).unwrap();
        writeln!(
            out,
            "    assert c.vars.hit_reaction == {}",
            blood_string(&c.vars.hit_reaction)
        )
        .unwrap();
        write_f32_assert(
            &mut out,
            "c.zombie.unbalanced_level",
            c.zombie.unbalanced_level,
        );
        writeln!(
            out,
            "    assert c.zombie.attack_outcome == {}",
            blood_string(&c.zombie.attack_outcome)
        )
        .unwrap();
        write_f32_assert(&mut out, "c.vars.forward_x", c.vars.forward_x);
        write_f32_assert(&mut out, "c.vars.forward_y", c.vars.forward_y);
        writeln!(
            out,
            "    assert match c.vars.dir {{ .{:?} => true, _ => false }}",
            c.vars.dir
        )
        .unwrap();
        out.push_str("    }\n}\n");
    }
    out
}

fn zombie_set_tests(modules: &[String]) -> String {
    let view = initial_value(modules, "ba_pz_characters", "GameCharacterView");
    let scripts = ScriptManager::new();
    let cases = [
        (
            "unbalanced level",
            CharVar::ZUnbalancedLevel,
            VariableValue::Float(-2.5),
        ),
        (
            "attack outcome text",
            CharVar::ZAttackOutcome,
            VariableValue::Float(1.5),
        ),
        (
            "crawling from integer",
            CharVar::ZCrawling,
            VariableValue::Int(2),
        ),
        (
            "read only zombie slot",
            CharVar::ZAttack,
            VariableValue::Bool(true),
        ),
        (
            "non zombie slot",
            CharVar::MoveDelta,
            VariableValue::Float(4.0),
        ),
    ];
    let mut out = String::new();
    for (label, var, value) in cases {
        let mut c = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
        c.zombie.unbalanced_level = 7.5;
        c.zombie.attack_outcome = "before".to_string();
        c.vars.crawling = false;
        let done = pz_characters::character::zombie::vars::set(var, &mut c, &value);
        writeln!(out, "test \"zombie vars set {label}\" {{").unwrap();
        writeln!(out, "    let c = {view}").unwrap();
        writeln!(out, "    c.kind = CharacterKind.Zombie").unwrap();
        writeln!(out, "    c.zombie.unbalanced_level = {}", blood_f32(7.5)).unwrap();
        write_string_assign(&mut out, "c.zombie.attack_outcome", "before");
        writeln!(out, "    c.vars.crawling = false").unwrap();
        writeln!(
            out,
            "    let done = set<()>(CharVar.{var:?}, mut c, {})",
            variable_value(&value, true)
        )
        .unwrap();
        match done {
            Some(expected) => writeln!(
                out,
                "    assert match done {{ .Some(value) => value == {expected}, .None => false }}"
            )
            .unwrap(),
            None => out.push_str("    assert match done { .None => true, .Some(_) => false }\n"),
        }
        write_f32_assert(
            &mut out,
            "c.zombie.unbalanced_level",
            c.zombie.unbalanced_level,
        );
        writeln!(
            out,
            "    assert c.zombie.attack_outcome == {}",
            blood_string(&c.zombie.attack_outcome)
        )
        .unwrap();
        writeln!(out, "    assert c.vars.crawling == {}", c.vars.crawling).unwrap();
        out.push_str("}\n");
    }
    out
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let mut anim = String::from("namespace ba_pz_anim\n");
    anim.push_str(&anim_tests());
    fs::write(output.join("anim_float_calls_test.blood"), anim)?;

    let modules = workspace_modules(output)?;
    let mut characters = String::from("namespace ba_pz_characters\n");
    characters.push_str(&safety_tests());
    characters.push_str(&charvar_tests(&modules));
    characters.push_str(&zombie_set_tests(&modules));
    fs::write(output.join("character_float_calls_test.blood"), characters)
}
