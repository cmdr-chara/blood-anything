use pz_core::debug::{DebugLogProfile, DebugType};
use pz_scripts::objects::definitions::FluidDefinitionScript;
use pz_scripts::objects::entity::component_script::ComponentScript;
use pz_scripts::objects::entity::components::crafting::{CraftBenchScript, CraftRecipe};
use pz_scripts::parser::{Block, Value};
use pz_scripts::{ScriptLoadMode, ScriptManager, ScriptObject};
use std::collections::BTreeSet;
use std::fmt::{Debug, Write};
use std::path::Path;

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', r"\u{24}")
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
    writeln!(
        tests,
        "    assert fluid.categories.len() == {}u64",
        categories.len()
    )
    .unwrap();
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

pub fn generate(output: &Path) -> std::io::Result<()> {
    let script_types = std::fs::read_to_string(output.join("pz_scripts/mod.blood"))?;

    let mut core = String::from("namespace ba_pz_core\n");
    core.push_str(&debug_profile_tests());
    std::fs::write(output.join("debug_profile_test.blood"), core)?;

    let mut scripts = String::from("namespace ba_pz_scripts\n");
    scripts.push_str(&script_getter_tests(&script_types));
    std::fs::write(output.join("btree_getters_test.blood"), scripts)
}
