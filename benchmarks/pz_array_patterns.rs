//! Compare PZ array patterns, chunk remainders and the fast_floor function item.
use pz_iso_render::{Camera, vispoly::polygon_vertices};
use pz_world3d::{camera::clamp_eye, mesh::Face};
use pz_worldmap::pyramid::ImagePyramid;
use std::{fmt::Write, fs, path::Path};

fn check_bits(test: &mut String, name: &str, values: &[f32]) {
    for (index, value) in values.iter().enumerate() {
        writeln!(
            test,
            "    assert {name}[{index}].to_bits() == {}u32",
            value.to_bits()
        )
        .unwrap();
    }
}

fn polygons() -> String {
    let camera = Camera {
        off_x: 17,
        off_y: -4,
        zoom: 1.0,
        x: -1.25,
        y: 3.75,
        z: 1.5,
        fix_jiggly_x: 0.0,
        fix_jiggly_y: 0.0,
        fix_jiggly_square_x: 0.0,
        fix_jiggly_square_y: 0.0,
    };
    let coords = [-1.5, 0.25, -0.0, 0.0, 3.0, 0.75, 9.25, -7.5, 1.0];
    let mut test = String::from("namespace ba_pz_iso_render\n");
    for len in 0..=coords.len() {
        let input = &coords[..len];
        let expected = polygon_vertices(&camera, input);
        writeln!(
            test,
            "test \"polygon prefix {len}\" {{
    let cam = Camera {{ off_x: 17, off_y: -4, zoom: 1.0, x: -1.25, y: 3.75, z: 1.5,
        fix_jiggly_x: 0.0, fix_jiggly_y: 0.0, fix_jiggly_square_x: 0.0, fix_jiggly_square_y: 0.0 }}
    let vertices: Vec<f32> = {input:?}
    let result = polygon_vertices(cam, vertices)
    assert result.len() == {}",
            expected.len()
        )
        .unwrap();
        for (i, row) in expected.iter().enumerate() {
            check_bits(&mut test, &format!("result[{i}]"), row);
        }
        test.push_str("}\n");
    }
    test
}

fn camera() -> String {
    let mut test = String::from("namespace ba_pz_world3d\n");
    for (i, depths) in [
        vec![],
        vec![-1.0],
        vec![0.5],
        vec![2.0, 1.0],
        vec![1.0, 2.0],
        vec![7.0],
    ]
    .into_iter()
    .enumerate()
    {
        let mut faces = Vec::new();
        writeln!(
            test,
            "test \"camera occlusion {i}\" {{\n    let faces: Vec<Face> = []"
        )
        .unwrap();
        for z in depths {
            let pos = [
                [-2.0, -2.0, z],
                [2.0, -2.0, z],
                [2.0, 2.0, z],
                [-2.0, 2.0, z],
            ];
            faces.push(Face {
                texture: pz_render::Texture::empty(""),
                pos,
                uv: [[0.0; 2]; 4],
                color: [0; 4],
                translucent: false,
            });
            writeln!(test, "    faces.push(move Face {{ texture: ba_pz_render.Texture_empty(\"\"), pos: {pos:?},
        uv: [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]], color: [0, 0, 0, 0], translucent: false }})").unwrap();
        }
        for (j, x) in [-0.5, 0.5].into_iter().enumerate() {
            let expected = clamp_eye([x, 0.0, 0.0], [x, 0.0, 5.0], &faces);
            writeln!(
                test,
                "    let eye{j} = clamp_eye([{x}, 0.0, 0.0], [{x}, 0.0, 5.0], faces)"
            )
            .unwrap();
            check_bits(&mut test, &format!("eye{j}"), &expected);
        }
        test.push_str("}\n");
    }
    test
}

fn tiles(zip: &str) -> String {
    let map = ImagePyramid::from_zip(zip);
    assert_eq!(
        [map.min_x, map.min_y, map.max_x, map.max_y],
        [-300, -128, 540, 650]
    );
    let mut test = String::from("namespace ba_pz_worldmap\n");
    for (x, y) in [(-3, 0), (-2, -1), (-1, 1), (0, 0), (2, 2), (3, 1)] {
        writeln!(test, "test \"map cell {x} {y}\" {{
    let p = ImagePyramidView {{ zip: .None, textures: Map.new(), missing: Set.new(), queue_cancel: [],
        request_number: 0, min_x: -300, min_y: -128, max_x: 540, max_y: 650, image_width: 840,
        image_height: 778, resolution: 1.0, clamp_s: 0, clamp_t: 0, min_filter: 0, mag_filter: 0,
        min_z: 0, max_z: 0, max_textures: 100, textures_loaded_this_frame: 0, required: Set.new() }}").unwrap();
        for (method, arg, expected) in [
            (
                "tiles_covering_cell_f",
                "3.5",
                map.tiles_covering_cell_f(x, y, 3.5),
            ),
            ("tiles_covering_cell", "0", map.tiles_covering_cell(x, y, 0)),
            ("tiles_covering_cell", "2", map.tiles_covering_cell(x, y, 2)),
        ] {
            let call = format!("pyramid__ImagePyramid_{method}(p, {x}, {y}, {arg})");
            match expected {
                Some([a,b,c,d]) => writeln!(test, "    assert match {call} {{ .Some(v) => v[0] == {a} && v[1] == {b} && v[2] == {c} && v[3] == {d}, .None => false }}"),
                None => writeln!(test, "    assert match {call} {{ .Some(_) => false, .None => true }}"),
            }.unwrap();
        }
        test.push_str("}\n");
    }
    test
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(&args[1]);
    fs::write(root.join("polygon_test.blood"), polygons()).unwrap();
    fs::write(root.join("occlusion_test.blood"), camera()).unwrap();
    fs::write(root.join("tile_bounds_test.blood"), tiles(&args[2])).unwrap();
}
