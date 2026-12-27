//! Compare the public event-reporting callers on characters and avatar
//! animations with the pinned Rust implementations.

use crate::pz_action_context_proof::blood_events;
use crate::pz_fall_proof::initial_value;
use pz_character_model::ui_model::AvatarAnimation;
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_model::SkinningData;
use pz_scripts::ScriptManager;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::rc::Rc;

fn workspace_modules(output: &Path) -> std::io::Result<Vec<String>> {
    let mut paths = fs::read_dir(output)?
        .map(|entry| entry.map(|e| e.path().join("mod.blood")))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    paths.sort();
    paths.into_iter().map(fs::read_to_string).collect()
}

fn stateless_events(events: &pz_characters::character::state::action::ActionContextEvents) -> Vec<(String, Option<String>)> {
    events
        .stateless()
        .into_iter()
        .map(|name| (name.to_string(), None))
        .collect()
}

fn character_report_test(view: &str) -> String {
    let scripts = ScriptManager::new();
    let mut rust = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
    let mut out = format!(
        "test \"GameCharacter report event caller\" {{\n    let c = {view}\n"
    );
    for name in ["alpha", "beta", "ALPHA", "gamma"] {
        rust.report_event(name);
        writeln!(
            out,
            "    character__GameCharacter_I__report_event<()>(mut c, {name:?})"
        )
        .unwrap();
    }
    writeln!(
        out,
        "    assert c.state.action_context.events.events == {}",
        blood_events(&stateless_events(rust.state.action_context.events()))
    )
    .unwrap();
    out.push_str("}\n");
    out
}

fn knockdown_test(view: &str, behind: bool) -> String {
    let scripts = ScriptManager::new();
    let mut rust = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
    rust.vars.hit_reaction = "prior".into();
    rust.vars.hit_force = -3.25;
    rust.vars.player_attack_position = Some("SIDE".into());
    rust.zombie_knock_down(behind);

    let mut out = format!(
        "test \"zombie knock down behind {behind}\" {{\n    let c = {view}\n    c.vars.hit_reaction = \"prior\"\n    c.vars.hit_force = f32.from_bits({}u32)\n    c.vars.player_attack_position = Option<str>.Some(\"SIDE\")\n    character__GameCharacter_I__zombie_knock_down<()>(mut c, {behind})\n",
        (-3.25f32).to_bits()
    );
    writeln!(
        out,
        "    assert c.vars.knocked_down == {}",
        rust.vars.knocked_down
    )
    .unwrap();
    writeln!(
        out,
        "    assert c.vars.stagger_back == {}",
        rust.vars.stagger_back
    )
    .unwrap();
    writeln!(
        out,
        "    assert c.vars.hit_reaction == {:?}",
        rust.vars.hit_reaction
    )
    .unwrap();
    if let Some(value) = rust.vars.player_attack_position.as_deref() {
        writeln!(
            out,
            "    assert c.vars.player_attack_position == Option<str>.Some({value:?})"
        )
        .unwrap();
    } else {
        out.push_str("    assert c.vars.player_attack_position == Option<str>.None\n");
    }
    writeln!(
        out,
        "    assert c.vars.hit_force.to_bits() == {}u32",
        rust.vars.hit_force.to_bits()
    )
    .unwrap();
    writeln!(
        out,
        "    assert c.state.action_context.events.events == {}",
        blood_events(&stateless_events(rust.state.action_context.events()))
    )
    .unwrap();
    out.push_str("}\n");
    out
}

fn avatar_test(view: &str) -> String {
    let mut rust = AvatarAnimation::new(
        Rc::new(SkinningData::default()),
        Rc::new(pz_anim::AnimationSet::default()),
    );
    let mut out = format!(
        "test \"AvatarAnimation report event caller\" {{\n    let a = {view}\n"
    );
    for event in ["alpha", "beta", "ALPHA", "gamma"] {
        rust.report_event(event);
        writeln!(
            out,
            "    ui_model__AvatarAnimation_report_event(mut a, {event:?})"
        )
        .unwrap();
    }
    writeln!(
        out,
        "    assert a.actions.events.events == {}",
        blood_events(&stateless_events(rust.actions.events()))
    )
    .unwrap();
    out.push_str("}\n");
    out
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let modules = workspace_modules(output)?;
    let character = initial_value(&modules, "ba_pz_characters", "GameCharacterView");
    let avatar = initial_value(&modules, "ba_pz_character_model", "AvatarAnimationView");
    let character_tests = format!(
        "namespace ba_pz_characters\n{}{}{}",
        character_report_test(&character),
        knockdown_test(&character, true),
        knockdown_test(&character, false)
    );
    fs::write(
        output.join("action_character_callers_test.blood"),
        character_tests,
    )?;
    let avatar_tests = format!(
        "namespace ba_pz_character_model\n{}",
        avatar_test(&avatar)
    );
    fs::write(output.join("action_avatar_callers_test.blood"), avatar_tests)
}
