// Include at the end of live_match/observation.rs in a copy of engine so the
// probe has access to the private observation fields. Run the single test.
#[test]
fn compare_touchline() {
    use crate::ai::{AiProfile, takes_stock};
    use std::{fmt::Write, fs};

    let team = TeamData {
        id: "h".into(),
        name: "Home".into(),
        formation: "4-4-2".into(),
        play_style: crate::types::PlayStyle::Balanced,
        players: Vec::new(),
        tactics: Default::default(),
    };
    let mut out = String::from("namespace baport\n");
    for experience in [0, 39, 40, 69, 70, 100] {
        let profile = AiProfile {
            experience,
            ..Default::default()
        };
        writeln!(out, "test \"experience {experience}\" {{").unwrap();
        out.push_str(
            r#"
    let tactics = TacticsConfig {
        pressing_intensity: .Medium, defensive_line: .Medium, width: .Normal,
        build_up_style: .Mixed, marking_style: .Zonal, tempo: .Direct,
        defensive_shape: .Normal, counter_press_duration: .None, break_speed: .Medium
    }
    let team = TeamData { id: "h", name: "Home", formation: "4-4-2",
        play_style: .Balanced, players: [], tactics: tactics }
    let obs = AiObservation {
        phase: .SecondHalf, minute: 0, side: .Home, goal_diff: 0, subs_made: 0,
        max_subs: 5, team: team, bench: [], sent_off: Set.new(), substitutions: [],
        pressure_ticks: 0, goal_this_minute: false, conceded_this_minute: false,
        dismissal_this_minute: false, keeper_on_pitch: true, conditions: Map.new()
    }
    let profile = ai__AiProfile_default()
"#,
        );
        writeln!(out, "    profile.experience = {experience}").unwrap();
        for minute in [59, 60, 61, 69, 70, 71, 79, 80, 81, 112, 113, 114] {
            let obs = AiObservation {
                phase: MatchPhase::SecondHalf,
                minute,
                side: Side::Home,
                goal_diff: 0,
                subs_made: 0,
                max_subs: 5,
                team: &team,
                bench: &[],
                sent_off: &HashSet::new(),
                substitutions: &[],
                pressure_ticks: 0,
                goal_this_minute: false,
                conceded_this_minute: false,
                dismissal_this_minute: false,
                keeper_on_pitch: true,
                conditions: &Default::default(),
            };
            let expected = takes_stock(&obs, &profile);
            writeln!(out, "    obs.minute = {minute}").unwrap();
            writeln!(out, "    assert takes_stock(obs, profile) == {expected}").unwrap();
        }
        out.push_str("}\n");
    }
    fs::write(std::env::var("BA_OBSERVATIONS").unwrap(), out).unwrap();
}
