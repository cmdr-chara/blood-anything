//! Rust-oracle tests for the world-map renderer zoom and option methods.
use crate::view_record;
use pz_worldmap::WorldMap;
use pz_worldmap::renderer::{BOOLEAN_OPTIONS, WorldMapRenderer};
use std::fmt::Write;
use std::path::Path;

fn f32lit(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn f64lit(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn map_view(types: &str, min_x: i32, min_y: i32, max_x: i32, max_y: i32) -> String {
    view_record(
        types,
        "WorldMapView",
        &[
            ("min_x", min_x.to_string()),
            ("min_y", min_y.to_string()),
            ("max_x", max_x.to_string()),
            ("max_y", max_y.to_string()),
        ],
    )
}

fn drawer_view(types: &str, renderer: &str, map: &str) -> String {
    let input = view_record(types, "DrawInputsView", &[("map", map.into())]);
    let vbo = view_record(types, "Vbo", &[("polygon_mode", "PolygonMode.Fill".into())]);
    view_record(
        types,
        "DrawerView",
        &[
            ("r", renderer.into()),
            ("inp", input),
            ("mvp", "ba_pz_joml.Matrix4f_identity()".into()),
            ("vbo", vbo),
        ],
    )
}

fn option_index(tests: &mut String, renderer: &WorldMapRenderer) {
    for (index, (name, default)) in BOOLEAN_OPTIONS.iter().enumerate() {
        assert_eq!(renderer.get_option_index(name), Some(index));
        writeln!(
            tests,
            "    assert match opt_index({name:?}) {{ .Some(i) => i == {index}u64, .None => false }}"
        )
        .unwrap();
        writeln!(tests, "    assert match renderer__WorldMapRenderer_get_option_index(r, {name:?}) {{ .Some(i) => i == {index}u64, .None => false }}").unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_boolean(r, {name:?}) == {default}"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_opt(r, {name:?}) == {default}"
        )
        .unwrap();
    }
    for name in [
        "",
        "dimunsharedsymbols",
        "DimUnsharedSymbols ",
        "é中",
        "NoSuchOption",
    ] {
        assert_eq!(renderer.get_option_index(name), None);
        writeln!(tests, "    assert opt_index({name:?}).is_none()").unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_option_index(r, {name:?}).is_none()"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_boolean(r, {name:?}) == false"
        )
        .unwrap();
    }
}

fn constructors_and_options(types: &str) -> String {
    let renderer = WorldMapRenderer::new();
    let default_renderer = WorldMapRenderer::default();
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap renderer constructors and options\" {\n",
    );
    tests.push_str("    let r = renderer__WorldMapRenderer_new()\n    let rd = renderer__WorldMapRenderer_default()\n");
    for variable in ["r", "rd"] {
        for (field, expected) in [
            ("has_map", "false".to_string()),
            ("x", "0".to_string()),
            ("y", "0".to_string()),
            ("width", "0".to_string()),
            ("height", "0".to_string()),
            ("zoom", "0".to_string()),
            ("transition_to", "false".to_string()),
            ("transition_to_start_ms", "0".to_string()),
            ("view_change_time", "0".to_string()),
            ("is_isometric", "false".to_string()),
            ("first_update", "false".to_string()),
            ("drop_shadow_width", "12".to_string()),
        ] {
            writeln!(tests, "    assert {variable}.{field} == {expected}").unwrap();
        }
        for field in [
            "zoom_f",
            "display_zoom_f",
            "center_world_x",
            "center_world_y",
            "zoom_ui_x",
            "zoom_ui_y",
            "zoom_world_x",
            "zoom_world_y",
            "transition_from_world_x",
            "transition_from_world_y",
            "transition_from_zoom_f",
            "transition_to_world_x",
            "transition_to_world_y",
            "transition_to_zoom_f",
        ] {
            writeln!(tests, "    assert {variable}.{field}.to_bits() == 0u32").unwrap();
        }
        writeln!(
            tests,
            "    assert {variable}.max_zoom.to_bits() == {}u32",
            18.0f32.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_option_count({variable}) == {}u64",
            BOOLEAN_OPTIONS.len()
        )
        .unwrap();
        for (row, col, expected) in [(0, 0, 1.0f32), (0, 1, 0.0), (1, 1, 1.0), (3, 3, 1.0)] {
            for matrix in ["projection", "model_view", "model_view_projection"] {
                writeln!(
                    tests,
                    "    assert {variable}.{matrix}.m[{row}][{col}].to_bits() == {}u32",
                    expected.to_bits()
                )
                .unwrap();
            }
        }
        writeln!(
            tests,
            "    assert {variable}.model_view_change.x.to_bits() == 0u32"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert {variable}.model_view_change.y.to_bits() == 0u32"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert {variable}.model_view_change.z.to_bits() == 0u32"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert {variable}.model_view_change.w.to_bits() == {}u32",
            1.0f32.to_bits()
        )
        .unwrap();
    }
    assert_eq!(renderer.get_option_count(), BOOLEAN_OPTIONS.len());
    assert_eq!(default_renderer.get_option_count(), BOOLEAN_OPTIONS.len());
    option_index(&mut tests, &renderer);

    for (name, default) in [
        ("DimUnsharedSymbols", -0.0),
        ("NoSuchOption", 42.5),
        ("Isometric", f64::from_bits(0x7ff8000012345678)),
    ] {
        let actual = renderer.get_double(name, default);
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_double(r, {name:?}, {}).to_bits() == {}u64",
            f64lit(default),
            actual.to_bits()
        )
        .unwrap();
    }
    writeln!(
        tests,
        "    assert renderer__WorldMapRenderer_is_dim_unshared_symbols(r) == false"
    )
    .unwrap();

    tests.push_str("    let rdim = renderer__WorldMapRenderer_new()\n");
    tests.push_str(
        "    renderer__WorldMapRenderer_set_boolean(mut rdim, \"DimUnsharedSymbols\", true)\n",
    );
    let map = map_view(types, 0, 0, 255, 255);
    let drawer = drawer_view(types, "rdim", &map);
    writeln!(tests, "    let drawer = {drawer}").unwrap();
    writeln!(
        tests,
        "    assert draw__Drawer__a__opt(drawer, \"DimUnsharedSymbols\") == true"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert draw__Drawer__a__opt(drawer, \"Players\") == false"
    )
    .unwrap();
    writeln!(
        tests,
        "    assert draw__Drawer__a__opt(drawer, \"NoSuchOption\") == false"
    )
    .unwrap();
    tests.push_str("}\n");
    tests
}

fn boolean_mutation() -> String {
    let mut renderer = WorldMapRenderer::new();
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap boolean mutation\" {\n    let r = renderer__WorldMapRenderer_new()\n",
    );
    let operations = [
        ("DimUnsharedSymbols", true),
        ("Players", true),
        ("Isometric", false),
        ("NoSuchOption", true),
        ("", true),
        ("DimUnsharedSymbols", false),
    ];
    for (step, (name, value)) in operations.into_iter().enumerate() {
        renderer.set_boolean(name, value);
        writeln!(
            tests,
            "    renderer__WorldMapRenderer_set_boolean(mut r, {name:?}, {value})"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_boolean(r, {name:?}) == {}",
            renderer.get_boolean(name)
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_opt(r, {name:?}) == {}",
            renderer.get_boolean(name)
        )
        .unwrap();
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_is_dim_unshared_symbols(r) == {}",
            renderer.is_dim_unshared_symbols()
        )
        .unwrap();
        for (index, (option, _)) in BOOLEAN_OPTIONS.iter().enumerate() {
            writeln!(
                tests,
                "    assert ba_pz_core.config__ConfigOption_get_bool(r.options[{index}u64]) == {}",
                renderer.get_boolean(option)
            )
            .unwrap();
        }
        writeln!(
            tests,
            "    assert renderer__WorldMapRenderer_get_option_count(r) == {}u64",
            BOOLEAN_OPTIONS.len()
        )
        .unwrap();
        writeln!(tests, "    assert true // end mutation step {step}").unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn clamp_like(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}

struct ZoomCase {
    bounds: (i32, i32, i32, i32),
    view: (i32, i32, i32, i32),
    clamp_base: bool,
    infinite: bool,
    max_zoom: Option<f32>,
}

fn zoom_bounds(types: &str) -> String {
    let cases = [
        ZoomCase {
            bounds: (0, 0, 2559, 2559),
            view: (0, 0, 800, 600),
            clamp_base: true,
            infinite: false,
            max_zoom: None,
        },
        ZoomCase {
            bounds: (0, 0, 2559, 2559),
            view: (0, 0, 800, 600),
            clamp_base: false,
            infinite: false,
            max_zoom: None,
        },
        ZoomCase {
            bounds: (-512, 100, 4095, 1323),
            view: (-5, 7, 300, 900),
            clamp_base: true,
            infinite: false,
            max_zoom: None,
        },
        ZoomCase {
            bounds: (0, 0, 10239, 10239),
            view: (0, 0, 800, 600),
            clamp_base: true,
            infinite: false,
            max_zoom: None,
        },
        ZoomCase {
            bounds: (0, 0, 10239, 10239),
            view: (0, 0, 800, 600),
            clamp_base: true,
            infinite: true,
            max_zoom: None,
        },
        ZoomCase {
            bounds: (100, -200, 355, 55),
            view: (10, 20, 640, 480),
            clamp_base: false,
            infinite: false,
            max_zoom: Some(7.25),
        },
        ZoomCase {
            bounds: (100, -200, 355, 55),
            view: (10, 20, 640, 480),
            clamp_base: false,
            infinite: true,
            max_zoom: Some(30.0),
        },
    ];
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap zoom bounds\" {\n    provide { BaFfi } {\n",
    );
    for (case, input) in cases.into_iter().enumerate() {
        let (min_x, min_y, max_x, max_y) = input.bounds;
        let (x, y, width, height) = input.view;
        let mut map = WorldMap::new();
        map.set_bounds_in_squares(min_x, min_y, max_x, max_y);
        let mut renderer = WorldMapRenderer::new();
        renderer.set_map(x, y, width, height);
        renderer.set_boolean("ClampBaseZoomToPoint5", input.clamp_base);
        renderer.set_boolean("InfiniteZoom", input.infinite);
        if let Some(max_zoom) = input.max_zoom {
            renderer.set_max_zoom(max_zoom);
        }
        let base = renderer.get_base_zoom(&map);
        let max = renderer.get_max_zoom();
        writeln!(
            tests,
            "        let m{case} = {}",
            map_view(types, min_x, min_y, max_x, max_y)
        )
        .unwrap();
        writeln!(
            tests,
            "        let r{case} = renderer__WorldMapRenderer_new()"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_map(mut r{case}, {x}, {y}, {width}, {height})"
        )
        .unwrap();
        writeln!(tests, "        renderer__WorldMapRenderer_set_boolean(mut r{case}, \"ClampBaseZoomToPoint5\", {})", input.clamp_base).unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_boolean(mut r{case}, \"InfiniteZoom\", {})",
            input.infinite
        )
        .unwrap();
        if let Some(max_zoom) = input.max_zoom {
            writeln!(
                tests,
                "        renderer__WorldMapRenderer_set_max_zoom(mut r{case}, {})",
                f32lit(max_zoom)
            )
            .unwrap();
        }
        writeln!(tests, "        assert renderer__WorldMapRenderer_get_base_zoom(r{case}, m{case}).to_bits() == {}u32", base.to_bits()).unwrap();
        writeln!(
            tests,
            "        assert renderer__WorldMapRenderer_get_max_zoom(r{case}).to_bits() == {}u32",
            max.to_bits()
        )
        .unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn zoom_mutation(types: &str) -> String {
    let mut map = WorldMap::new();
    map.set_bounds_in_squares(0, 0, 2559, 2559);
    let mut renderer = WorldMapRenderer::new();
    renderer.set_map(0, 0, 800, 600);
    let map_blood = map_view(types, 0, 0, 2559, 2559);
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap set zoom state\" {\n    provide { BaFfi } {\n",
    );
    writeln!(tests, "        let m = {map_blood}").unwrap();
    tests.push_str("        let r = renderer__WorldMapRenderer_new()\n        renderer__WorldMapRenderer_set_map(mut r, 0, 0, 800, 600)\n");
    for zoom in [
        -1.0,
        0.0,
        10.5,
        14.25,
        24.0,
        30.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::from_bits(0x7fc01234),
    ] {
        renderer.set_zoom(&map, zoom);
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_zoom(mut r, m, {})",
            f32lit(zoom)
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r.zoom_f.to_bits() == {}u32",
            renderer.get_zoom_f().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r.display_zoom_f.to_bits() == {}u32",
            renderer.get_display_zoom_f().to_bits()
        )
        .unwrap();
        writeln!(tests, "        assert r.zoom == {}", renderer.get_zoom()).unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn reset_mutation(types: &str) -> String {
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap reset view state\" {\n    provide { BaFfi } {\n",
    );
    for (case, (width, height)) in [(800, 600), (0, 600), (800, 0), (-3, -7), (65536, 65536)]
        .into_iter()
        .enumerate()
    {
        let mut map = WorldMap::new();
        map.set_bounds_in_squares(-300, 200, 1244, 969);
        let mut renderer = WorldMapRenderer::new();
        renderer.set_map(0, 0, 800, 600);
        renderer.set_zoom(&map, 15.0);
        renderer.center_on(123.5, -45.25);
        renderer.set_map(1, 2, width, height);
        let display_before = renderer.get_display_zoom_f();
        renderer.reset_view(&map);
        let expected_ui_x = width as f32 / 2.0;
        let expected_ui_y = height as f32 / 2.0;
        writeln!(
            tests,
            "        let m{case} = {}",
            map_view(types, -300, 200, 1244, 969)
        )
        .unwrap();
        writeln!(
            tests,
            "        let r{case} = renderer__WorldMapRenderer_new()"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_map(mut r{case}, 0, 0, 800, 600)"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_zoom(mut r{case}, m{case}, {})",
            f32lit(15.0)
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_center_on(mut r{case}, {}, {})",
            f32lit(123.5),
            f32lit(-45.25)
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_map(mut r{case}, 1, 2, {width}, {height})"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_reset_view(mut r{case}, m{case})"
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_f.to_bits() == {}u32",
            renderer.get_zoom_f().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom == {}",
            renderer.get_zoom()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.center_world_x.to_bits() == {}u32",
            renderer.get_center_world_x().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.center_world_y.to_bits() == {}u32",
            renderer.get_center_world_y().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_world_x.to_bits() == {}u32",
            renderer.get_center_world_x().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_world_y.to_bits() == {}u32",
            renderer.get_center_world_y().to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_ui_x.to_bits() == {}u32",
            expected_ui_x.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_ui_y.to_bits() == {}u32",
            expected_ui_y.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.display_zoom_f.to_bits() == {}u32",
            display_before.to_bits()
        )
        .unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn transition_mutation(types: &str) -> String {
    let mut tests = String::from(
        "namespace ba_pz_worldmap\ntest \"worldmap transition state\" {\n    provide { BaFfi } {\n",
    );
    for (case, (target_zoom, now)) in [
        (5.0f32, -20i64),
        (14.25, 0),
        (30.0, i64::MAX - 7),
        (f32::from_bits(0x7fc01234), 123456789),
    ]
    .into_iter()
    .enumerate()
    {
        let mut map = WorldMap::new();
        map.set_bounds_in_squares(0, 0, 2559, 2559);
        let mut renderer = WorldMapRenderer::new();
        renderer.set_map(0, 0, 800, 600);
        renderer.set_zoom(&map, 15.0);
        renderer.center_on(123.5, -45.25);
        let from_x = renderer.get_center_world_x();
        let from_y = renderer.get_center_world_y();
        let from_zoom = renderer.get_display_zoom_f();
        let expected_zoom = clamp_like(
            target_zoom,
            renderer.get_base_zoom(&map),
            renderer.get_max_zoom(),
        );
        renderer.transition_to(&map, 1000.5, -2000.25, target_zoom, now);
        writeln!(
            tests,
            "        let m{case} = {}",
            map_view(types, 0, 0, 2559, 2559)
        )
        .unwrap();
        writeln!(
            tests,
            "        let r{case} = renderer__WorldMapRenderer_new()"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_map(mut r{case}, 0, 0, 800, 600)"
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_set_zoom(mut r{case}, m{case}, {})",
            f32lit(15.0)
        )
        .unwrap();
        writeln!(
            tests,
            "        renderer__WorldMapRenderer_center_on(mut r{case}, {}, {})",
            f32lit(123.5),
            f32lit(-45.25)
        )
        .unwrap();
        writeln!(tests, "        renderer__WorldMapRenderer_transition_to(mut r{case}, m{case}, {}, {}, {}, {now}i64)", f32lit(1000.5), f32lit(-2000.25), f32lit(target_zoom)).unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_from_world_x.to_bits() == {}u32",
            from_x.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_from_world_y.to_bits() == {}u32",
            from_y.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_from_zoom_f.to_bits() == {}u32",
            from_zoom.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_to_world_x.to_bits() == {}u32",
            1000.5f32.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_to_world_y.to_bits() == {}u32",
            (-2000.25f32).to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_to_zoom_f.to_bits() == {}u32",
            expected_zoom.to_bits()
        )
        .unwrap();
        writeln!(tests, "        assert r{case}.transition_to == true").unwrap();
        writeln!(
            tests,
            "        assert r{case}.transition_to_start_ms == {now}i64"
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.center_world_x.to_bits() == {}u32",
            from_x.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.center_world_y.to_bits() == {}u32",
            from_y.to_bits()
        )
        .unwrap();
        writeln!(
            tests,
            "        assert r{case}.zoom_f.to_bits() == {}u32",
            renderer.get_zoom_f().to_bits()
        )
        .unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_worldmap/mod.blood"))?;
    let mut tests = constructors_and_options(&types);
    tests.push_str(&boolean_mutation());
    tests.push_str(&zoom_bounds(&types));
    tests.push_str(&zoom_mutation(&types));
    tests.push_str(&reset_mutation(&types));
    tests.push_str(&transition_mutation(&types));
    std::fs::write(output.join("worldmap_renderer_test.blood"), tests)
}
