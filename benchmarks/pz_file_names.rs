//! Rust-derived comparisons for Unix path bytes produced by PZ file-name helpers.

use std::fmt::Write;
use std::path::Path;

use pz_fs::GameFs;
use pz_popman::native::GameState;
use pz_popman::native::mcd::McdCell;
use pz_popman::native::popman::{Cell, Native};

#[path = "pz_file_names_extracted.rs"]
mod extracted;

mod structural_zero {

    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    type TypeKey = (String, String);

    struct StructDef {
        fields: Vec<(String, String)>,
        params: Vec<String>,
    }

    struct EnumDef {
        variants: Vec<(String, Vec<String>)>,
        params: Vec<String>,
    }

    #[derive(Default)]
    struct Types {
        structs: HashMap<TypeKey, StructDef>,
        enums: HashMap<TypeKey, EnumDef>,
    }

    fn split_top(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut angle = 0usize;
        let mut paren = 0usize;
        let mut bracket = 0usize;
        let mut brace = 0usize;
        for ch in text.chars() {
            match ch {
                '<' => angle += 1,
                '>' if angle > 0 => angle -= 1,
                '(' => paren += 1,
                ')' if paren > 0 => paren -= 1,
                '[' => bracket += 1,
                ']' if bracket > 0 => bracket -= 1,
                '{' => brace += 1,
                '}' if brace > 0 => brace -= 1,
                _ => {}
            }
            if ch == ',' && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
                out.push(current.trim().to_string());
                current.clear();
            } else {
                current.push(ch);
            }
        }
        if !current.trim().is_empty() {
            out.push(current.trim().to_string());
        }
        out
    }

    fn ident_end(text: &str, start: usize) -> usize {
        text.as_bytes()[start..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
            .count()
            + start
    }

    fn skip_ws(text: &str, mut pos: usize) -> usize {
        while pos < text.len() && text.as_bytes()[pos].is_ascii_whitespace() {
            pos += 1;
        }
        pos
    }

    fn matching_angle(text: &str, start: usize) -> Option<(String, usize)> {
        if text.as_bytes().get(start) != Some(&b'<') {
            return None;
        }
        let mut depth = 0usize;
        for (offset, ch) in text[start..].char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some((
                            text[start + 1..start + offset].to_string(),
                            start + offset + 1,
                        ));
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn brace_body(text: &str, start: usize) -> Option<(String, usize)> {
        let open = text[start..].find('{')? + start;
        let mut depth = 0usize;
        for (offset, ch) in text[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some((
                            text[open + 1..open + offset].to_string(),
                            open + offset + 1,
                        ));
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn parse_params(text: &str, mut pos: usize) -> (Vec<String>, usize) {
        pos = skip_ws(text, pos);
        let Some((inside, end)) = matching_angle(text, pos) else {
            return (Vec::new(), pos);
        };
        (split_top(&inside), end)
    }

    fn parse_fields(body: &str) -> Vec<(String, String)> {
        split_top(body)
            .into_iter()
            .filter_map(|field| {
                let (name, ty) = field.split_once(':')?;
                Some((name.trim().to_string(), ty.trim().to_string()))
            })
            .collect()
    }

    fn parse_variants(body: &str) -> Vec<(String, Vec<String>)> {
        split_top(body)
            .into_iter()
            .filter_map(|variant| {
                let variant = variant.trim();
                if variant.is_empty() {
                    return None;
                }
                if let Some(open) = variant.find('{') {
                    let name = variant[..open].trim().to_string();
                    let close = variant.rfind('}')?;
                    let payload = &variant[open + 1..close];
                    let types = split_top(payload)
                        .into_iter()
                        .map(|field| {
                            field
                                .split_once(':')
                                .map(|(_, ty)| ty.trim().to_string())
                                .unwrap_or_else(|| field.trim().to_string())
                        })
                        .collect();
                    Some((name, types))
                } else {
                    Some((variant.split_whitespace().next()?.to_string(), Vec::new()))
                }
            })
            .collect()
    }

    fn namespace_of(text: &str) -> Option<String> {
        text.lines().find_map(|line| {
            line.strip_prefix("namespace ")
                .map(str::trim)
                .map(str::to_string)
        })
    }

    fn parse_type_file(text: &str, types: &mut Types) {
        let Some(namespace) = namespace_of(text) else {
            return;
        };

        let mut pos = 0usize;
        while let Some(found) = text[pos..].find("pub struct ") {
            let start = pos + found + "pub struct ".len();
            let end = ident_end(text, start);
            if end == start {
                break;
            }
            let name = text[start..end].to_string();
            let (params, after_params) = parse_params(text, end);
            let Some((body, after)) = brace_body(text, after_params) else {
                pos = end;
                continue;
            };
            types
                .structs
                .entry((namespace.clone(), name))
                .or_insert(StructDef {
                    fields: parse_fields(&body),
                    params,
                });
            pos = after;
        }

        let mut pos = 0usize;
        while let Some(found) = text[pos..].find("pub enum ") {
            let start = pos + found + "pub enum ".len();
            let end = ident_end(text, start);
            if end == start {
                break;
            }
            let name = text[start..end].to_string();
            let (params, after_params) = parse_params(text, end);
            let Some((body, after)) = brace_body(text, after_params) else {
                pos = end;
                continue;
            };
            types
                .enums
                .entry((namespace.clone(), name))
                .or_insert(EnumDef {
                    variants: parse_variants(&body),
                    params,
                });
            pos = after;
        }
    }

    fn collect_blood(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                collect_blood(&path, out)?;
            } else if path.extension().is_some_and(|ext| ext == "blood") {
                out.push(path);
            }
        }
        Ok(())
    }

    fn load_types(output: &Path) -> Result<Types, String> {
        let mut files = Vec::new();
        collect_blood(output, &mut files)?;
        files.sort();
        let mut types = Types::default();
        for file in files {
            let text =
                fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
            parse_type_file(&text, &mut types);
        }
        Ok(types)
    }

    fn split_type_args(text: &str) -> Vec<String> {
        split_top(text)
    }

    fn parse_ref(ty: &str, current: &str) -> (String, String, Vec<String>) {
        let (namespace, rest) = if ty.starts_with("ba_pz") {
            ty.split_once('.')
                .map(|(ns, name)| (ns.to_string(), name.to_string()))
                .unwrap_or_else(|| (current.to_string(), ty.to_string()))
        } else {
            (current.to_string(), ty.to_string())
        };
        let (name, args) = if let Some(open) = rest.find('<') {
            let close = rest.rfind('>').unwrap_or(rest.len());
            (
                rest[..open].to_string(),
                split_type_args(&rest[open + 1..close]),
            )
        } else {
            (rest, Vec::new())
        };
        (namespace, name, args)
    }

    fn primitive_zero(ty: &str) -> Option<&'static str> {
        Some(match ty {
            "u64" | "i64" | "u32" | "i32" | "u16" | "i16" | "u8" | "i8" => "0",
            "bool" => "false",
            "f32" => "0.0f32",
            "f64" => "0.0",
            "str" => "\"\"",
            "()" => "()",
            _ => return None,
        })
    }

    fn zero_type(
        types: &Types,
        ty: &str,
        current: &str,
        subst: &HashMap<String, String>,
        depth: usize,
    ) -> Result<String, String> {
        if depth > 64 {
            return Err(format!("recursive type expansion at {ty}"));
        }
        let mut ty = ty.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(replacement) = subst.get(&ty) {
            ty = replacement.clone();
        }
        for prefix in ["mut ", "move "] {
            if let Some(rest) = ty.strip_prefix(prefix) {
                ty = rest.to_string();
            }
        }
        if let Some(zero) = primitive_zero(&ty) {
            return Ok(zero.to_string());
        }
        if ty.starts_with("Option<") {
            return Ok(".None".to_string());
        }
        if ty.starts_with("Vec<") {
            return Ok("[]".to_string());
        }
        if ty.starts_with("Map<") {
            return Ok("Map.new()".to_string());
        }
        if ty.starts_with("Set<") {
            return Ok("Set.new()".to_string());
        }
        if ty.starts_with("std.Box<") && ty.ends_with('>') {
            let inner = &ty[8..ty.len() - 1];
            let value = zero_type(types, inner, current, subst, depth + 1)?;
            return Ok(format!("std.Box.new({value})"));
        }
        if ty.starts_with('[') && ty.ends_with(']') {
            let inside = &ty[1..ty.len() - 1];
            let Some((element, count)) = inside.rsplit_once(';') else {
                return Err(format!("unsupported slice type {ty}"));
            };
            let count: usize = count
                .trim()
                .parse()
                .map_err(|_| format!("nonliteral array length in {ty}"))?;
            let element = zero_type(types, element, current, subst, depth + 1)?;
            return Ok(format!("[{}]", vec![element; count].join(", ")));
        }
        if ty.starts_with('(') && ty.ends_with(')') && ty != "()" {
            let inner = &ty[1..ty.len() - 1];
            let mut parts = Vec::new();
            for part in split_type_args(inner) {
                parts.push(zero_type(types, &part, current, subst, depth + 1)?);
            }
            return Ok(format!("({})", parts.join(", ")));
        }

        let (namespace, name, args) = parse_ref(&ty, current);
        let key = (namespace.clone(), name.clone());
        let qualified = if namespace == current {
            name.clone()
        } else {
            format!("{namespace}.{name}")
        };
        if let Some(def) = types.structs.get(&key) {
            let local: HashMap<String, String> = def
                .params
                .iter()
                .cloned()
                .zip(
                    args.iter()
                        .map(|arg| subst.get(arg).cloned().unwrap_or_else(|| arg.clone())),
                )
                .collect();
            let mut fields = Vec::new();
            for (field, field_ty) in &def.fields {
                fields.push(format!(
                    "{field}: {}",
                    zero_type(types, field_ty, &namespace, &local, depth + 1)?
                ));
            }
            return Ok(format!("{qualified} {{ {} }}", fields.join(", ")));
        }
        if let Some(def) = types.enums.get(&key) {
            let local: HashMap<String, String> = def
                .params
                .iter()
                .cloned()
                .zip(
                    args.iter()
                        .map(|arg| subst.get(arg).cloned().unwrap_or_else(|| arg.clone())),
                )
                .collect();
            if let Some((variant, _)) = def.variants.iter().find(|(_, payload)| payload.is_empty())
            {
                return Ok(format!("{qualified}.{variant}"));
            }
            let Some((variant, payload)) = def.variants.first() else {
                return Err(format!("empty enum {ty}"));
            };
            let mut fields = Vec::new();
            for (index, payload_ty) in payload.iter().enumerate() {
                fields.push(format!(
                    "field{index}: {}",
                    zero_type(types, payload_ty, &namespace, &local, depth + 1)?
                ));
            }
            return Ok(format!("{qualified}.{variant} {{ {} }}", fields.join(", ")));
        }
        Err(format!("unknown type {ty} in namespace {current}"))
    }

    /// A structural zero value for a translated type in the workspace output.
    ///
    /// Empty containers, `None`, zero scalars and the first unit enum variant are
    /// used. Function-valued hash fields use the caller-provided `fallTestHash`
    /// wrapper around the real Java string hash.
    pub fn zero_value(output: &Path, namespace: &str, name: &str) -> Result<String, String> {
        let types = load_types(output)?;
        zero_type(&types, name, namespace, &HashMap::new(), 0)
    }
}

fn q(text: impl AsRef<str>) -> String {
    let text = text.as_ref();
    format!("{text:?}").replace('$', r"\u{24}")
}

fn bytes(path: &Path) -> String {
    format!("{:?}", path.as_os_str().as_encoded_bytes())
}

fn zero(output: &Path, namespace: &str, name: &str) -> String {
    structural_zero::zero_value(output, namespace, name)
        .unwrap_or_else(|error| panic!("zero value for {namespace}.{name}: {error}"))
}

fn fixture_gs() -> GameState {
    let mut gs = GameState::default();
    gs.game_mode_cache_dir = "/tmp/pz-cache-猫/".into();
    gs.game_save_world = "Save 猫".into();
    gs.subdir_chunkdata = "chunkdata dir".into();
    gs.subdir_zpop = "zpop/猫".into();
    gs
}

fn cell(x: i16, y: i16) -> Cell {
    Cell {
        x,
        y,
        chunks: Vec::new(),
        stored: 0,
        desired: 0,
        vzs: Vec::new(),
        last_repop: 0.0,
        pending_tasks: 0,
        repop_target: -1,
        repop_per: 0,
        repop_done: 0,
        loaded: false,
        from_file: false,
        dirty: false,
        last_seen_ms: 0,
        save_pending: Vec::new(),
        chunk_loaded: [0; 32],
        last_redistribute: 0.0,
    }
}

fn generate_fs(output: &Path) -> std::io::Result<()> {
    let root = Path::new("/tmp/pz-file-names-fixture");
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root.join("media"))?;
    let fs = GameFs::new(root);
    let media = fs.media_root().to_string();
    let cases = [
        ("simple", "lua/client/main.lua"),
        ("unicode", "media/猫/λ.lua"),
        ("separators", "a//../b/"),
        ("backslash", r"a\b"),
        ("absolute", "/var/tmp/猫/absolute.lua"),
        ("empty", ""),
    ];
    let zero_fs = zero(output, "ba_pz_fs", "GameFs");
    let mut test = String::from("namespace ba_pz_fs\n");
    test.push_str("fn fsFixture(media: str) -> GameFs {\n    let fs: GameFs = ");
    test.push_str(&zero_fs);
    test.push_str("\n    fs.media = media.clone()\n    fs\n}\n");
    test.push_str("test \"media file unix bytes\" {\n");
    for (label, sub) in cases {
        let expected = bytes(&fs.media_file(sub));
        writeln!(
            test,
            "    // {label}\n    assert GameFs_media_file(fsFixture({}), {}).encoded == {expected}",
            q(&media),
            q(sub)
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("fs_file_names_test.blood"), test)
}

fn generate_popman(output: &Path) -> std::io::Result<()> {
    let gs = fixture_gs();
    let zero_gs = zero(output, "ba_pz_popman", "GameStateView");
    let zero_mcd = zero(output, "ba_pz_popman", "McdCell");
    let zero_cell = zero(output, "ba_pz_popman", "Cell");
    let zero_native = zero(output, "ba_pz_popman", "NativeView");

    let mut test = String::from("namespace ba_pz_popman\n");
    test.push_str("fn popmanGsFixture() -> GameStateView {\n    let gs: GameStateView = ");
    test.push_str(&zero_gs);
    test.push('\n');
    for (field, value) in [
        ("game_mode_cache_dir", &gs.game_mode_cache_dir),
        ("game_save_world", &gs.game_save_world),
        ("subdir_chunkdata", &gs.subdir_chunkdata),
        ("subdir_zpop", &gs.subdir_zpop),
    ] {
        writeln!(test, "    gs.{field} = {}", q(value)).unwrap();
    }
    test.push_str("    gs\n}\n");

    test.push_str("fn mcdCellFixture(x: i16, y: i16) -> McdCell {\n    let cell: McdCell = ");
    test.push_str(&zero_mcd);
    test.push_str("\n    cell.x = x\n    cell.y = y\n    cell\n}\n");
    test.push_str("fn popmanCellFixture(x: i16, y: i16) -> Cell {\n    let cell: Cell = ");
    test.push_str(&zero_cell);
    test.push_str("\n    cell.x = x\n    cell.y = y\n    cell\n}\n");
    test.push_str("fn popmanNativeFixture() -> NativeView {\n    let native: NativeView = ");
    test.push_str(&zero_native);
    test.push('\n');
    for (field, value) in [
        ("game_mode_cache_dir", &gs.game_mode_cache_dir),
        ("game_save_world", &gs.game_save_world),
        ("subdir_chunkdata", &gs.subdir_chunkdata),
        ("subdir_zpop", &gs.subdir_zpop),
    ] {
        writeln!(test, "    native.gs.{field} = {}", q(value)).unwrap();
    }
    test.push_str("    native\n}\n");
    test.push_str("fn popmanNativeCells(x0: i16, y0: i16, x1: i16, y1: i16) -> NativeView {\n    let native = popmanNativeFixture()\n    native.worker.cells = [popmanCellFixture(x0, y0), popmanCellFixture(x1, y1)]\n    native\n}\n");

    test.push_str("test \"save file unix bytes\" {\n");
    for (label, subdir, name) in [
        ("plain", "chunkdata", "cell_0_0.bin"),
        ("unicode", "chunk data/猫", "文件 λ.bin"),
        ("empty parts", "", ""),
        ("separators", "a//../b", "x/y"),
        ("absolute looking name", "zpop", "/absolute.bin"),
        ("backslash", "zpop", r"a\b.bin"),
    ] {
        let expected = bytes(&gs.save_file(subdir, name));
        writeln!(
            test,
            "    // {label}\n    assert native__GameState_save_file(popmanGsFixture(), {}, {}).encoded == {expected}",
            q(subdir),
            q(name)
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"mcd cell file unix bytes\" {\n");
    for (x, y) in [(0, 0), (-2, 3), (i16::MIN, i16::MAX)] {
        let rust_cell = McdCell {
            x,
            y,
            chunks: Vec::new(),
            loaded: false,
            has_data: false,
            dirty: false,
            last_access: 0,
        };
        let expected = bytes(&extracted::mcd_file_name(&rust_cell, &gs));
        writeln!(
            test,
            "    assert native__mcd__McdCell_file_name(mcdCellFixture({x}, {y}), popmanGsFixture()).encoded == {expected}"
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"zpop file unix bytes\" {\n");
    for (label, name) in [
        ("ids", "zpop_ids.bin"),
        ("unicode", "猫/λ.bin"),
        ("empty", ""),
        ("separators", "a//../b.bin"),
        ("absolute looking", "/absolute.bin"),
    ] {
        let mut native = Native::new(5489);
        native.gs = fixture_gs();
        let expected = bytes(&extracted::native_zpop_file(&native, name));
        writeln!(
            test,
            "    // {label}\n    assert native__popman__Native_zpop_file(popmanNativeFixture(), {}).encoded == {expected}",
            q(name)
        )
        .unwrap();
    }
    test.push_str("}\n");

    test.push_str("test \"popman cell file unix bytes\" {\n");
    for (x0, y0, x1, y1, index) in [
        (0, 0, -2, 3, 0),
        (-2, 3, 7, -9, 1),
        (i16::MIN, i16::MAX, i16::MAX, i16::MIN, 1),
    ] {
        let mut native = Native::new(5489);
        native.gs = fixture_gs();
        native.worker.cells = vec![cell(x0, y0), cell(x1, y1)];
        let expected = bytes(&extracted::native_cell_file(&native, index));
        writeln!(
            test,
            "    assert native__popman__Native_cell_file(popmanNativeCells({x0}, {y0}, {x1}, {y1}), {index}u64).encoded == {expected}"
        )
        .unwrap();
    }
    test.push_str("}\n");
    std::fs::write(output.join("popman_file_names_test.blood"), test)?;
    std::fs::write(
        output.join("popman_file_names_negative.blood"),
        "namespace ba_pz_popman\ntest \"popman cell file index traps\" {\n    let ignored = native__popman__Native_cell_file(popmanNativeCells(0, 0, 1, 1), 2u64)\n}\n",
    )
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    generate_fs(output)?;
    generate_popman(output)
}
