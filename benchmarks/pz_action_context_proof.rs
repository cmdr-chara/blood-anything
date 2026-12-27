//! Compare action-context event filtering and transition ordering with the
//! pinned pz-characters implementation.

use pz_characters::character::state::action::{
    ActionContext, ActionContextEvents, ActionState, ActionTransition, Condition,
};
use std::fmt::Write;
use std::fs;
use std::path::Path;

pub(crate) fn option_str(value: Option<&str>) -> String {
    match value {
        Some(value) => format!("Option<str>.Some({value:?})"),
        None => "Option<str>.None".into(),
    }
}

pub(crate) fn debug_events(events: &ActionContextEvents) -> Vec<(String, Option<String>)> {
    let text = format!("{events:?}");
    let inner = text
        .strip_prefix("ActionContextEvents { events: [")
        .and_then(|s| s.strip_suffix("] }"))
        .expect("ActionContextEvents debug shape");
    if inner.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quoted = false;
    for (index, c) in inner.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                parts.push(&inner[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    parts
        .into_iter()
        .map(|part| {
            let part = part.trim().strip_prefix('(').and_then(|s| s.strip_suffix(')')).expect("event tuple parentheses");
            let (name, state) = part.split_once(", ").expect("event tuple");
            let name = name.trim_matches('"').to_string();
            let state = if state == "None" {
                None
            } else {
                Some(
                    state
                        .strip_prefix("Some(\"")
                        .and_then(|s| s.strip_suffix("\")"))
                        .expect("event state")
                        .to_string(),
                )
            };
            (name, state)
        })
        .collect()
}

pub(crate) fn blood_events(events: &[(String, Option<String>)]) -> String {
    let values = events
        .iter()
        .map(|(name, state)| format!("({name:?}, {})", option_str(state.as_deref())))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{values}]")
}

fn events_test() -> String {
    let operations: [(&str, Option<&str>); 8] = [
        ("alpha", None),
        ("beta", Some("walk")),
        ("beta", Some("WALK")),
        ("gamma", Some("run")),
        ("gamma", None),
        ("alpha", Some("walk")),
        ("alpha", Some("")),
        ("delta", Some("")),
    ];
    let mut rust = ActionContextEvents::default();
    let mut out = String::from(
        "test \"action context events ordering duplicates and filters\" {\n    let e = ActionContextEvents { events: [] }\n",
    );
    for (name, state) in operations {
        rust.add(name, state);
        writeln!(
            out,
            "    character__state__action__ActionContextEvents_add(mut e, {name:?}, {})",
            option_str(state)
        )
        .unwrap();
    }
    let expected = debug_events(&rust);
    writeln!(
        out,
        "    assert e.events == {}",
        blood_events(&expected)
    )
    .unwrap();
    for (name, state, agnostic) in [
        ("ALPHA", None, false),
        ("alpha", Some("walk"), false),
        ("alpha", Some(""), false),
        ("alpha", Some("other"), false),
        ("alpha", Some("other"), true),
        ("beta", Some("walk"), true),
        ("beta", Some(""), true),
        ("gamma", Some("RUN"), false),
        ("delta", Some(""), false),
        ("missing", None, true),
    ] {
        let expected = rust.contains(name, state, agnostic);
        writeln!(
            out,
            "    assert character__state__action__ActionContextEvents_contains(e, {name:?}, {}, {agnostic}) == {expected}",
            option_str(state)
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

fn caller_test() -> String {
    let operations: [(Option<&str>, &str); 4] = [
        (Some("walk"), "hit"),
        (None, "idle"),
        (Some("WALK"), "HIT"),
        (Some("run"), "hit"),
    ];
    let mut rust = ActionContext::new();
    let mut out = String::from(
        "test \"action context report and occurrence callers\" {\n    let c = character__state__action__ActionContext_new()\n",
    );
    for (state, event) in operations {
        rust.report_event(state, event);
        writeln!(
            out,
            "    character__state__action__ActionContext_report_event(mut c, {}, {event:?})",
            option_str(state)
        )
        .unwrap();
    }
    let expected = debug_events(rust.events());
    writeln!(
        out,
        "    assert c.events.events == {}",
        blood_events(&expected)
    )
    .unwrap();
    writeln!(
        out,
        "    let snapshot = character__state__action__ActionContext_events(c)\n    assert snapshot.events == {}",
        blood_events(&expected)
    )
    .unwrap();
    for (name, state) in [
        ("hit", None),
        ("HIT", Some("walk")),
        ("hit", Some("other")),
        ("idle", Some("anything")),
        ("missing", None),
    ] {
        let expected = rust.has_event_occurred(name, state);
        writeln!(
            out,
            "    assert character__state__action__ActionContext_has_event_occurred(c, {name:?}, {}) == {expected}",
            option_str(state)
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

fn conditions(count: usize) -> Vec<Condition> {
    vec![Condition::LuaCall; count]
}

fn conditions_literal(count: usize) -> String {
    match count {
        0 => "[]".into(),
        1 => "[Condition.LuaCall]".into(),
        2 => "[Condition.LuaCall, Condition.LuaCall]".into(),
        3 => "[Condition.LuaCall, Condition.LuaCall, Condition.LuaCall]".into(),
        _ => unreachable!(),
    }
}

fn transition(name: &str, priority: i32, count: usize) -> ActionTransition {
    ActionTransition {
        transition_to: Some(name.to_string()),
        condition_priority: priority,
        conditions: conditions(count),
        ..ActionTransition::default()
    }
}

fn sort_test() -> String {
    let inputs = [
        ("a", 0, 1),
        ("b", 2, 0),
        ("c", 1, 3),
        ("d", 2, 1),
        ("e", 1, 3),
        ("f", 0, 2),
    ];
    let mut rust = ActionState::new("root");
    for (name, priority, count) in inputs {
        rust.transitions.push(transition(name, priority, count));
    }
    rust.sort_transitions();

    let mut out = String::from(
        "test \"action state transition priority count and stable order\" {\n    let st = character__state__action__ActionState_new(\"root\")\n",
    );
    for (name, priority, count) in inputs {
        writeln!(
            out,
            "    st.transitions.push(ActionTransition {{ transition_to: Option<str>.Some({name:?}), as_substate: false, transition_out: false, force_parent: false, condition_priority: {priority}, conditions: {} }})",
            conditions_literal(count)
        )
        .unwrap();
    }
    out.push_str("    character__state__action__ActionState_sort_transitions(mut st)\n");
    writeln!(
        out,
        "    assert st.transitions.len() == {}u64",
        rust.transitions.len()
    )
    .unwrap();
    for (index, transition) in rust.transitions.iter().enumerate() {
        let name = transition.transition_to.as_deref().unwrap();
        writeln!(
            out,
            "    assert st.transitions[{index}].transition_to == Option<str>.Some({name:?})"
        )
        .unwrap();
        writeln!(
            out,
            "    assert st.transitions[{index}].condition_priority == {}",
            transition.condition_priority
        )
        .unwrap();
        writeln!(
            out,
            "    assert st.transitions[{index}].conditions.len() == {}u64",
            transition.conditions.len()
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let tests = format!(
        "namespace ba_pz_characters\n{}{}{}",
        events_test(),
        caller_test(),
        sort_test()
    );
    fs::write(output.join("action_context_test.blood"), tests)
}
