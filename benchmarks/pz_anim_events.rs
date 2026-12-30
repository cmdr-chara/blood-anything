//! Rust-oracle comparisons for animation event construction and queueing.
use pz_anim::animator::{AdvancedAnimator, AnimEventRecord, LocalAnimEvent};
use pz_anim::animset::{AnimEvent, AnimEventTime};
use std::fmt::Write;
use std::path::Path;
use std::rc::Rc;

fn time_name(time: AnimEventTime) -> &'static str {
    match time {
        AnimEventTime::Percentage => "Percentage",
        AnimEventTime::Start => "Start",
        AnimEventTime::End => "End",
        AnimEventTime::Invalid => "Invalid",
    }
}

fn event_assertions(tests: &mut String, path: &str, event: &AnimEvent) {
    writeln!(tests, "    assert {path}.event_name == {:?}", event.event_name).unwrap();
    writeln!(
        tests,
        "    assert match {path}.time {{ .{} => true, _ => false }}",
        time_name(event.time)
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {path}.time_pc.to_bits() == {}u32",
        event.time_pc.to_bits()
    )
    .unwrap();
    match &event.parameter_value {
        Some(value) => writeln!(
            tests,
            "    assert match {path}.parameter_value {{ .Some(x) => x == {value:?}, .None => false }}"
        ),
        None => writeln!(tests, "    assert {path}.parameter_value.is_none()"),
    }
    .unwrap();
    assert!(matches!(&event.kind, pz_anim::animset::AnimEventKind::Plain));
    writeln!(tests, "    assert match {path}.kind {{ .Plain => true, _ => false }}").unwrap();
    match &event.parent_anim_node {
        Some(value) => writeln!(
            tests,
            "    assert match {path}.parent_anim_node {{ .Some(x) => x == {value:?}, .None => false }}"
        ),
        None => writeln!(tests, "    assert {path}.parent_anim_node.is_none()"),
    }
    .unwrap();
}

fn record_assertions(tests: &mut String, path: &str, record: &AnimEventRecord) {
    match &record.state_name {
        Some(value) => writeln!(
            tests,
            "    assert match {path}.state_name {{ .Some(x) => x == {value:?}, .None => false }}"
        ),
        None => writeln!(tests, "    assert {path}.state_name.is_none()"),
    }
    .unwrap();
    writeln!(tests, "    assert {path}.layer_depth == {}", record.layer_depth).unwrap();
    match record.track {
        Some(value) => writeln!(
            tests,
            "    assert match {path}.track {{ .Some(x) => x == {value}u32, .None => false }}"
        ),
        None => writeln!(tests, "    assert {path}.track.is_none()"),
    }
    .unwrap();
    event_assertions(tests, &format!("{path}.event"), &record.event);
}

fn named_events(tests: &mut String) {
    tests.push_str("test \"animation events named\" {\n");
    let cases = [
        ("", AnimEventTime::Percentage, 0.0),
        ("start", AnimEventTime::Start, 1.0),
        ("end", AnimEventTime::End, -2.5),
        ("é🙂", AnimEventTime::Invalid, 15.25),
    ];
    for (index, (name, time, time_pc)) in cases.into_iter().enumerate() {
        let event = AnimEvent::named(name, time, time_pc);
        writeln!(
            tests,
            "    let named{index} = animset__AnimEvent_named({name:?}, AnimEventTime.{}, f32.from_bits({}u32))",
            time_name(time),
            time_pc.to_bits()
        )
        .unwrap();
        event_assertions(tests, &format!("named{index}"), &event);
    }
    tests.push_str("}\n");
}

fn local_events(tests: &mut String) {
    tests.push_str("test \"local animation events\" {\n");
    let cases = [
        (LocalAnimEvent::ActiveAnimLooped, "ActiveAnimLooped"),
        (LocalAnimEvent::ActiveNonLoopedAnimFadeOut, "ActiveNonLoopedAnimFadeOut"),
        (LocalAnimEvent::ActiveAnimFinishing, "ActiveAnimFinishing"),
        (LocalAnimEvent::ActiveNonLoopedAnimFinished, "ActiveNonLoopedAnimFinished"),
        (LocalAnimEvent::NoAnimConditionsPass, "NoAnimConditionsPass"),
    ];
    for (index, (local, blood)) in cases.into_iter().enumerate() {
        let event = local.anim_event();
        writeln!(
            tests,
            "    let local{index} = animator__LocalAnimEvent_anim_event(LocalAnimEvent.{blood})"
        )
        .unwrap();
        event_assertions(tests, &format!("local{index}"), &event);
    }
    tests.push_str("}\n");
}

fn global_events(tests: &mut String) {
    let pre = AnimEventRecord {
        state_name: Some("coda€".to_string()),
        layer_depth: 2,
        track: Some(9),
        event: Rc::new(AnimEvent::named("pre🙂", AnimEventTime::Start, 0.25)),
    };
    let mut animator = AdvancedAnimator::new();
    animator.events.push(pre.clone());
    let initial_len = animator.events.len();
    animator.invoke_global_anim_event("é🙂");
    let after_first = animator.events.len();
    animator.invoke_global_anim_event("");
    let records = animator.events.clone();

    tests.push_str("test \"global animation event queue\" {\n");
    writeln!(
        tests,
        "    let pre_event = animset__AnimEvent_named({:?}, AnimEventTime.{}, f32.from_bits({}u32))",
        pre.event.event_name.as_str(),
        time_name(pre.event.time),
        pre.event.time_pc.to_bits()
    )
    .unwrap();
    event_assertions(tests, "pre_event", &pre.event);
    writeln!(
        tests,
        "    let pre = AnimEventRecord {{ state_name: .Some({:?}), layer_depth: {}, track: .Some({}u32), event: pre_event }}",
        pre.state_name.as_deref().unwrap(),
        pre.layer_depth,
        pre.track.unwrap()
    )
    .unwrap();
    tests.push_str("    let animator = AdvancedAnimatorView { anim_set: .None, root: 0u32, root_state: .None, set_flag_counters: [], events: [pre], sub_layers: 0u64 }\n");
    writeln!(tests, "    assert animator.events.len() == {initial_len}u64").unwrap();
    tests.push_str("    animator__AdvancedAnimator_invoke_global_anim_event(mut animator, \"é🙂\")\n");
    writeln!(tests, "    assert animator.events.len() == {after_first}u64").unwrap();
    tests.push_str("    animator__AdvancedAnimator_invoke_global_anim_event(mut animator, \"\")\n");
    writeln!(tests, "    assert animator.events.len() == {}u64", records.len()).unwrap();
    for (index, record) in records.iter().enumerate() {
        record_assertions(tests, &format!("animator.events[{index}]"), record);
    }
    tests.push_str("}\n");
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_anim\n");
    named_events(&mut tests);
    local_events(&mut tests);
    global_events(&mut tests);
    std::fs::write(output.join("anim_events_test.blood"), tests)
}
