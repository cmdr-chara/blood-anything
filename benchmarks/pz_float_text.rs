//! Compare each formatter with its own Rust implementation at the boundaries
//! between fixed-point and scientific notation.
use pz_kahlua::{LuaObject, table::BoxedFloat};
use std::{fmt::Write, path::Path};

pub fn generate(output: &Path) -> std::io::Result<()> {
    let values = [
        0.0,
        -0.0,
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        0.001f32.next_down(),
        0.001,
        0.001f32.next_up(),
        -0.0000125,
        -2.5,
        1.0,
        2_097_152.25,
        -2_097_152.25,
        f32::from_bits(1_224_365_860),
        1e7f32.next_down(),
        1e7,
        1e7f32.next_up(),
        f32::MAX,
        f32::MIN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::from_bits(0xffc0_0042),
    ];
    type Formatter = (&'static str, &'static str, fn(f32) -> String);
    let formatters: &[Formatter] = &[
        (
            "anim",
            "java_float_to_string(x)",
            pz_anim::vars::java_float_to_string,
        ),
        (
            "core",
            "float_to_string(x)",
            pz_core::config::float_to_string,
        ),
        (
            "core",
            "java_float_to_string(x)",
            pz_core::debug::java_float_to_string,
        ),
        (
            "characters",
            "float_string(x)",
            pz_characters::character::state::vars::float_string,
        ),
        (
            "erosion",
            "float_to_string(x)",
            pz_erosion::java::float_to_string,
        ),
        (
            "input",
            "pz_java_float(x)",
            pz_input::controller::pz_java_float,
        ),
        (
            "lua_api",
            "clean_string(x)",
            pz_lua_api::item_tooltip::clean_string,
        ),
        (
            "kahlua",
            "table__BoxedFloat_to_lua_string(BoxedFloat { field0: x })",
            |x| BoxedFloat::new(x).to_lua_string(),
        ),
        (
            "radio",
            "float_to_string(x)",
            pz_radio::java::float_to_string,
        ),
        (
            "ui",
            "java_float_to_string(x)",
            pz_ui::tooltip::java_float_to_string,
        ),
    ];
    for &(module, call, format) in formatters {
        let name = call.split_once('(').unwrap().0;
        let mut tests =
            format!("namespace ba_pz_{module}\ntest \"{module} {name} float text\" {{\n");
        for value in values {
            let bits = value.to_bits();
            let expected = format(value);
            writeln!(tests, "    {{ let x = f32.from_bits({bits}u32)").unwrap();
            writeln!(tests, "      assert {call} == {expected:?} }}").unwrap();
        }
        tests.push_str("}\n");
        std::fs::write(
            output.join(format!("float_{module}_{name}_test.blood")),
            tests,
        )?;
    }
    Ok(())
}
