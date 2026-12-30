//! Differential proofs for the extracted hearing/listener range methods.

mod extracted_hearing {
    include!("hearing_players_struct_extracted.rs");
    include!("hearing_players_impl_extracted.rs");

    pub struct FrameSimProbe {
        hearing_players: HearingPlayers,
    }
    include!("frame_listener_impl_extracted.rs");

    pub struct PlayerSimProbe<'a>(&'a FrameSimProbe);
    include!("player_listener_impl_extracted.rs");

    pub const PLAYERS: usize = pz_lua_api::bind_players::MAX_PLAYERS;

    pub fn hearing(slots: [Option<(f32, f32)>; PLAYERS]) -> HearingPlayers {
        HearingPlayers(slots)
    }

    pub fn evaluate(
        slots: [Option<(f32, f32)>; PLAYERS],
        x: f32,
        y: f32,
        range: f32,
    ) -> (bool, bool, bool) {
        let direct = hearing(slots).in_range(x, y, range);
        let frame = FrameSimProbe {
            hearing_players: hearing(slots),
        };
        let frame_result = frame.is_listener_in_range(x, y, range);
        let player = PlayerSimProbe(&frame);
        let player_result = player.is_listener_in_range(x, y, range);
        (direct, frame_result, player_result)
    }
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    slots: [Option<(u32, u32)>; extracted_hearing::PLAYERS],
    x: u32,
    y: u32,
    range: u32,
}

fn bits(value: f32) -> u32 {
    value.to_bits()
}

fn case(
    name: &'static str,
    slots: [Option<(f32, f32)>; extracted_hearing::PLAYERS],
    x: f32,
    y: f32,
    range: f32,
) -> Case {
    Case {
        name,
        slots: slots.map(|slot| slot.map(|(px, py)| (bits(px), bits(py)))),
        x: bits(x),
        y: bits(y),
        range: bits(range),
    }
}

fn cases() -> Vec<Case> {
    let none = [None, None, None, None];
    let origin = [Some((0.0, 0.0)), None, None, None];
    vec![
        case("empty finite", none, 0.0, 0.0, 10.0),
        case("empty nan range", none, 0.0, 0.0, f32::NAN),
        case("empty infinite range", none, 0.0, 0.0, f32::INFINITY),
        case("exact boundary", origin, 3.0, 4.0, 5.0),
        case(
            "just inside boundary",
            origin,
            3.0,
            4.0,
            f32::from_bits(0x40a00001),
        ),
        case(
            "just outside boundary",
            origin,
            3.0,
            4.0,
            f32::from_bits(0x409fffff),
        ),
        case("negative range boundary", origin, 3.0, 4.0, -5.0),
        case("negative range inside", origin, 3.0, 4.0, -5.1),
        case("zero range", origin, 0.0, 0.0, 0.0),
        case("nan x", origin, f32::NAN, 4.0, 6.0),
        case("nan y", origin, 3.0, f32::NAN, 6.0),
        case("nan range", origin, 3.0, 4.0, f32::NAN),
        case(
            "nan player then valid player",
            [Some((f32::NAN, 0.0)), Some((3.0, 4.0)), None, None],
            3.0,
            4.0,
            1.0,
        ),
        case(
            "none slots before valid player",
            [None, None, Some((2.0, 2.0)), None],
            2.5,
            2.5,
            1.0,
        ),
        case(
            "all slots only last in range",
            [
                Some((100.0, 100.0)),
                Some((-100.0, 100.0)),
                Some((100.0, -100.0)),
                Some((7.0, 8.0)),
            ],
            7.5,
            8.5,
            2.0,
        ),
        case(
            "finite point infinite range",
            origin,
            3.0,
            4.0,
            f32::INFINITY,
        ),
        case(
            "infinite x infinite range",
            origin,
            f32::INFINITY,
            4.0,
            f32::INFINITY,
        ),
        case(
            "infinite player finite range",
            [Some((f32::INFINITY, 0.0)), None, None, None],
            3.0,
            4.0,
            10.0,
        ),
        case(
            "subnormal offsets",
            [Some((f32::from_bits(1), -0.0)), None, None, None],
            -0.0,
            f32::from_bits(2),
            0.5,
        ),
        case(
            "large finite overflow comparison",
            origin,
            f32::MAX,
            0.0,
            f32::MAX,
        ),
        case(
            "negative zero coordinates",
            [Some((-0.0, -0.0)), None, None, None],
            0.0,
            -0.0,
            0.1,
        ),
    ]
}

fn render_float(bits: u32) -> String {
    format!("f32.from_bits({bits}u32)")
}

fn render_slot(slot: Option<(u32, u32)>) -> String {
    match slot {
        Some((x, y)) => format!(
            "Option<(f32, f32)>.Some(({}, {}))",
            render_float(x),
            render_float(y)
        ),
        None => "Option<(f32, f32)>.None".to_string(),
    }
}

fn emit_case(out: &mut String, case: Case) {
    let slots = case.slots;
    let x = f32::from_bits(case.x);
    let y = f32::from_bits(case.y);
    let range = f32::from_bits(case.range);
    let runtime_slots =
        slots.map(|slot| slot.map(|(px, py)| (f32::from_bits(px), f32::from_bits(py))));
    let (direct, frame, player) = extracted_hearing::evaluate(runtime_slots, x, y, range);
    assert_eq!(direct, frame, "{} frame mismatch", case.name);
    assert_eq!(direct, player, "{} player mismatch", case.name);

    out.push_str(&format!("test \"hearing {}\" {{\n", case.name));
    out.push_str("    let hp = baHearing(\n");
    for slot in slots {
        out.push_str(&format!("        {},\n", render_slot(slot)));
    }
    out.push_str("    )\n");
    let args = format!(
        "{}, {}, {}",
        render_float(case.x),
        render_float(case.y),
        render_float(case.range)
    );
    out.push_str(&format!(
        "    assert ba_pz_lua_api.bind_audio__environment__HearingPlayers_in_range(hp.clone(), {args}) == {direct}\n"
    ));
    out.push_str("    let frame = baFrame(move hp)\n");
    out.push_str(&format!(
        "    assert sim__FrameSim_is_listener_in_range(frame.clone(), {args}) == {frame}\n"
    ));
    out.push_str("    let player = PlayerSimView { field0: frame }\n");
    out.push_str(&format!(
        "    assert sim__PlayerSim_____is_listener_in_range(player, {args}) == {player}\n"
    ));
    out.push_str("}\n\n");
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let mut blood = String::from(
        r#"namespace ba_pz_engine

fn baHearing(slot0: Option<(f32, f32)>, slot1: Option<(f32, f32)>, slot2: Option<(f32, f32)>, slot3: Option<(f32, f32)>) -> ba_pz_lua_api.HearingPlayers {
    ba_pz_lua_api.HearingPlayers { field0: [slot0, slot1, slot2, slot3] }
}

fn baFrame(move hp: ba_pz_lua_api.HearingPlayers) -> FrameSimView {
    FrameSimView {
        hearing_players: hp,
        zomboid_globals: ba_pz_characters.character__context__ZomboidGlobals_default(),
        debug: false,
        game_mode: "",
        multiplier: 1.0f32,
        true_multiplier: 1.0f32,
        minutes_per_day: 1.0f32,
        minutes: 0,
        world_age_hours: 0.0f64,
        calendar_millis: 0,
        realworld_seconds: 0.0f32,
        lock_fps: 0,
    }
}

"#,
    );
    for case in cases() {
        emit_case(&mut blood, case);
    }
    std::fs::write(output.join("hearing_test.blood"), blood)
}
