//! Structural zero-valued expressions for translated workspace view types.
//!
//! The oracle needs values for large projection structs even when only a few
//! fields are relevant to the behavior under test. This helper derives those
//! values from the `.blood` type declarations in the translation output, so it
//! follows field and type changes instead of freezing one monolithic literal.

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
                    return Some((text[start + 1..start + offset].to_string(), start + offset + 1));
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
                    return Some((text[open + 1..open + offset].to_string(), open + offset + 1));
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
    text.lines()
        .find_map(|line| line.strip_prefix("namespace ").map(str::trim).map(str::to_string))
}

fn parse_type_file(text: &str, types: &mut Types) {
    let Some(namespace) = namespace_of(text) else { return };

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
        types.structs.entry((namespace.clone(), name)).or_insert(StructDef {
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
        types.enums.entry((namespace.clone(), name)).or_insert(EnumDef {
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
        let text = fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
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
    if ty == "fn(str) -> i32" {
        return Ok("fallTestHash".to_string());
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
    let qualified = if namespace == "ba_pz_characters" {
        name.clone()
    } else {
        format!("{namespace}.{name}")
    };
    if let Some(def) = types.structs.get(&key) {
        let local: HashMap<String, String> = def
            .params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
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
            .zip(args.iter().cloned())
            .collect();
        if let Some((variant, _)) = def.variants.iter().find(|(_, payload)| payload.is_empty()) {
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
