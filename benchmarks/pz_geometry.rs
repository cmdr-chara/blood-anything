//! Compile private geometry routines from the pinned workspace beside their callers.
use pz_iso_render::vispoly::{CIRCLE_RADIUS, VisionFrame};
use pz_render::{Sprite, Texture, color_to_abgr, image::ImageData, iso::TILE_SCALE};
use pz_worldmap::{draw::MapDraw, vbo::Vert};
use std::{fmt::Write, path::Path};

include!("plane.rs");
include!("ground.rs");
include!("inset.rs");
include!("edge.rs");
include!("roads.rs");
include!("cone.rs");

fn planes() -> String {
    let mut tests = String::from("namespace ba_pz_render\n");
    for (i, matrix) in [
        [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        [[0., 1., 3.], [2., 0., 1.], [0., 2., 4.]],
        [[1., 1., 0.], [-1., 3., 4.], [1., 0., 2.]],
        [[1., 2., 3.], [2., 4., 6.], [3., 6., 9.]],
        [[1e-13, 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        [[1e-12, 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    ]
    .into_iter()
    .enumerate()
    {
        let v = [3., -1., 5.];
        writeln!(
            tests,
            "test \"pivot {i}\" {{\n    let solution = solve3({matrix:?}, {v:?})"
        )
        .unwrap();
        if let Some(x) = solve3(matrix, v) {
            tests.push_str(
                "    let x = match solution { .Some(value) => value, .None => { assert false } }\n",
            );
            for (j, value) in x.iter().enumerate() {
                writeln!(
                    tests,
                    "    assert x[{j}].to_bits() == {}u64",
                    value.to_bits()
                )
                .unwrap();
            }
        } else {
            tests.push_str("    assert solution.is_none()\n");
        }
        tests.push_str("}\n");
    }
    for (i, pts) in [
        vec![],
        vec![[0., 0., 1.], [1., 1., 2.], [2., 2., 3.]],
        vec![[0., 0., 2.], [1., 0., 3.], [0., 1., 0.], [1., 1., 1.]],
        vec![[0., 0., 2.], [1., 0., 3.], [0., 1., 0.], [1., 1., 1.25]],
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(tests, "test \"fit plane {i}\" {{\n    let pts: Vec<[f64; 3]> = {pts:?}\n    let result = fit(pts)").unwrap();
        if let Some((plane, rms)) = fit(&pts) {
            tests.push_str("    let (plane, rms) = match result { .Some(value) => value, .None => { assert false } }\n");
            for (j, value) in plane.iter().enumerate() {
                writeln!(
                    tests,
                    "    assert plane[{j}].to_bits() == {}u64",
                    value.to_bits()
                )
                .unwrap();
            }
            writeln!(tests, "    assert rms.to_bits() == {}u64", rms.to_bits()).unwrap();
            for (j, point) in pts.iter().enumerate() {
                writeln!(
                    tests,
                    "    assert residual(plane, pts[{j}]).to_bits() == {}u64",
                    residual(plane, point).to_bits()
                )
                .unwrap();
            }
        } else {
            tests.push_str("    assert result.is_none()\n");
        }
        tests.push_str("}\n");
    }
    tests
}

fn puddles() -> String {
    let pixels = vec![255, 0, 7, 255, 1, 71, 2, 255, 30, 80, 255, 255, 6, 7, 8, 0];
    let image = ImageData::from_pixels(2, 2, pixels.clone());
    let mut tests = String::from("namespace ba_pz_iso_render\n");
    for (i, (uv, dir, size)) in [
        ([0., 0.], [0., 0., 1.], 1.),
        ([-13.7, 48.31], [1., 0., 0.], 0.66),
        ([0.15, -0.27], [0., 1., 0.], 0.4),
        ([19.31, -0.758], [0.5, 0.5, 0.5], 1.),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(tests, "test \"puddle {i}\" {{\n    provide {{ BaFfi }} {{").unwrap();
        writeln!(
            tests,
            "        let dir: [f32; 3] = {dir:?}\n        let uv: [f32; 2] = {uv:?}"
        )
        .unwrap();
        for (name, expected) in [("hash", hash(dir)), ("noise", noise(dir))] {
            writeln!(
                tests,
                "        assert {name}(dir).to_bits() == {}u32",
                expected.to_bits()
            )
            .unwrap();
        }
        writeln!(
            tests,
            "        assert perlin_level(uv, dir, {size:?}f32).to_bits() == {}u32",
            perlin_level(uv, dir, size).to_bits()
        )
        .unwrap();
        writeln!(tests, "        let pixels: Vec<u8> = {pixels:?}\n        let image = ba_pz_render.image__ImageData_from_pixels(2, 2, pixels)").unwrap();
        writeln!(tests, "        assert match texture_level(uv, dir, {size:?}f32, image) {{ .Some(value) => value.to_bits() == {}u32, .None => false }}", texture_level(uv,dir,size,&image).unwrap().to_bits()).unwrap();
        tests.push_str("    }\n}\n");
    }
    tests
}

fn roads() -> String {
    let mut tests = String::from("namespace ba_pz_worldgen\n");
    for (i, coords) in [
        vec![(0., 0.), (2., 0.), (0., 2.)],
        vec![(0., 0.), (2., 0.), (0., 2.), (2., 2.)],
        vec![(0., 0.), (2., 0.), (0., 2.), (1., 1.), (1., -1.)],
    ]
    .into_iter()
    .enumerate()
    {
        let pts: Vec<_> = coords.iter().map(|&(x, y)| V2 { x, y }).collect();
        let input = pts
            .iter()
            .map(|p| format!("V2 {{ x: {:?}f64, y: {:?}f64 }}", p.x, p.y))
            .collect::<Vec<_>>()
            .join(", ");
        let mesh = Delaunay {
            pts: pts.clone(),
            soup: vec![Tri { a: 0, b: 1, c: 2 }],
        };
        writeln!(tests,"test \"road triangles {i}\" {{\n    let points: Vec<V2> = [{input}]\n    let mesh = Delaunay {{ pts: points, soup: [Tri {{ a: 0, b: 1, c: 2 }}] }}").unwrap();
        for (j, (x, y)) in [(0., 0.), (1., 1.), (-2., 1.)].into_iter().enumerate() {
            let e = mesh.nearest_edge(V2 { x, y });
            writeln!(tests,"    let e{j} = roads__Delaunay_nearest_edge(mesh, V2 {{ x: {x:?}f64, y: {y:?}f64 }})\n    assert e{j}.a == {} && e{j}.b == {}",e.a,e.b).unwrap();
        }
        let (vertices, edges) = Delaunay::triangulate(&pts);
        writeln!(tests,"    let input: Vec<V2> = [{input}]\n    let (verts, edges) = roads__Delaunay_triangulate(input)\n    assert verts.len() == {}\n    assert edges.len() == {}",vertices.len(),edges.len()).unwrap();
        for (j, p) in vertices.iter().enumerate() {
            writeln!(
                tests,
                "    assert verts[{j}].x.to_bits() == {}u64 && verts[{j}].y.to_bits() == {}u64",
                p.x.to_bits(),
                p.y.to_bits()
            )
            .unwrap();
        }
        for (j, e) in edges.iter().enumerate() {
            writeln!(
                tests,
                "    assert edges[{j}].a == {} && edges[{j}].b == {}",
                e.a, e.b
            )
            .unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn vision() -> String {
    let mut tests = String::from("namespace ba_pz_iso_render\n");
    for (i, (cone, circle)) in [(0., false), (-0., false), (-0.5, true), (0.75, true)]
        .into_iter()
        .enumerate()
    {
        let frame = VisionFrame {
            use_circle: circle,
            ..Default::default()
        };
        let calc = Calc {
            v: &frame,
            px: 0.,
            py: 0.,
            vision_cone: cone,
            look_angle: 0.,
            look: [1., 0.],
            dirs: [0.; 4],
            verts: vec![],
        };
        writeln!(tests,"test \"vision {i}\" {{\n    let v = vispoly__VisionFrame_default()\n    v.use_circle = {circle}\n    let calc = Calc {{ v: v, px: 0.0, py: 0.0, vision_cone: {cone:?}f32, look_angle: 0.0, look: [1.0,0.0], dirs: [0.0,0.0,0.0,0.0], verts: [] }}").unwrap();
        for (x, y) in [(0, 0), (1, 0), (-3, 0), (-1, -1), (0, 5), (39, 0), (40, 0)] {
            let expected = calc.in_view_cone(x as f32, y as f32, (x + 1) as f32, y as f32);
            writeln!(tests,"    assert vispoly__Calc_____in_view_cone(calc, {x}.0, {y}.0, {}.0, {y}.0) == {expected}",x+1).unwrap();
            writeln!(
                tests,
                "    assert vispoly__Calc_____square_in_view_cone(calc, {x}, {y}) == {}",
                calc.square_in_view_cone(x, y)
            )
            .unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn insets() -> String {
    let mut tests = String::from("namespace ba_pz_world3d\n");
    for (i, (width, height)) in [(64, 128), (100, 50), (2, 2)].into_iter().enumerate() {
        let mut tex = Texture::empty("");
        tex.width = width;
        tex.height = height;
        let mut verts = [[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0.5, 0.5]].map(|f| Vtx {
            s: f[0],
            t: f[1],
            f,
        });
        writeln!(tests, "test \"inset {i}\" {{\n    provide {{ BaFfi }} {{\n        let tex = ba_pz_render.Texture_empty(\"\")\n        tex.width = {width}\n        tex.height = {height}\n        let vertices: Vec<Vtx> = [").unwrap();
        for v in &verts {
            writeln!(
                tests,
                "            Vtx {{ s: {:?}, t: {:?}, f: {:?} }},",
                v.s, v.t, v.f
            )
            .unwrap();
        }
        tests.push_str("        ]\n        inset_fracs(tex, mut vertices)\n");
        inset_fracs(&tex, &mut verts);
        for (j, v) in verts.iter().enumerate() {
            writeln!(
                tests,
                "        assert vertices[{j}].s == {:?}f32 && vertices[{j}].t == {:?}f32",
                v.s, v.t
            )
            .unwrap();
            for (k, value) in v.f.iter().enumerate() {
                writeln!(
                    tests,
                    "        assert vertices[{j}].f[{k}].to_bits() == {}u32",
                    value.to_bits()
                )
                .unwrap();
            }
        }
        tests.push_str("    }\n}\n");
    }
    tests
}

fn edges() -> String {
    use pz_joml::Matrix4f;
    let mut tests = String::from("namespace ba_pz_lua_api\n");
    let draw = MapDraw {
        x: 2,
        y: 4,
        width: 128,
        height: 64,
        projection: Matrix4f::identity(),
        model_view: Matrix4f::identity(),
        model_view_projection: Matrix4f::identity(),
        wireframe: false,
        vbo: Default::default(),
        aborted: None,
    };
    let a = Vert {
        x: 0.,
        y: 0.,
        z: 0.,
        u: 0.25,
        v: 0.5,
        color: [1., 0., 0., 1.],
    };
    for (i, (x, y)) in [(0., 0.), (1., 0.), (-0.25, 0.5), (f32::INFINITY, 0.)]
        .into_iter()
        .enumerate()
    {
        let b = Vert {
            x,
            y,
            z: 0.,
            u: 1.,
            v: 0.,
            color: [0., 1., 0., 1.],
        };
        writeln!(
            tests,
            "test \"map edge {i}\" {{\n    provide {{ BaFfi }} {{"
        )
        .unwrap();
        tests.push_str("        let id = ba_pz_joml.Matrix4f_identity()
        let vbo = ba_pz_worldmap.Vbo { runs: [], cur: .None, polygon_mode: .Fill }
        let d = ba_pz_worldmap.MapDraw { x: 2, y: 4, width: 128, height: 64, projection: id, model_view: id, model_view_projection: id, wireframe: false, vbo: vbo, aborted: .None }
");
        for (name, v) in [("a", a), ("b", b)] {
            writeln!(tests, "        let {name} = ba_pz_worldmap.Vert {{ x: f32.from_bits({}u32), y: {:?}, z: 0.0, u: {:?}, v: {:?}, color: {:?} }}",v.x.to_bits(),v.y,v.u,v.v,v.color).unwrap();
        }
        tests.push_str("        let edge = polygon_edge(d, a, b, 3.0, .None)\n");
        if let Some(sprite) = polygon_edge(&draw, &a, &b, 3., None) {
            tests.push_str("        let s = match edge { .Some(value) => value, .None => { assert false } }\n        assert s.texture.is_none() && !s.flipped\n");
            for (name, values) in [
                ("x", sprite.x),
                ("y", sprite.y),
                ("u", sprite.u),
                ("v", sprite.v),
            ] {
                for (j, value) in values.iter().enumerate() {
                    writeln!(
                        tests,
                        "        assert s.{name}[{j}].to_bits() == {}u32",
                        value.to_bits()
                    )
                    .unwrap();
                }
            }
            for (j, color) in sprite.color.iter().enumerate() {
                writeln!(tests, "        assert s.color[{j}] == {color}u32").unwrap();
            }
        } else {
            tests.push_str("        assert edge.is_none()\n");
        }
        tests.push_str("    }\n}\n");
    }
    tests
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    for (name, source) in [
        ("plane", planes()),
        ("puddle", puddles()),
        ("roads", roads()),
        ("vision", vision()),
        ("inset", insets()),
        ("edge", edges()),
    ] {
        std::fs::write(output.join(format!("geometry_{name}_test.blood")), source)?;
    }
    Ok(())
}
