//! Rust-oracle proofs for pinned pz-lighting level-range helpers.
//!
//! Run `pz_lighting_levels.sh` first, include this file as
//! `mod pz_lighting_levels;`, then invoke
//! `pz_lighting_levels::generate(output)?`. The generated constructor probes
//! reuse `render_value` from `pz_private_state.rs`.

#[path = "lighting_levels_extracted.rs"]
mod lighting_levels_extracted;

use crate::pz_private_state::render_value;
use lighting_levels_extracted::{set_min_max_level_oracle, Chunk, ChunkLevel};
use pz_lighting::{Character, LightingSession};
use std::fmt::Write;
use std::path::Path;

type LevelEntries = Vec<(usize, u32)>;

struct Case {
    name: &'static str,
    initial_min: i32,
    initial_max: i32,
    levels: Vec<(i32, LevelEntries)>,
    call_min: i32,
    call_max: i32,
}

fn level(entries: &[(usize, u32)]) -> ChunkLevel {
    let mut level = [None; 64];
    for &(index, id) in entries {
        level[index] = Some(id);
    }
    level
}

fn chunk_from_spec(case: &Case) -> Chunk {
    let mut chunk = Chunk::new(7, -3);
    chunk.min = case.initial_min;
    chunk.max = case.initial_max;
    chunk.levels = (case.initial_min..=case.initial_max)
        .map(|z| {
            case.levels
                .iter()
                .find(|(level_z, _)| *level_z == z)
                .map_or([None; 64], |(_, entries)| level(entries))
        })
        .collect();
    chunk
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "grow_keep",
            initial_min: 32,
            initial_max: 33,
            levels: vec![
                (32, vec![(0, 101), (63, 102)]),
                (33, vec![(5, 201)]),
            ],
            call_min: 31,
            call_max: 34,
        },
        Case {
            name: "shrink_drop_edges",
            initial_min: 31,
            initial_max: 34,
            levels: vec![
                (31, vec![(0, 301), (9, 302), (63, 303)]),
                (32, vec![(1, 401)]),
                (33, vec![(2, 501)]),
                (34, vec![(3, 601), (20, 602)]),
            ],
            call_min: 32,
            call_max: 33,
        },
        Case {
            name: "shift_drop_all",
            initial_min: 32,
            initial_max: 33,
            levels: vec![(32, vec![(4, 701)]), (33, vec![(6, 801)])],
            call_min: 40,
            call_max: 41,
        },
        Case {
            name: "same_noop",
            initial_min: 32,
            initial_max: 32,
            levels: vec![(32, vec![(0, 901), (63, 902)])],
            call_min: 32,
            call_max: 32,
        },
        Case {
            name: "reverse_empty",
            initial_min: 32,
            initial_max: 32,
            levels: vec![(32, vec![(0, 1001), (63, 1002)])],
            call_min: 35,
            call_max: 34,
        },
        Case {
            name: "signed_levels",
            initial_min: -1,
            initial_max: 1,
            levels: vec![
                (-1, vec![(8, 1101)]),
                (0, vec![(16, 1201)]),
                (1, vec![(24, 1301)]),
            ],
            call_min: 0,
            call_max: 0,
        },
    ]
}

fn empty_level_literal() -> String {
    format!(
        "[{}]",
        vec!["Option<u32>.None"; 64].join(", ")
    )
}

fn emit_chunk_setup(test: &mut String, case: &Case) {
    let prefix = case.name;
    writeln!(test, "    let {prefix}_levels: Vec<[Option<u32>; 64]> = []").unwrap();
    for z in case.initial_min..=case.initial_max {
        let index = z - case.initial_min;
        let level_var = format!("{prefix}_level{index}");
        writeln!(test, "    let {level_var} = empty_lighting_level()").unwrap();
        if let Some((_, entries)) = case.levels.iter().find(|(level_z, _)| *level_z == z) {
            for &(cell, id) in entries {
                writeln!(
                    test,
                    "    {level_var}[{cell}] = Option<u32>.Some({id}u32)"
                )
                .unwrap();
            }
        }
        writeln!(test, "    {prefix}_levels.push({level_var})").unwrap();
    }
    writeln!(
        test,
        "    let {prefix} = Chunk {{ wx: 7i32, wy: -3i32, min: {}i32, max: {}i32, levels: {prefix}_levels, fresh: true, light_touched: false, done: false }}",
        case.initial_min, case.initial_max
    )
    .unwrap();
}

fn emit_option_assert(test: &mut String, access: String, expected: Option<u32>) {
    if let Some(id) = expected {
        writeln!(
            test,
            "    assert match {access} {{ .Some(got) => got == {id}u32, .None => false }}"
        )
        .unwrap();
    } else {
        writeln!(
            test,
            "    assert match {access} {{ .Some(_) => false, .None => true }}"
        )
        .unwrap();
    }
}

fn emit_chunk_asserts(test: &mut String, case: &Case, expected: &Chunk, freed: &[u32]) {
    let prefix = case.name;
    writeln!(test, "    assert {prefix}.wx == {}i32", expected.wx).unwrap();
    writeln!(test, "    assert {prefix}.wy == {}i32", expected.wy).unwrap();
    writeln!(test, "    assert {prefix}.min == {}i32", expected.min).unwrap();
    writeln!(test, "    assert {prefix}.max == {}i32", expected.max).unwrap();
    writeln!(
        test,
        "    assert {prefix}.levels.len() == {}u64",
        expected.levels.len()
    )
    .unwrap();
    writeln!(test, "    assert {prefix}.fresh == {}", expected.fresh).unwrap();
    writeln!(
        test,
        "    assert {prefix}.light_touched == {}",
        expected.light_touched
    )
    .unwrap();
    writeln!(test, "    assert {prefix}.done == {}", expected.done).unwrap();
    for (level_index, level) in expected.levels.iter().enumerate() {
        let occupied: Vec<usize> = level
            .iter()
            .enumerate()
            .filter_map(|(index, value)| value.map(|_| index))
            .collect();
        for &index in &occupied {
            emit_option_assert(
                test,
                format!("{prefix}.levels[{level_index}][{index}]"),
                level[index],
            );
        }
        for index in [0usize, 1, 7, 8, 32, 63] {
            if !occupied.contains(&index) {
                emit_option_assert(
                    test,
                    format!("{prefix}.levels[{level_index}][{index}]"),
                    None,
                );
            }
        }
    }
    writeln!(
        test,
        "    assert {prefix}_freed.len() == {}u64",
        freed.len()
    )
    .unwrap();
    for (index, id) in freed.iter().enumerate() {
        writeln!(test, "    assert {prefix}_freed[{index}] == {id}u32").unwrap();
    }
}

fn blood_type<'a>(types: &'a str, plain: &'a str, view: &'a str) -> &'a str {
    if types.contains(&format!("pub struct {plain} {{")) {
        plain
    } else {
        view
    }
}

fn session_with_done(player: i32, update: bool) -> LightingSession {
    let mut session = LightingSession::new();
    session
        .state_begin_update(player, 0, 0, 0, 0)
        .expect("state begin");
    session
        .player_set(Character::default())
        .expect("player set");
    session.state_end_update().expect("state end");
    if update {
        session.do_lighting_update(0, true);
    }
    session
}


pub fn generate(output: &Path) -> std::io::Result<()> {
    let workspace_types = output.join("pz_lighting/mod.blood");
    let type_file = if workspace_types.exists() {
        workspace_types
    } else {
        output.join("port.blood")
    };
    let types = std::fs::read_to_string(type_file)?;
    let session_ty = blood_type(&types, "LightingSession", "LightingSessionView");
    let state_ty = blood_type(&types, "LightingState", "LightingStateView");
    let empty_session = render_value(&types, session_ty, &[], "session");
    let empty_state = render_value(&types, state_ty, &[], "state");

    let mut test = String::from("namespace ba_pz_lighting\n");
    writeln!(
        test,
        "fn empty_lighting_level() -> [Option<u32>; 64] {{\n    {}\n}}\n",
        empty_level_literal()
    )
    .unwrap();
    writeln!(
        test,
        "fn oracle_empty_lighting_session() -> {session_ty} {{\n    {empty_session}\n}}\n"
    )
    .unwrap();
    writeln!(
        test,
        "fn oracle_empty_lighting_state() -> {state_ty} {{\n    {empty_state}\n}}\n"
    )
    .unwrap();

    test.push_str("test \"lighting min max levels\" {\n");
    for case in cases() {
        emit_chunk_setup(&mut test, &case);
        let mut expected = chunk_from_spec(&case);
        let mut freed = Vec::new();
        set_min_max_level_oracle(
            &mut expected,
            case.call_min,
            case.call_max,
            &mut freed,
        );
        writeln!(
            test,
            "    let {}_freed: Vec<u32> = []",
            case.name
        )
        .unwrap();
        writeln!(
            test,
            "    set_min_max_level(mut {}, {}i32, {}i32, mut {}_freed)",
            case.name, case.call_min, case.call_max, case.name
        )
        .unwrap();
        emit_chunk_asserts(&mut test, &case, &expected, &freed);
    }
    test.push_str("}\n");

    test.push_str("test \"lighting waiting for main\" {\n");
    let configs: [[Option<bool>; 4]; 5] = [
        [None, None, None, None],
        [Some(false), None, None, None],
        [Some(true), None, None, None],
        [None, None, None, Some(true)],
        [None, None, None, Some(false)],
    ];
    for (config_index, dones) in configs.iter().enumerate() {
        writeln!(
            test,
            "    let waiting_session{config_index} = oracle_empty_lighting_session()"
        )
        .unwrap();
        for (index, done) in dones.iter().enumerate() {
            if let Some(value) = done {
                writeln!(
                    test,
                    "    let waiting_state{config_index}_{index} = oracle_empty_lighting_state()"
                )
                .unwrap();
                if *value {
                    writeln!(test, "    waiting_state{config_index}_{index}.done = true").unwrap();
                }
                writeln!(
                    test,
                    "    waiting_session{config_index}.states[{index}] = Option<{state_ty}>.Some(waiting_state{config_index}_{index})"
                )
                .unwrap();
            }
        }
        let expected = match dones {
            [None, None, None, None] => LightingSession::new().waiting_for_main(),
            [Some(false), None, None, None] => session_with_done(0, false).waiting_for_main(),
            [Some(true), None, None, None] => session_with_done(0, true).waiting_for_main(),
            [None, None, None, Some(true)] => session_with_done(3, true).waiting_for_main(),
            [None, None, None, Some(false)] => session_with_done(3, false).waiting_for_main(),
            _ => unreachable!(),
        };
        writeln!(
            test,
            "    assert session__LightingSession_waiting_for_main(waiting_session{config_index}) == {expected}"
        )
        .unwrap();
    }
    test.push_str("}\n");

    std::fs::write(output.join("lighting_levels_test.blood"), test)
}
