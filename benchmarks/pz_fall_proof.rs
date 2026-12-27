//! Compare fall resets against the linked character implementation.
use pz_characters::character::fall::{FallDamage, FallSeverity};
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_scripts::ScriptManager;
use std::fmt::Write;
use std::fs;
use std::path::Path;

// The translator writes one declaration per line. Ignore commas in tuples,
// array types and type arguments when splitting the fields of a projection.
fn fields(body: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    body.split(move |c| match c {
        '(' | '[' | '<' => {
            depth += 1;
            false
        }
        ')' | ']' | '>' => {
            depth = depth.saturating_sub(1);
            false
        }
        ',' => depth == 0,
        _ => false,
    })
    .map(str::trim)
    .filter(|s| !s.is_empty())
}

// Supply inert values for unrelated fields of the projected character.
// The tests set all inputs read by the reset methods explicitly.
pub(crate) fn initial_value(modules: &[String], ns: &str, ty: &str) -> String {
    match ty {
        "bool" => return "false".into(),
        "str" => return "\"\"".into(),
        "f32" | "f64" => return format!("0.0{ty}"),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => return format!("0{ty}"),
        "fn(str) -> i32" => return "ba_pz_scripts.string_hash".into(),
        _ if ty.starts_with("Option<") => return ".None".into(),
        _ if ty.starts_with("Vec<") => return "[]".into(),
        _ if ty.starts_with("Map<") => return "Map.new()".into(),
        _ => {}
    }
    if let Some(body) = ty.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        let values: Vec<_> = fields(body)
            .map(|t| initial_value(modules, ns, t))
            .collect();
        return format!("({})", values.join(", "));
    }
    if let Some(body) = ty.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let (element, count) = body.rsplit_once(';').expect("fixed-size array");
        let values = vec![initial_value(modules, ns, element); count.trim().parse().unwrap()];
        return format!("[{}]", values.join(", "));
    }
    let (owner, ty) = ty.split_once('.').unwrap_or((ns, ty));
    let name = ty.split('<').next().unwrap();
    let module = modules
        .iter()
        .find(|s| s.lines().next() == Some(&format!("namespace {owner}")))
        .unwrap_or_else(|| panic!("missing namespace {owner}"));
    for line in module.lines() {
        let Some((head, body)) = line.split_once(" { ") else {
            continue;
        };
        let head = head.split('<').next().unwrap();
        let body = body.trim_end_matches(" }");
        if head.strip_prefix("pub enum ") == Some(name) {
            return format!(".{}", fields(body).next().unwrap());
        }
        if head.strip_prefix("pub struct ") == Some(name) {
            let values: Vec<_> = fields(body)
                .map(|field| {
                    let (key, field_ty) = field.split_once(": ").expect("named field");
                    format!("{key}: {}", initial_value(modules, owner, field_ty))
                })
                .collect();
            return format!("{owner}.{ty} {{ {} }}", values.join(", "));
        }
    }
    panic!("unknown projected type {owner}.{ty}")
}

fn check_damage(tests: &mut String, name: &str, damage: FallDamage) {
    writeln!(
        tests,
        "    assert {name}.impact_iso_speed.to_bits() == {}u32",
        damage.impact_iso_speed.to_bits()
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {name}.damaging_fall == {}",
        damage.damaging_fall
    )
    .unwrap();
    writeln!(
        tests,
        "    assert match {name}.severity {{ .{} => true, _ => false }}",
        damage.severity.name()
    )
    .unwrap();
}

pub(crate) fn workspace_modules(output: &Path) -> std::io::Result<Vec<String>> {
    let mut paths = fs::read_dir(output)?
        .map(|entry| entry.map(|e| e.path().join("mod.blood")))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    paths.sort();
    paths.into_iter().map(fs::read_to_string).collect()
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let modules = workspace_modules(output)?;
    let view = initial_value(&modules, "ba_pz_characters", "GameCharacterView");
    let mut damage = FallDamage {
        impact_iso_speed: 7.25,
        damaging_fall: true,
        severity: FallSeverity::Lethal,
    };
    let scripts = ScriptManager::new();
    let mut c = GameCharacter::<()>::new(&scripts, CharacterKind::Zombie);
    c.id = 4242;
    c.fall_damage = damage;
    c.vars.fall_damaging = true;
    c.vars.fall_light = true;
    c.vars.fall_hard = true;
    c.vars.fall_more_than_hard = true;
    c.vars.fall_impact_severity = "Lethal";
    let mut tests = format!(
        r#"namespace ba_pz_characters
test "repeated fall resets" {{
    let c = {view}
    c.id = 4242
    c.kind = CharacterKind.Zombie
    let f = FallDamage {{ impact_iso_speed: 7.25f32, damaging_fall: true, severity: FallSeverity.Lethal }}
    c.fall_damage = f
    c.vars.fall_damaging = true
    c.vars.fall_light = true
    c.vars.fall_hard = true
    c.vars.fall_more_than_hard = true
    c.vars.fall_impact_severity = "Lethal"
"#
    );
    for _ in 0..2 {
        damage.reset();
        tests.push_str("    character__fall__FallDamage_reset(mut f)\n");
        check_damage(&mut tests, "f", damage);
        c.clear_fall_damage();
        tests.push_str("    character__GameCharacter_I__clear_fall_damage<()>(mut c)\n");
        check_damage(&mut tests, "c.fall_damage", c.fall_damage);
        writeln!(tests, "    assert c.id == {}", c.id).unwrap();
        writeln!(
            tests,
            "    assert match c.kind {{ .{:?} => true, _ => false }}",
            c.kind
        )
        .unwrap();
        writeln!(
            tests,
            "    assert c.vars.fall_damaging == {}",
            c.vars.fall_damaging
        )
        .unwrap();
        writeln!(
            tests,
            "    assert c.vars.fall_light == {}",
            c.vars.fall_light
        )
        .unwrap();
        writeln!(tests, "    assert c.vars.fall_hard == {}", c.vars.fall_hard).unwrap();
        writeln!(
            tests,
            "    assert c.vars.fall_more_than_hard == {}",
            c.vars.fall_more_than_hard
        )
        .unwrap();
        writeln!(
            tests,
            "    assert c.vars.fall_impact_severity == {:?}",
            c.vars.fall_impact_severity
        )
        .unwrap();
    }
    tests.push_str("}\n");
    fs::write(output.join("fall_damage_test.blood"), tests)
}
