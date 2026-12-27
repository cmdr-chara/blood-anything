//! Rust-oracle proofs for ordered BTreeSet-backed pz state and debug profiles.
//!
//! This module is meant to be included by `pz_workspace_oracle.rs` as
//! `mod pz_btree_debug;` and invoked with `pz_btree_debug::generate(output)?`.

use pz_core::debug::{DebugLogProfile, DebugType, LogSeverity};
use pz_popman::manager::{ZombiePopulationManager, pack_cell};
use pz_popman::native::Native;
use pz_scripts::objects::definitions::FluidDefinitionScript;
use pz_scripts::objects::entity::component_script::ComponentScript;
use pz_scripts::objects::entity::components::crafting::{CraftBenchScript, CraftRecipe};
use pz_scripts::parser::{Block, Value};
use pz_scripts::{ScriptLoadMode, ScriptManager, ScriptObject};
use std::collections::BTreeSet;
use std::fmt::{Debug, Write};
use std::path::Path;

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

fn enum_vec_literal<'a, T: Debug + 'a>(
    type_name: &str,
    values: impl IntoIterator<Item = &'a T>,
) -> String {
    format!(
        "[{}]",
        values
            .into_iter()
            .map(|value| format!("{type_name}.{value:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn assert_vec<T: Debug>(
    tests: &mut String,
    actual: &str,
    type_name: &str,
    eq_fn: &str,
    expected: &BTreeSet<T>,
) {
    writeln!(tests, "    assert {actual}.len() == {}u64", expected.len()).unwrap();
    for (index, value) in expected.iter().enumerate() {
        writeln!(
            tests,
            "    assert {eq_fn}({actual}[{index}], {type_name}.{value:?})"
        )
        .unwrap();
    }
}

fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

struct StructDecl<'a> {
    params: Vec<String>,
    fields: Vec<(String, String)>,
    text: &'a str,
}

fn struct_decl<'a>(types: &'a str, name: &str) -> Option<StructDecl<'a>> {
    let plain = format!("pub struct {name} {{ ");
    let generic = format!("pub struct {name}<");
    for line in types.lines() {
        let (params, rest) = if let Some(rest) = line.strip_prefix(&plain) {
            (Vec::new(), rest)
        } else if line.starts_with(&generic) {
            let close = line.find('>')?;
            let params = line[generic.len()..close]
                .split(',')
                .map(|part| part.trim().to_string())
                .collect();
            let rest = line[close + 1..].strip_prefix(" { ")?;
            (params, rest)
        } else {
            continue;
        };
        let body = rest.strip_suffix(" }")?;
        let fields = split_top(body)
            .into_iter()
            .map(|field| {
                let (key, ty) = field.split_once(": ").expect("view field");
                (key.to_string(), ty.to_string())
            })
            .collect();
        return Some(StructDecl {
            params,
            fields,
            text: types,
        });
    }
    None
}

fn type_parts(ty: &str) -> (&str, Vec<&str>) {
    let ty = ty.trim();
    let base_end = ty.find(['<', '[', '(']).unwrap_or(ty.len());
    let base = &ty[..base_end];
    if ty[base_end..].starts_with('<') && ty.ends_with('>') {
        (base, split_top(&ty[base_end + 1..ty.len() - 1]))
    } else {
        (base, Vec::new())
    }
}

fn constructor_name(ty: &str, base: &str, args: &[String]) -> String {
    if args.is_empty() {
        base.to_string()
    } else if ty.contains('<') {
        format!("{}<{}>", base, args.join(", "))
    } else {
        base.to_string()
    }
}

fn render_value(types: &str, ty: &str, substitutions: &[(String, String)], path: &str) -> String {
    let mut ty = ty.trim().to_string();
    for (param, replacement) in substitutions {
        if ty == *param {
            ty = replacement.clone();
        } else {
            ty = ty.replace(&format!("<{param}>"), &format!("<{replacement}>"));
        }
    }
    if path == "manager.native.rand" {
        return "native__rand__NativeRand_new(5489)".into();
    }
    match ty.as_str() {
        "bool" => return "false".into(),
        "str" => return "\"\"".into(),
        "f32" => return "0.0f32".into(),
        "f64" => return "0.0f64".into(),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => return format!("0{ty}"),
        _ => {}
    }
    if ty.starts_with("Vec<") || ty.starts_with("Set<") {
        return "[]".into();
    }
    if ty.starts_with("Map<") {
        return "Map.new()".into();
    }
    if ty.starts_with("Option<") {
        return ".None".into();
    }
    if let Some(inner) = ty
        .strip_prefix("std.Box<")
        .and_then(|s| s.strip_suffix('>'))
    {
        return format!(
            "std.Box.new({})",
            render_value(types, inner, substitutions, path)
        );
    }
    if ty.starts_with('[') && ty.ends_with(']') {
        let inner = &ty[1..ty.len() - 1];
        if let Some((item, count)) = inner.rsplit_once("; ") {
            let value = render_value(types, item, substitutions, path);
            return format!("[{}]", vec![value; count.parse().unwrap()].join(", "));
        }
        return "[]".into();
    }
    if ty.starts_with('(') && ty.ends_with(')') {
        let inner = &ty[1..ty.len() - 1];
        if inner.trim().is_empty() {
            return "()".into();
        }
        let values = split_top(inner)
            .into_iter()
            .map(|part| render_value(types, part, substitutions, path))
            .collect::<Vec<_>>();
        return format!("({})", values.join(", "));
    }

    let (base, args) = type_parts(&ty);
    let decl =
        struct_decl(types, base).unwrap_or_else(|| panic!("missing view {base} at {path}: {ty}"));
    let args = args
        .into_iter()
        .map(|arg| arg.to_string())
        .collect::<Vec<_>>();
    let child_substitutions = decl
        .params
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect::<Vec<_>>();
    let mut result = format!("{} {{ ", constructor_name(&ty, base, &args));
    for (index, (field, field_ty)) in decl.fields.iter().enumerate() {
        if index != 0 {
            result.push_str(", ");
        }
        let value = render_value(
            decl.text,
            field_ty,
            &child_substitutions,
            &format!("{path}.{field}"),
        );
        write!(result, "{field}: {value}").unwrap();
    }
    result.push_str(" }");
    result
}

fn debug_profile_tests() -> String {
    let mut tests = String::from("test \"debug command argument zero\" {\n");
    for command in [
        "",
        "   ",
        "plain",
        "  +General Warning  ",
        "\t-Network\tDebug",
        "un\r\nterminated",
        "éxternal command",
    ] {
        let expected = DebugLogProfile::command_argument0(command);
        writeln!(
            tests,
            "    assert debug__DebugLogProfile_command_argument0({}) == {}",
            q(command),
            q(&expected)
        )
        .unwrap();
    }
    tests.push_str("}\n");

    for (case, debug_type, commands) in [
        ("empty", DebugType::Network, vec![]),
        ("all off", DebugType::Network, vec!["-all"]),
        ("all default", DebugType::General, vec!["+all"]),
        ("exact severity", DebugType::Network, vec!["+Network Trace"]),
        (
            "trimmed severity",
            DebugType::Network,
            vec!["  +Network   Error  "],
        ),
        (
            "unknown severity is debug",
            DebugType::Network,
            vec!["+Network Loud"],
        ),
        (
            "last matching command wins",
            DebugType::Network,
            vec!["+all Warning", "-Network", "+Network Noise"],
        ),
        (
            "unrelated commands ignored",
            DebugType::Network,
            vec!["+Lua Error", "-Sound", "plain"],
        ),
        (
            "plus all is case sensitive",
            DebugType::Network,
            vec!["+ALL Error"],
        ),
    ] {
        let mut profile = DebugLogProfile::new("oracle");
        for command in &commands {
            profile.add_command(command);
        }
        let expected = profile.log_severity(debug_type);
        writeln!(tests, "test \"debug log severity {case}\" {{").unwrap();
        writeln!(
            tests,
            "    let profile = DebugLogProfile {{ name: \"oracle\", commands: {} }}",
            vec_literal(&profile.commands)
        )
        .unwrap();
        let call =
            format!("debug__DebugLogProfile_log_severity(profile, DebugType.{debug_type:?})");
        match expected {
            Some(severity) => writeln!(
                tests,
                "    assert match {call} {{ .Some(v) => debug__LogSeverity_eq_derived(v, LogSeverity.{severity:?}), .None => false }}"
            )
            .unwrap(),
            None => writeln!(
                tests,
                "    assert match {call} {{ .Some(_) => false, .None => true }}"
            )
            .unwrap(),
        }
        tests.push_str("}\n");
    }
    tests
}

fn script_getter_tests(types: &str) -> String {
    let scripts = ScriptManager::new();
    scripts
        .parse_script(ScriptLoadMode::Init, "module Base { }")
        .unwrap();
    let module = scripts.get_module("Base").unwrap();
    let mut tests = String::new();
    let script_base = |kind: &str| {
        super::view_record(
            types,
            "BaseScriptObjectView",
            &[
                ("script_object_type", format!(".{kind}")),
                ("script_version", "-1i64".into()),
                ("enabled", "true".into()),
            ],
        )
    };

    let mut fluid = FluidDefinitionScript::new();
    fluid.base.set_module(&module);
    fluid.init_load_pp(&scripts, "Water");
    fluid
        .load(
            &scripts,
            "Water",
            "fluid Water { categories { Water, Beverage, Hazardous, Water, } }",
        )
        .unwrap();
    let categories = fluid.categories().clone();
    let fluid_view = super::view_record(
        types,
        "FluidDefinitionScriptView",
        &[
            ("base", script_base("FluidDefinition")),
            ("properties", {
                let property = super::view_record(types, "PropertyValue", &[]);
                format!("[{}]", vec![property; 14].join(", "))
            }),
            ("fluid_type", ".Water".into()),
            ("poison_max_effect", ".None".into()),
            (
                "categories",
                enum_vec_literal("FluidCategory", categories.iter()),
            ),
        ],
    );
    tests.push_str("test \"fluid categories getter\" {\n");
    writeln!(tests, "    let fluid = {fluid_view}").unwrap();
    tests.push_str("    let got = objects__definitions__fluid_definition__FluidDefinitionScript_categories(fluid)\n");
    assert_vec(
        &mut tests,
        "got",
        "FluidCategory",
        "objects__definitions__fluid_definition__FluidCategory_eq_derived",
        &categories,
    );
    tests.push_str("    assert fluid.categories.len() == 3u64\n");
    tests.push_str("}\n");

    let mut bench = CraftBenchScript::new();
    let mut block = Block::default();
    block.values = vec![
        Value::new("fluidInputChannels = Channel_Blue;NO_CHANNEL;Channel_Red;Channel_Blue"),
        Value::new("energyInputChannels = Channel_Green;Channel_Cyan;Channel_Green"),
    ];
    bench.load(&scripts, &block).unwrap();
    let fluid_channels = bench.fluid_input_channels().clone();
    let energy_channels = bench.energy_input_channels().clone();
    let bench_view = super::view_record(
        types,
        "CraftBenchScriptView",
        &[
            (
                "component",
                super::view_record(
                    types,
                    "ComponentBaseView",
                    &[
                        ("base", script_base("EntityComponent")),
                        ("type_", ".CraftBench".into()),
                    ],
                ),
            ),
            (
                "fluid_input_channels",
                enum_vec_literal("ResourceChannel", fluid_channels.iter()),
            ),
            (
                "energy_input_channels",
                enum_vec_literal("ResourceChannel", energy_channels.iter()),
            ),
        ],
    );
    tests.push_str("test \"craft bench channel getters\" {\n");
    writeln!(tests, "    let bench = {bench_view}").unwrap();
    tests.push_str("    let fluids = objects__entity__components__crafting__craft_bench_script__CraftBenchScript_fluid_input_channels(bench)\n");
    assert_vec(
        &mut tests,
        "fluids",
        "ResourceChannel",
        "objects__entity__components__resources__enums__ResourceChannel_eq_derived",
        &fluid_channels,
    );
    tests.push_str("    let energies = objects__entity__components__crafting__craft_bench_script__CraftBenchScript_energy_input_channels(bench)\n");
    assert_vec(
        &mut tests,
        "energies",
        "ResourceChannel",
        "objects__entity__components__resources__enums__ResourceChannel_eq_derived",
        &energy_channels,
    );
    tests.push_str("}\n");

    let mut recipe = CraftRecipe::new();
    recipe.base.set_module(&module);
    recipe.init_load_pp(&scripts, "R");
    recipe
        .load(
            &scripts,
            "R",
            "craftRecipe R { inputs { item 1 [Base.A] flags[Prop1;ToolLeft;Prop1], } outputs { fluid 0.5 Water flags[AlwaysFill;RespectCapacity;AlwaysFill], } }",
        )
        .unwrap();
    let input_flags = recipe.inputs().next().unwrap().flags().clone();
    let output_flags = recipe.outputs().next().unwrap().flags().clone();
    let input_view = super::view_record(
        types,
        "InputScriptView",
        &[
            ("type_", ".Item".into()),
            ("item_apply_mode", ".Normal".into()),
            ("fluid_match_mode", ".Exact".into()),
            ("flags", enum_vec_literal("InputFlag", input_flags.iter())),
        ],
    );
    let output_view = super::view_record(
        types,
        "OutputScriptView",
        &[
            ("type_", ".Fluid".into()),
            ("item_apply_mode", ".Normal".into()),
            ("fluid_match_mode", ".Exact".into()),
            ("flags", enum_vec_literal("OutputFlag", output_flags.iter())),
        ],
    );
    tests.push_str("test \"craft io flag getters\" {\n");
    writeln!(tests, "    let input = {input_view}").unwrap();
    writeln!(tests, "    let output = {output_view}").unwrap();
    tests.push_str("    let input_got = objects__entity__components__crafting__input_script__InputScript_flags(input)\n");
    assert_vec(
        &mut tests,
        "input_got",
        "InputFlag",
        "objects__entity__components__crafting__enums__InputFlag_eq_derived",
        &input_flags,
    );
    tests.push_str("    let output_got = objects__entity__components__crafting__output_script__OutputScript_flags(output)\n");
    assert_vec(
        &mut tests,
        "output_got",
        "OutputFlag",
        "objects__entity__components__crafting__enums__OutputFlag_eq_derived",
        &output_flags,
    );
    tests.push_str("}\n");
    tests
}

fn popman_tests(types: &str) -> String {
    let manager_view = render_value(types, "ZombiePopulationManagerView<u32>", &[], "manager");
    let mut manager = ZombiePopulationManager::<u32>::new(Native::new(5489));
    let mut expected = BTreeSet::new();
    let calls = [(1, 2), (-1, 2), (0, -1), (1, 2), (-1, 2)];
    for &(cx, cy) in &calls {
        manager.request_save_cell(cx, cy);
        expected.insert(pack_cell(cx, cy));
    }
    manager.client = true;
    manager.request_save_cell(9, 9);
    manager.client = false;
    manager.stopped = true;
    manager.request_save_cell(8, 8);

    let mut tests = String::from("test \"population manager save cell requests\" {\n");
    writeln!(tests, "    let manager = {manager_view}").unwrap();
    for &(cx, cy) in &calls {
        writeln!(
            tests,
            "    manager__ZombiePopulationManager_H__request_save_cell<u32>(mut manager, {cx}, {cy})"
        )
        .unwrap();
    }
    writeln!(
        tests,
        "    assert manager.pending_save_cells.len() == {}u64",
        expected.len()
    )
    .unwrap();
    for (index, key) in expected.iter().enumerate() {
        writeln!(
            tests,
            "    assert manager.pending_save_cells[{index}] == {key}"
        )
        .unwrap();
    }
    tests.push_str("    manager.client = true\n");
    tests.push_str(
        "    manager__ZombiePopulationManager_H__request_save_cell<u32>(mut manager, 9, 9)\n",
    );
    writeln!(
        tests,
        "    assert manager.pending_save_cells.len() == {}u64",
        expected.len()
    )
    .unwrap();
    tests.push_str("    manager.client = false\n");
    tests.push_str("    manager.stopped = true\n");
    tests.push_str(
        "    manager__ZombiePopulationManager_H__request_save_cell<u32>(mut manager, 8, 8)\n",
    );
    writeln!(
        tests,
        "    assert manager.pending_save_cells.len() == {}u64",
        expected.len()
    )
    .unwrap();
    tests.push_str("}\n");
    tests
}

fn known_anim_vars_tests() -> String {
    let expected = [
        "aim",
        "attacktype",
        "baimatfloor",
        "battackfrombehind",
        "bdead",
        "bfalling",
        "bundervehicle",
        "canclimbdownrope",
        "collided",
        "collidetype",
        "fallonfront",
        "frombehind",
        "hashitreaction",
        "hitreaction",
        "intrees",
        "isattacking",
        "reanimatetimer",
    ];
    let mut tests = String::from("test \"known animation variables default\" {\n");
    tests.push_str("    let known = bind_monitors__KnownAnimVars_default()\n");
    writeln!(
        tests,
        "    assert known.vars.len() == {}u64",
        expected.len()
    )
    .unwrap();
    for (index, value) in expected.iter().enumerate() {
        writeln!(tests, "    assert known.vars[{index}] == {}", q(value)).unwrap();
    }
    tests.push_str("    assert known.dirty\n");
    tests.push_str("}\n");
    tests
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let script_types = std::fs::read_to_string(output.join("pz_scripts/mod.blood"))?;
    let popman_types = std::fs::read_to_string(output.join("pz_popman/mod.blood"))?;

    let mut core = String::from("namespace ba_pz_core\n");
    core.push_str(&debug_profile_tests());
    std::fs::write(output.join("debug_profile_test.blood"), core)?;

    let mut scripts = String::from("namespace ba_pz_scripts\n");
    scripts.push_str(&script_getter_tests(&script_types));
    std::fs::write(output.join("btree_getters_test.blood"), scripts)?;

    let mut lua = String::from("namespace ba_pz_lua_api\n");
    lua.push_str(&known_anim_vars_tests());
    std::fs::write(output.join("known_anim_vars_test.blood"), lua)?;

    let mut popman = String::from("namespace ba_pz_popman\n");
    popman.push_str(&popman_tests(&popman_types));
    std::fs::write(output.join("popman_save_cells_test.blood"), popman)
}
