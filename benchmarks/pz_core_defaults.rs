//! Rust-oracle proofs for defaultable pz-core state containers.
use pz_core::debug::{DebugLogCfgFile, DebugLogProfile, DebugType, LogSeverity};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

include!("number_map_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

fn vec_literal(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| q(value))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn prefilled_cfg() -> DebugLogCfgFile {
    let mut cfg = DebugLogCfgFile::default();
    let mut profile = DebugLogProfile::new("old é");
    profile.add_command("+General Warning");
    profile.add_command("-all");
    cfg.profiles.push(profile);
    cfg.aliases.push("ancêtre".into());
    cfg.alias_map.insert("ancêtre".into(), "old é+other".into());
    cfg.selected_profile = Some("old é".into());
    cfg
}

fn setup_cfg(tests: &mut String, var: &str, cfg: &DebugLogCfgFile) {
    let map_var = format!("{var}_aliases");
    writeln!(tests, "    let {map_var}: Map<str, str> = Map.new()").unwrap();
    for alias in &cfg.aliases {
        if let Some(command) = cfg.alias_map.get(alias) {
            writeln!(tests, "    {map_var}.insert({}, {})", q(alias), q(command)).unwrap();
        }
    }
    let profiles = cfg
        .profiles
        .iter()
        .map(|profile| {
            format!(
                "DebugLogProfile {{ name: {}, commands: {} }}",
                q(&profile.name),
                vec_literal(&profile.commands)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let aliases = vec_literal(&cfg.aliases);
    let selected = match &cfg.selected_profile {
        Some(name) => format!("Option<str>.Some({})", q(name)),
        None => "Option<str>.None".into(),
    };
    writeln!(
        tests,
        "    let {var} = DebugLogCfgFile {{ profiles: [{profiles}], aliases: {aliases}, alias_map: move {map_var}, selected_profile: {selected} }}"
    )
    .unwrap();
}

fn assert_map_value(tests: &mut String, path: &str, key: &str, expected: &str) {
    writeln!(
        tests,
        "    assert match (try {path}.get({})) {{ .Ok(v) => v == {}, .Err(_) => false }}",
        q(key),
        q(expected)
    )
    .unwrap();
}

fn assert_map_missing(tests: &mut String, path: &str, key: &str) {
    writeln!(
        tests,
        "    assert match (try {path}.get({})) {{ .Ok(_) => false, .Err(_) => true }}",
        q(key)
    )
    .unwrap();
}

fn assert_cfg_state(tests: &mut String, var: &str, cfg: &DebugLogCfgFile) {
    writeln!(
        tests,
        "    assert {var}.profiles.len() == {}u64",
        cfg.profiles.len()
    )
    .unwrap();
    for (index, profile) in cfg.profiles.iter().enumerate() {
        writeln!(
            tests,
            "    assert {var}.profiles[{index}].name == {}",
            q(&profile.name)
        )
        .unwrap();
        writeln!(
            tests,
            "    assert {var}.profiles[{index}].commands.len() == {}u64",
            profile.commands.len()
        )
        .unwrap();
        for (command_index, command) in profile.commands.iter().enumerate() {
            writeln!(
                tests,
                "    assert {var}.profiles[{index}].commands[{command_index}] == {}",
                q(command)
            )
            .unwrap();
        }
    }
    writeln!(
        tests,
        "    assert {var}.aliases.len() == {}u64",
        cfg.aliases.len()
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {var}.alias_map.len() == {}u64",
        cfg.alias_map.len()
    )
    .unwrap();
    for (index, alias) in cfg.aliases.iter().enumerate() {
        writeln!(tests, "    assert {var}.aliases[{index}] == {}", q(alias)).unwrap();
        if let Some(command) = cfg.alias_map.get(alias) {
            assert_map_value(tests, &format!("{var}.alias_map"), alias, command);
        }
    }
    if cfg.aliases.is_empty() {
        assert_map_missing(tests, &format!("{var}.alias_map"), "ancêtre");
    }
    match &cfg.selected_profile {
        Some(name) => writeln!(
            tests,
            "    assert match {var}.selected_profile {{ .Some(v) => v == {}, .None => false }}",
            q(name)
        )
        .unwrap(),
        None => writeln!(
            tests,
            "    assert match {var}.selected_profile {{ .Some(_) => false, .None => true }}"
        )
        .unwrap(),
    }
}

fn severity_literal(values: &[LogSeverity]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| format!("LogSeverity.{value:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn severity_cases() -> Vec<Vec<LogSeverity>> {
    let len = DebugType::VALUES.len();
    let all_off = vec![LogSeverity::Off; len];
    let mut mixed = vec![LogSeverity::Off; len];
    mixed[DebugType::General.ordinal()] = LogSeverity::Warning;
    mixed[DebugType::Radio.ordinal()] = LogSeverity::Noise;
    mixed[DebugType::AnimationRecorder.ordinal()] = LogSeverity::Error;
    let mut all_trace = vec![LogSeverity::Trace; len];
    all_trace[DebugType::Lua.ordinal()] = LogSeverity::Debug;
    vec![all_off, mixed, all_trace]
}

fn debug_clear(tests: &mut String) {
    tests.push_str("test \"debug config clear resets state\" {\n");
    let mut cfg = prefilled_cfg();
    setup_cfg(tests, "cfg", &cfg);
    cfg.clear();
    tests.push_str("    debug__DebugLogCfgFile_clear(mut cfg)\n");
    assert_cfg_state(tests, "cfg", &cfg);
    tests.push_str("}\n");
}

fn debug_set_default(tests: &mut String) {
    for (case, severities) in severity_cases().into_iter().enumerate() {
        writeln!(tests, "test \"debug config default severities {case}\" {{").unwrap();
        let mut cfg = prefilled_cfg();
        setup_cfg(tests, "cfg", &cfg);
        cfg.set_default(&severities);
        writeln!(
            tests,
            "    debug__DebugLogCfgFile_set_default(mut cfg, {})",
            severity_literal(&severities)
        )
        .unwrap();
        assert_cfg_state(tests, "cfg", &cfg);
        tests.push_str("}\n");
    }
}

fn read_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "profiles aliases unicode",
            "// comment\r\ndefault é\r\n{\r\n-all\r\n+General Warning\r\n}\r\n$ancêtre = default é+other\r\n=default é\r\n".into(),
        ),
        (
            "bad aliases unicode",
            "$missing\n$émoji🙂=\n$bad🙂\n".into(),
        ),
        (
            "comments and reset",
            "# comment\n   \norphan command\nother\n{\n+Radio Noise\n}\nclosed\n{\ninside\n}\n".into(),
        ),
    ]
}

fn debug_read_text(tests: &mut String) {
    for (case, text) in read_cases() {
        writeln!(tests, "test \"debug config read {case}\" {{").unwrap();
        let mut cfg = prefilled_cfg();
        setup_cfg(tests, "cfg", &cfg);
        let errors = cfg.read_text(&text);
        writeln!(
            tests,
            "    let errors = debug__DebugLogCfgFile_read_text(mut cfg, {})",
            q(&text)
        )
        .unwrap();
        writeln!(tests, "    assert errors.len() == {}u64", errors.len()).unwrap();
        for (index, error) in errors.iter().enumerate() {
            writeln!(
                tests,
                "    assert errors[{index}].class == {}",
                q(&error.class)
            )
            .unwrap();
            match &error.message {
                Some(message) => writeln!(
                    tests,
                    "    assert match errors[{index}].message {{ .Some(v) => v == {}, .None => false }}",
                    q(message)
                )
                .unwrap(),
                None => writeln!(
                    tests,
                    "    assert match errors[{index}].message {{ .Some(_) => false, .None => true }}"
                )
                .unwrap(),
            }
        }
        assert_cfg_state(tests, "cfg", &cfg);
        tests.push_str("}\n");
    }
}

fn constructors(tests: &mut String) {
    tests.push_str("test \"map symbol definitions new\" {\n");
    let symbols = pz_core::map_symbols::MapSymbolDefinitions::new();
    tests.push_str("    let symbols = map_symbols__MapSymbolDefinitions_new()\n");
    writeln!(
        tests,
        "    assert symbols.list.len() == {}u64",
        symbols.symbol_count()
    )
    .unwrap();
    // The Rust API exposes the list count and lookup, but keeps the
    // index private. Check the empty-index invariant separately.
    assert!(symbols.symbol_by_id("absent").is_none());
    tests.push_str("    assert symbols.by_id.len() == 0u64\n");
    assert_map_missing(tests, "symbols.by_id", "absent");
    tests.push_str("}\n");
}

fn number_map(tests: &mut String) {
    tests.push_str("test \"number map take for gc\" {\n");
    let entries = [("alpha", 1.5f64), ("é", -0.0f64), ("cat🙂", f64::NAN)];
    let mut map = NumberMap::default();
    tests.push_str("    let values: Map<str, f64> = Map.new()\n");
    for (key, value) in entries {
        map.values.insert(key.into(), value);
        writeln!(
            tests,
            "    values.insert({}, f64.from_bits({}u64))",
            q(key),
            value.to_bits()
        )
        .unwrap();
    }
    tests.push_str("    let numbers = NumberMap { values: move values }\n");
    let taken = map.take_for_gc();
    tests.push_str("    let taken = pool_statistics__NumberMap_take_for_gc(mut numbers)\n");
    writeln!(tests, "    assert taken.len() == {}u64", taken.len()).unwrap();
    writeln!(
        tests,
        "    assert numbers.values.len() == {}u64",
        map.values.len()
    )
    .unwrap();
    for (key, _) in entries {
        let value = taken[key];
        writeln!(
            tests,
            "    assert match (try taken.get({})) {{ .Ok(v) => v.to_bits() == {}u64, .Err(_) => false }}",
            q(key),
            value.to_bits()
        )
        .unwrap();
    }
    for (key, _) in entries {
        assert_map_missing(tests, "numbers.values", key);
    }
    assert_map_missing(tests, "numbers.values", "absent");
    tests.push_str("}\n");
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_core\n");
    debug_clear(&mut tests);
    debug_set_default(&mut tests);
    debug_read_text(&mut tests);
    constructors(&mut tests);
    number_map(&mut tests);
    std::fs::write(output.join("core_defaults_test.blood"), tests)
}
