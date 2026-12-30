//! Rust-oracle tests for zone constructors and renderer sprite defaults.
use pz_iso_render::world::SpriteInfo;
use pz_world::{Zone, ZoneGeometryType, ZoneTables};
use std::fmt::Write;
use std::path::Path;

fn blood_i32s(points: &[i32]) -> String {
    let mut out = String::from("[");
    for (index, point) in points.iter().enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        write!(out, "{point}").unwrap();
    }
    out.push(']');
    out
}

fn blood_strings(values: &[String]) -> String {
    let mut out = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        write!(out, "{value:?}").unwrap();
    }
    out.push(']');
    out
}

fn zone_assertions(tests: &mut String, variable: &str, zone: &Zone) {
    writeln!(tests, "    assert {variable}.name == {:?}", zone.name).unwrap();
    writeln!(
        tests,
        "    assert {variable}.zone_type == {:?}",
        zone.zone_type
    )
    .unwrap();
    match zone.get_original_name() {
        Some(name) => writeln!(
            tests,
            "    assert match {variable}.original_name {{ .Some(n) => n == {name:?}, .None => false }}"
        )
        .unwrap(),
        None => writeln!(tests, "    assert {variable}.original_name.is_none()").unwrap(),
    }
    for (field, value) in [
        ("x", zone.x),
        ("y", zone.y),
        ("z", zone.z),
        ("w", zone.w),
        ("h", zone.h),
        ("polyline_width", zone.polyline_width),
        ("hour_last_seen", zone.hour_last_seen),
        ("last_action_timestamp", zone.last_action_timestamp),
    ] {
        writeln!(tests, "    assert {variable}.{field} == {value}").unwrap();
    }
    writeln!(
        tests,
        "    assert match {variable}.geometry_type {{ .{:?} => true, _ => false }}",
        zone.geometry_type
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {variable}.points == {}",
        blood_i32s(&zone.points)
    )
    .unwrap();
    writeln!(
        tests,
        "    assert {variable}.polyline_outline_points.is_none()"
    )
    .unwrap();
    for (field, value) in [
        (
            "is_preferred_zone_for_square",
            zone.is_preferred_zone_for_square,
        ),
        ("have_construction", zone.have_construction),
    ] {
        writeln!(tests, "    assert {variable}.{field} == {value}").unwrap();
    }
    writeln!(
        tests,
        "    assert match {variable}.kind {{ .Zone => true, _ => false }}"
    )
    .unwrap();
    writeln!(tests, "    assert {variable}.id.is_none()").unwrap();
}

fn zone_constructors() -> String {
    let mut tests =
        String::from("namespace ba_pz_world\ntest \"zone constructors and geometry variants\" {\n");
    let base = Zone::new("zône é", "plain", i32::MIN, -7, 3, 0, i32::MAX);
    tests.push_str(
        "    let znew = zones__Zone_new(\"zône é\", \"plain\", -2147483648, -7, 3, 0, 2147483647)\n",
    );
    zone_assertions(&mut tests, "znew", &base);

    let mut preferred = ZoneTables::default();
    preferred.preferred_zone_types.push("preferred".to_string());
    preferred.preferred_zone_types.push("other".to_string());
    let tables = format!(
        "ZoneTables {{ preferred_zone_types: {}, iso_direction_names: [] }}",
        blood_strings(&preferred.preferred_zone_types)
    );
    assert!(preferred.is_preferred_zone_for_square("preferred"));
    assert!(!preferred.is_preferred_zone_for_square("other-type"));
    writeln!(
        tests,
        "    assert zones__ZoneTables_is_preferred_zone_for_square({tables}, \"preferred\") == true"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert zones__ZoneTables_is_preferred_zone_for_square({tables}, \"other-type\") == false"
    )
    .unwrap();

    let cases = [
        (
            "rect",
            "plain",
            ZoneGeometryType::Invalid,
            None,
            99,
            -1,
            2,
            3,
            4,
            5,
            6,
        ),
        (
            "point",
            "preferred",
            ZoneGeometryType::Point,
            Some(Vec::new()),
            -5,
            10,
            -20,
            0,
            30,
            40,
            2,
        ),
        (
            "line",
            "preferred",
            ZoneGeometryType::Polyline,
            Some(vec![0, 0, 10, 0, 10, 10]),
            7,
            -100,
            200,
            -3,
            50,
            60,
            1,
        ),
        (
            "poly",
            "unpreferred",
            ZoneGeometryType::Polygon,
            Some(vec![i32::MIN, 0, i32::MAX, 4, -3, 8]),
            -3,
            i32::MAX - 1,
            i32::MIN + 2,
            4,
            2,
            3,
            0,
        ),
    ];
    for (variable, zone_type, geometry, points, width, x, y, z, w, h, table_kind) in cases {
        let zone = Zone::with_geometry(
            "geom",
            zone_type,
            x,
            y,
            z,
            w,
            h,
            geometry,
            points.as_deref(),
            width,
            &preferred,
        );
        let point_arg = match &points {
            Some(points) => format!("Option<[i32]>.Some({})", blood_i32s(points)),
            None => "Option<[i32]>.None".to_string(),
        };
        let table = if table_kind == 0 {
            "ZoneTables { preferred_zone_types: [], iso_direction_names: [] }".to_string()
        } else {
            tables.clone()
        };
        writeln!(
            tests,
            "    let z{variable} = zones__Zone_with_geometry(\"geom\", {zone_type:?}, {x}, {y}, {z}, {w}, {h}, ZoneGeometryType.{geometry:?}, {point_arg}, {width}, {table})"
        )
        .unwrap();
        zone_assertions(&mut tests, &format!("z{variable}"), &zone);
    }
    tests.push_str("}\n");
    tests
}

fn sprite_default() -> String {
    let sprite = SpriteInfo::default();
    let mut tests = String::from(
        "namespace ba_pz_iso_render\ntest \"sprite info default\" {\n    let s = world__SpriteInfo_default()\n",
    );
    writeln!(tests, "    assert s.name == {:?}", sprite.name).unwrap();
    writeln!(tests, "    assert s.tileset == {:?}", sprite.tileset).unwrap();
    for (field, value) in [
        ("tile_sheet_index", sprite.tile_sheet_index),
        ("soff_x", sprite.soff_x),
        ("soff_y", sprite.soff_y),
        ("render_layer", sprite.render_layer),
        ("depth_flags", sprite.depth_flags),
        ("grid_levels", sprite.grid_levels),
        ("grid_pos_z", sprite.grid_pos_z),
    ] {
        writeln!(tests, "    assert s.{field} == {value}").unwrap();
    }
    for field in [
        "cutaway_hint",
        "window_shape",
        "texture",
        "stairs",
        "depth_texture",
        "roof_plane",
    ] {
        writeln!(tests, "    assert s.{field}.is_none()").unwrap();
    }
    writeln!(
        tests,
        "    assert match s.tile_type {{ .{:?} => true, _ => false }}",
        sprite.tile_type
    )
    .unwrap();
    macro_rules! flag_assertions {
        ($($field:ident),+ $(,)?) => {$(
            writeln!(tests, "    assert s.flags.{} == {}", stringify!($field), sprite.flags.$field).unwrap();
        )+};
    }
    flag_assertions!(
        solidfloor,
        floor_overlay,
        diamond_floor,
        water,
        transparent_floor,
        unlit,
        invisible,
        no_wall_lighting,
        wall_se,
        wall_overlay,
        attached_n,
        attached_w,
        attached_e,
        attached_s,
        window_n,
        window_w,
        door_wall_n,
        door_wall_w,
        door_n,
        door_w,
        never_cutaway,
        door_trans,
        garage_door,
        wall_n,
        wall_w,
        wall_nw,
        hoppable_n,
        hoppable_w,
        floor_height_one_third,
        floor_height_two_thirds,
        force_render,
        transparent_n,
        transparent_w,
        exterior,
        attached_surface,
        attached_ceiling,
        vegitation,
        table_top
    );
    macro_rules! bool_assertions {
        ($($field:ident),+ $(,)?) => {$(
            writeln!(tests, "    assert s.{} == {}", stringify!($field), sprite.$field).unwrap();
        )+};
    }
    bool_assertions!(
        cut_n,
        cut_w,
        is_bush,
        can_be_removed,
        attached_floor,
        always_draw,
        force_ambient,
        solid,
        solid_trans,
        sloped,
        hide_for_water_render
    );
    for (index, component) in sprite.tint_mod.iter().enumerate() {
        writeln!(
            tests,
            "    assert s.tint_mod[{index}].to_bits() == {}u32",
            component.to_bits()
        )
        .unwrap();
    }
    tests.push_str("}\n");
    tests
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    std::fs::write(
        output.join("zone_constructors_test.blood"),
        zone_constructors(),
    )?;
    std::fs::write(
        output.join("sprite_info_default_test.blood"),
        sprite_default(),
    )
}
