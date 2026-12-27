//! Rust-oracle proofs reading private state in copied pinned pz sources.
//!
//! Include from `pz_workspace_oracle.rs` as `mod pz_private_state;` after
//! running `benchmarks/pz_private_state.sh`, then invoke
//! `pz_private_state::generate(output)?`.

use std::fmt::Write;
use std::path::Path;

#[path = "known_anim_vars_extracted.rs"]
mod known_anim_probe;
#[path = "popman_manager_extracted.rs"]
mod popman_manager_probe;

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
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

fn popman_tests(types: &str) -> String {
    let manager_view = render_value(types, "ZombiePopulationManagerView<u32>", &[], "manager");
    let mut manager = popman_manager_probe::new_manager_u32_probe();
    let calls = [(1, 2), (-1, 2), (0, -1), (1, 2), (-1, 2)];
    for &(cx, cy) in &calls {
        manager.request_save_cell(cx, cy);
    }
    let expected = popman_manager_probe::pending_save_cells_probe(&manager);
    manager.client = true;
    manager.request_save_cell(9, 9);
    manager.client = false;
    manager.stopped = true;
    manager.request_save_cell(8, 8);
    let after_blocked = popman_manager_probe::pending_save_cells_probe(&manager);
    assert_eq!(after_blocked, expected);

    let mut tests = String::from("test \"private population manager save cell requests\" {\n");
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
    let (expected, dirty) = known_anim_probe::default_known_vars_probe();
    assert!(dirty);
    let mut tests = String::from("test \"private known animation variables default\" {\n");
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
    writeln!(tests, "    assert known.dirty == {dirty}").unwrap();
    tests.push_str("}\n");
    tests
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let popman_types = std::fs::read_to_string(output.join("pz_popman/mod.blood"))?;

    let mut lua = String::from("namespace ba_pz_lua_api\n");
    lua.push_str(&known_anim_vars_tests());
    std::fs::write(output.join("private_known_anim_vars_test.blood"), lua)?;

    let mut popman = String::from("namespace ba_pz_popman\n");
    popman.push_str(&popman_tests(&popman_types));
    std::fs::write(output.join("private_popman_save_cells_test.blood"), popman)
}
