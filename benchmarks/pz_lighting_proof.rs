//! Compare lighting state construction, swapping and session queries with the
//! pinned implementation. The crate is copied into this oracle so private
//! session fields can be seeded and inspected without changing pz-rs.

#[path = "pz_lighting_proof/lighting_copy.rs"]
pub mod lighting_copy;

use lighting_copy::session::{LightingError, LightingSession};
use lighting_copy::state::LightingState;
use lighting_copy::world::Chunk;
use std::fmt::Write;
use std::fs;
use std::path::Path;

fn bool_result(out: &mut String, call: &str, expected: bool) {
    writeln!(
        out,
        "    assert (try {call}).ok() == Option<bool>.Some({expected})"
    )
    .unwrap();
}

fn i32_result(out: &mut String, call: &str, expected: i32) {
    writeln!(
        out,
        "    assert (try {call}).ok() == Option<i32>.Some({expected})"
    )
    .unwrap();
}

fn unit_result(out: &mut String, call: &str) {
    writeln!(
        out,
        "    assert match (try {call}) {{ .Ok(_) => true, .Err(_) => false }}"
    )
    .unwrap();
}

fn error_result(out: &mut String, call: &str, expected: LightingError) {
    let (variant, message) = match expected {
        LightingError::IllegalArgument(message) => ("IllegalArgument", message),
        LightingError::IllegalState(message) => ("IllegalState", message),
    };
    writeln!(
        out,
        "    assert match (try {call}) {{ .Err(e) => match e.value {{ .{variant} {{ field0: m }} => m == {message:?}, _ => false }}, _ => false }}"
    )
    .unwrap();
}

fn session_zero() -> &'static str {
    r#"fn lightingZeroSession() -> LightingSession {
    LightingSession { states: [Option<LightingState>.None, Option<LightingState>.None, Option<LightingState>.None, Option<LightingState>.None], current: Option<u64>.None, cur_chunk: Option<u64>.None, cur_level: Option<i32>.None, cur_square: Option<u32>.None, globals: Globals { lights: [], light_ids: [], active_lights: [], removed_lights: [], free_lights: [], room_lights: [], room_light_ids: [], active_room_lights: [], removed_room_lights: [], free_room_lights: [], torches: [], torch_list: [], free_torches: [], rgb_mod: [0.0f32, 0.0f32, 0.0f32] }, dark_step: 0.0f32 }
}
"#
}

fn constructor_test() -> String {
    let mut out = String::from("namespace ba_pz_lighting\n");
    out.push_str("test \"LightingState constructor fields\" {\n");
    for (case, args) in [(0, 1, 2, 1, 1), (3, -2, 5, 2, 3), (1, 0, -1, 0, 2)]
        .into_iter()
        .enumerate()
    {
        let (player, cx, cy, w, h) = args;
        let st = LightingState::new(player, cx, cy, w, h);
        writeln!(
            out,
            "    let st{case} = state__LightingState_new({player}, {cx}, {cy}, {w}, {h})"
        )
        .unwrap();
        for (field, value) in [
            ("player", st.player),
            ("ox", st.ox),
            ("oy", st.oy),
            ("w", st.w),
            ("h", st.h),
            ("max_level", st.max_level),
            ("min_level", st.min_level),
            ("frames", st.frames),
            ("update_counter", st.update_counter),
        ] {
            writeln!(out, "    assert st{case}.{field} == {value}").unwrap();
        }
        for (field, value) in [
            ("dirty_global", st.dirty_global),
            ("lights_changed", st.lights_changed),
            ("done", st.done),
            ("work", st.work),
            ("cache_cleared", st.cache_cleared),
            ("temp_lights_changed", st.temp_lights_changed),
            ("in_update_light_source", st.in_update_light_source),
        ] {
            writeln!(out, "    assert st{case}.{field} == {value}").unwrap();
        }
        writeln!(out, "    assert st{case}.sky == {}u32", st.sky).unwrap();
        writeln!(
            out,
            "    assert st{case}.light_source_update.to_bits() == {}u32",
            st.light_source_update.to_bits()
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.time == [{}u64, {}u64]",
            st.time[0], st.time[1]
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.last_square == {:?}",
            st.last_square
        )
        .unwrap();
        for (field, value) in [
            ("los", st.los.len()),
            ("front", st.front.len()),
            ("back", st.back.len()),
            ("torch_cells", st.torch_cells.len()),
            ("visible_rooms", st.visible_rooms.len()),
            ("visible_rooms_work", st.visible_rooms_work.len()),
            ("squares", st.squares.len()),
            ("free_squares", st.free_squares.len()),
        ] {
            writeln!(out, "    assert st{case}.{field}.len() == {value}u64").unwrap();
        }
        writeln!(
            out,
            "    assert st{case}.chr.is_none() == {}",
            st.chr.is_none()
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.chr_square.is_none() == {}",
            st.chr_square.is_none()
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.seed_order.is_none() == {}",
            st.seed_order.is_none()
        )
        .unwrap();
        writeln!(out, "    assert st{case}.map.x == {}", st.map.x).unwrap();
        writeln!(out, "    assert st{case}.map.y == {}", st.map.y).unwrap();
        writeln!(out, "    assert st{case}.map.w == {}", st.map.w).unwrap();
        writeln!(out, "    assert st{case}.map.h == {}", st.map.h).unwrap();
        writeln!(
            out,
            "    assert st{case}.map.chunks.len() == {}u64",
            st.map.chunks.len()
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.map.done.len() == {}u64",
            st.map.done.len()
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.map.full_dirty == {}",
            st.map.full_dirty
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.front[32].ox == {}",
            st.front[32].ox
        )
        .unwrap();
        writeln!(
            out,
            "    assert st{case}.front[32].oy == {}",
            st.front[32].oy
        )
        .unwrap();
        writeln!(out, "    assert st{case}.back[32].ox == {}", st.back[32].ox).unwrap();
        writeln!(out, "    assert st{case}.back[32].oy == {}", st.back[32].oy).unwrap();
        writeln!(
            out,
            "    assert st{case}.front[32].data.is_none() == {}",
            st.front[32].data.is_none()
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

fn swap_test() -> String {
    let mut st = LightingState::new(2, 3, 4, 1, 2);
    st.min_level = 30;
    st.max_level = 34;
    for z in [29usize, 30, 33, 34] {
        st.front[z].ox = 1000 + z as i32;
        st.front[z].oy = 1100 + z as i32;
        st.back[z].ox = 2000 + z as i32;
        st.back[z].oy = 2100 + z as i32;
    }
    st.visible_rooms.insert(4);
    st.visible_rooms_work.extend([9, 2, 7]);
    st.update_counter = 41;
    st.done = true;
    let mut first = Chunk::new(3, 4);
    first.done = true;
    let second = Chunk::new(3, 5);
    st.map.chunks[0] = Some(Box::new(first));
    st.map.chunks[1] = Some(Box::new(second));
    st.swap_results();

    let mut out = String::from("namespace ba_pz_lighting\n");
    out.push_str("test \"LightingState swap results and counters\" {\n");
    out.push_str(
        r#"    let st = state__LightingState_new(2, 3, 4, 1, 2)
    st.min_level = 30
    st.max_level = 34
    st.front[29].ox = 1029
    st.front[29].oy = 1129
    st.back[29].ox = 2029
    st.back[29].oy = 2129
    st.front[30].ox = 1030
    st.front[30].oy = 1130
    st.back[30].ox = 2030
    st.back[30].oy = 2130
    st.front[33].ox = 1033
    st.front[33].oy = 1133
    st.back[33].ox = 2033
    st.back[33].oy = 2133
    st.front[34].ox = 1034
    st.front[34].oy = 1134
    st.back[34].ox = 2034
    st.back[34].oy = 2134
    st.visible_rooms = [4u64]
    st.visible_rooms_work = [2u64, 7u64, 9u64]
    st.update_counter = 41
    st.done = true
    let chunk0 = world__Chunk_new(3, 4)
    chunk0.done = true
    let chunk1 = world__Chunk_new(3, 5)
    st.map.chunks[0] = Option<Chunk>.Some(chunk0)
    st.map.chunks[1] = Option<Chunk>.Some(chunk1)
    state__LightingState_swap_results(mut st)
"#,
    );
    for z in [29usize, 30, 33, 34] {
        for side in ["front", "back"] {
            writeln!(
                out,
                "    assert st.{side}[{z}].ox == {}",
                match side {
                    "front" => st.front[z].ox,
                    _ => st.back[z].ox,
                }
            )
            .unwrap();
            writeln!(
                out,
                "    assert st.{side}[{z}].oy == {}",
                match side {
                    "front" => st.front[z].oy,
                    _ => st.back[z].oy,
                }
            )
            .unwrap();
        }
    }
    writeln!(
        out,
        "    assert st.visible_rooms.len() == {}u64",
        st.visible_rooms.len()
    )
    .unwrap();
    for (index, value) in st.visible_rooms.iter().enumerate() {
        writeln!(out, "    assert st.visible_rooms[{index}] == {value}u64").unwrap();
    }
    writeln!(
        out,
        "    assert st.visible_rooms_work.len() == {}u64",
        st.visible_rooms_work.len()
    )
    .unwrap();
    writeln!(out, "    assert st.update_counter == {}", st.update_counter).unwrap();
    writeln!(out, "    assert st.done == {}", st.done).unwrap();
    for (index, value) in st.map.done.iter().enumerate() {
        writeln!(out, "    assert st.map.done[{index}] == {value}u8").unwrap();
    }

    for (name, initial) in [("wrap", i32::MAX), ("minus_two", -2), ("minus_one", -1)] {
        let mut rust = LightingState::new(0, 0, 0, 1, 1);
        rust.update_counter = initial;
        rust.swap_results();
        writeln!(
            out,
            "    let {name} = state__LightingState_new(0, 0, 0, 1, 1)"
        )
        .unwrap();
        writeln!(out, "    {name}.update_counter = {initial}").unwrap();
        writeln!(out, "    state__LightingState_swap_results(mut {name})").unwrap();
        writeln!(
            out,
            "    assert {name}.update_counter == {}",
            rust.update_counter
        )
        .unwrap();
    }
    out.push_str("}\n");
    out
}

fn session_begin_test() -> String {
    let mut rust = LightingSession::default();
    let mut out = String::from("namespace ba_pz_lighting\n");
    out.push_str(session_zero());
    out.push_str("test \"session begin update state and errors\" {\n");
    out.push_str("    let s = lightingZeroSession()\n");
    i32_result(
        &mut out,
        "session__LightingSession_get_visible_room_count_2(s, 0)",
        rust.get_visible_room_count(0).unwrap(),
    );
    i32_result(
        &mut out,
        "session__LightingSession_state_update_counter_2(s, 0)",
        rust.state_update_counter(0).unwrap(),
    );
    error_result(
        &mut out,
        "session__LightingSession_get_visible_room_count_2(s, -1)",
        rust.get_visible_room_count(-1).unwrap_err(),
    );
    error_result(
        &mut out,
        "session__LightingSession_get_visible_room_count_2(s, 4)",
        rust.get_visible_room_count(4).unwrap_err(),
    );
    error_result(
        &mut out,
        "session__LightingSession_state_update_counter_2(s, -1)",
        rust.state_update_counter(-1).unwrap_err(),
    );

    rust.state_begin_update(0, 1, 2, 1, 1).unwrap();
    unit_result(
        &mut out,
        "session__LightingSession_state_begin_update_2(mut s, 0, 1, 2, 1, 1)",
    );
    writeln!(
        out,
        "    assert s.current == Option<u64>.Some({})",
        rust.oracle_current().unwrap()
    )
    .unwrap();
    let state = rust.oracle_state(0).unwrap();
    writeln!(out, "    assert match s.states[0] {{ .Some(x) => x.player == {} && x.ox == {} && x.oy == {} && x.w == {} && x.h == {}, .None => false }}", state.player, state.ox, state.oy, state.w, state.h).unwrap();
    i32_result(
        &mut out,
        "session__LightingSession_state_update_counter_2(s, 0)",
        rust.state_update_counter(0).unwrap(),
    );
    error_result(
        &mut out,
        "session__LightingSession_state_begin_update_2(mut s, 0, 1, 2, 1, 1)",
        rust.state_begin_update(0, 1, 2, 1, 1).unwrap_err(),
    );
    error_result(
        &mut out,
        "session__LightingSession_state_begin_update_2(mut s, -1, 1, 2, 1, 1)",
        rust.state_begin_update(-1, 1, 2, 1, 1).unwrap_err(),
    );
    out.push_str("}\n");
    out
}

fn session_queries_test() -> String {
    let mut st = LightingState::new(0, 1, 1, 1, 1);
    st.front[32].data_mut(st.w, st.h).vis[0] = 7;
    st.front[32].data_mut(st.w, st.h).vis[1] = 2;
    st.front[32].data_mut(st.w, st.h).dirty[0] = 1;
    st.front[32].data_mut(st.w, st.h).dirty[1] = 0;
    st.map.done[0] = 1;
    st.visible_rooms.extend([9, 2, 7]);
    st.update_counter = 17;
    let mut rust = LightingSession::default();
    rust.oracle_put_state(0, st);

    let mut out = String::from("namespace ba_pz_lighting\n");
    out.push_str("test \"session visibility dirty rooms and update counter\" {\n");
    out.push_str(
        r#"    let st = state__LightingState_new(0, 1, 1, 1, 1)
    let data = results__ResultData_new(8, 8)
    data.vis[0] = 7u8
    data.vis[1] = 2u8
    data.dirty[0] = 1u8
    data.dirty[1] = 0u8
    st.front[32].data = Option<ResultData>.Some(data)
    st.map.done[0] = 1u8
    st.visible_rooms = [2u64, 7u64, 9u64]
    st.update_counter = 17
    let s = lightingZeroSession()
    s.states[0] = Option<LightingState>.Some(st)
"#,
    );
    for x in [8, 9] {
        for bit in [1u8, 2, 4] {
            bool_result(
                &mut out,
                &format!("session__LightingSession_vis_bit(s, 0, {x}, 8, 32, {bit}u8)"),
                rust.oracle_vis_bit(0, x, 8, 32, bit).unwrap(),
            );
        }
        for (method, expected) in [
            ("get_seen", rust.get_seen(0, x, 8, 32)),
            ("get_can_see", rust.get_can_see(0, x, 8, 32)),
            ("get_could_see", rust.get_could_see(0, x, 8, 32)),
        ] {
            bool_result(
                &mut out,
                &format!("session__LightingSession_{method}(s, 0, {x}, 8, 32)"),
                expected.unwrap(),
            );
        }
    }
    for (x, z) in [(7, 32), (8, 64)] {
        bool_result(
            &mut out,
            &format!("session__LightingSession_get_seen(s, 0, {x}, 8, {z})"),
            rust.get_seen(0, x, 8, z).unwrap(),
        );
    }
    for (player, x) in [(0, 8), (0, 9), (1, 8), (0, 7)] {
        bool_result(
            &mut out,
            &format!("session__LightingSession_get_square_dirty_2(s, {player}, {x}, 8, 32)"),
            rust.get_square_dirty(player, x, 8, 32).unwrap(),
        );
    }
    i32_result(
        &mut out,
        "session__LightingSession_get_visible_room_count_2(s, 0)",
        rust.get_visible_room_count(0).unwrap(),
    );
    i32_result(
        &mut out,
        "session__LightingSession_get_visible_room_count_2(s, 1)",
        rust.get_visible_room_count(1).unwrap(),
    );
    i32_result(
        &mut out,
        "session__LightingSession_state_update_counter_2(s, 0)",
        rust.state_update_counter(0).unwrap(),
    );
    error_result(
        &mut out,
        "session__LightingSession_vis_bit(s, 4, 8, 8, 32, 1u8)",
        rust.oracle_vis_bit(4, 8, 8, 32, 1).unwrap_err(),
    );
    error_result(
        &mut out,
        "session__LightingSession_get_square_dirty_2(s, 4, 8, 8, 32)",
        rust.get_square_dirty(4, 8, 8, 32).unwrap_err(),
    );
    out.push_str("}\n");

    // The full-dirty map bit is ORed into a clean square only when the chunk is done.
    let mut full = LightingState::new(0, 1, 1, 1, 1);
    full.front[32].data_mut(full.w, full.h).dirty[1] = 0;
    full.map.done[0] = 1;
    full.map.full_dirty = true;
    let mut rust_full = LightingSession::default();
    rust_full.oracle_put_state(0, full);
    assert!(rust_full.get_square_dirty(0, 9, 8, 32).unwrap());
    out.push_str("test \"session full dirty square\" {\n");
    out.push_str(
        r#"    let st = state__LightingState_new(0, 1, 1, 1, 1)
    let data = results__ResultData_new(8, 8)
    data.dirty[1] = 0u8
    st.front[32].data = Option<ResultData>.Some(data)
    st.map.done[0] = 1u8
    st.map.full_dirty = true
    let s = lightingZeroSession()
    s.states[0] = Option<LightingState>.Some(st)
    assert (try session__LightingSession_get_square_dirty_2(s, 0, 9, 8, 32)).ok() == Option<bool>.Some(true)
}
"#,
    );
    out
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    fs::write(
        output.join("lighting_constructor_test.blood"),
        constructor_test(),
    )?;
    fs::write(output.join("lighting_swap_test.blood"), swap_test())?;
    fs::write(
        output.join("lighting_session_test.blood"),
        session_begin_test()
            + &session_queries_test().replacen("namespace ba_pz_lighting\n", "", 1),
    )?;
    Ok(())
}
