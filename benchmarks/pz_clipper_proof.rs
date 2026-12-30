//! Compare tie ordering, scan conversion and the Clipper64 intersection ring
//! against the same inputs in the pinned Rust workspace.

#[path = "clipper64_cxxsort.rs"]
mod clipper64_cxxsort;
#[path = "clipper6_cxxsort.rs"]
mod clipper6_cxxsort;

use pz_clipper::{ClipType as ClipType64, Clipper64, FillRule, PathType, Point64};
use pz_iso_render::weather_fx_mask::scan_triangle;
use std::fmt::Write;

fn sort_input(len: usize) -> Vec<(u64, u64)> {
    (0..len as u64).map(|i| ((i * 37 + 11) % 9, i)).collect()
}

fn sort_tests(namespace: &str, clipper6: bool) -> String {
    let mut out = format!(
        "namespace {namespace}\nfn less_pair_clipper_proof(a: (u64, u64), b: (u64, u64)) -> bool {{ a.0 < b.0 }}\n"
    );
    for len in [17usize, 40, 97] {
        let input = sort_input(len);
        let mut expected = input.clone();
        if clipper6 {
            clipper6_cxxsort::sort(&mut expected, |a, b| a.0 < b.0);
        } else {
            clipper64_cxxsort::sort(&mut expected, |a, b| a.0 < b.0);
        }
        writeln!(out, "test \"libc++ sort tie order length {len}\" {{").unwrap();
        writeln!(out, "    let v: Vec<(u64, u64)> = {input:?}").unwrap();
        writeln!(out, "    sort<(u64, u64)>(mut v, less_pair_clipper_proof)").unwrap();
        writeln!(out, "    let expected: Vec<(u64, u64)> = {expected:?}").unwrap();
        writeln!(out, "    assert v == expected").unwrap();
        writeln!(out, "}}").unwrap();
    }
    out
}

fn scan_triangle_tests() -> String {
    let cases: [(f32, f32, f32, f32, f32, f32, i32, i32); 7] = [
        (0.0, 0.0, 4.0, 0.0, 0.0, 4.0, -10, 10),
        (0.0, 4.0, 4.0, 0.0, 0.0, 0.0, -10, 10),
        (-2.5, -1.5, 3.5, 0.5, -0.5, 5.5, -8, 8),
        (10.25, -3.75, 14.5, 2.25, 7.5, 4.5, 8, 14),
        (0.0, 2.0, 5.0, 2.0, 9.0, 2.0, -4, 12),
        (1.0, 0.0, 1.0, 6.0, 1.0, 3.0, -2, 4),
        (-30.0, -20.0, 30.0, -10.0, 0.0, 30.0, -3, 5),
    ];
    let mut out = String::from("namespace ba_pz_iso_render\n");
    for (index, (xa, ya, xb, yb, xc, yc, min, max)) in cases.into_iter().enumerate() {
        let mut cells = Vec::new();
        scan_triangle(xa, ya, xb, yb, xc, yc, min, max, |x, y| cells.push((x, y)));
        writeln!(out, "test \"scan triangle case {index}\" {{").unwrap();
        writeln!(out, "    let cells: Vec<(i32, i32)> = []").unwrap();
        writeln!(
            out,
            "    scan_triangle({xa:?}f32, {ya:?}f32, {xb:?}f32, {yb:?}f32, {xc:?}f32, {yc:?}f32, {min}, {max}, {{ x, y => cells.push((x, y)) }})"
        )
        .unwrap();
        writeln!(out, "    let expected: Vec<(i32, i32)> = {cells:?}").unwrap();
        writeln!(out, "    assert cells == expected").unwrap();
        writeln!(out, "}}").unwrap();
    }
    out
}

fn clipper64_intersection_test() -> String {
    let subject = vec![
        Point64::new(0, 0),
        Point64::new(12, 0),
        Point64::new(12, 12),
        Point64::new(0, 12),
    ];
    let clip = vec![
        Point64::new(6, -3),
        Point64::new(15, 6),
        Point64::new(6, 15),
        Point64::new(-3, 6),
    ];
    let mut clipper = Clipper64::new();
    clipper.add_path(&subject, PathType::Subject, false);
    clipper.add_path(&clip, PathType::Clip, false);
    let (closed, open) = clipper
        .execute_paths(ClipType64::Intersection, FillRule::NonZero)
        .expect("Clipper64 intersection");
    assert!(open.is_empty());
    assert_eq!(closed.len(), 1);
    let expected: Vec<(i64, i64)> = closed[0].iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(expected.len(), 8);
    // execute_internal is still blocked. Drive the translated sweep steps
    // in the order used by Rust, then export the path through build_path64.
    let mut out = String::from("namespace ba_pz_clipper\n");
    out.push_str(CLIPPER64_HELPERS);
    out.push_str("test \"do_intersections feeds a complete intersecting sweep\" {\n");
    writeln!(out, "    let c = engine__Clipper64_new()").unwrap();
    for (name, points) in [("subj", subject), ("clip", clip)] {
        let values = points
            .iter()
            .map(|p| format!("Point64 {{ x: {}, y: {} }}", p.x, p.y))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "    let {name}: Vec<Point64> = [{values}]").unwrap();
    }
    writeln!(
        out,
        "    engine__Clipper64_add_path(mut c, subj, PathType.Subject, false)"
    )
    .unwrap();
    writeln!(
        out,
        "    engine__Clipper64_add_path(mut c, clip, PathType.Clip, false)"
    )
    .unwrap();
    writeln!(out, "    c.cliptype = ClipType.Intersection").unwrap();
    writeln!(out, "    c.fillrule = FillRule.NonZero").unwrap();
    writeln!(out, "    c.using_polytree = false").unwrap();
    writeln!(out, "    engine__Clipper64_reset(mut c)").unwrap();
    out.push_str(
        r#"    let first: Option<i64> = engine__Clipper64_pop_scanline(mut c)
    let y: i64 = match first { .Some(v) => v, .None => { assert false } }
    while c.succeeded {
        engine__Clipper64_insert_local_minima_into_ael(mut c, y)
        sweep_horz64clipper_proof(mut c)
        if c.horz_seg_list.len() != 0 {
            engine__Clipper64_convert_horz_segs_to_joins(mut c)
            c.horz_seg_list.clear()
        }
        c.bot_y = y
        let next: Option<i64> = engine__Clipper64_pop_scanline(mut c)
        if next == Option<i64>.None { break }
        y = match next { .Some(v) => v, .None => 0 }
        engine__Clipper64_do_intersections(mut c, y)
        engine__Clipper64_do_top_of_scanbeam(mut c, y)
        sweep_horz64clipper_proof(mut c)
    }
    assert c.succeeded
    assert c.horz_join_list.len() == 0
    assert c.intersect_nodes.len() == 0
    assert c.outrec_list.len() == 1
    let op: u64 = c.outrec_list[0].pts
    let path: Vec<Point64> = []
    assert engine__Clipper64_build_path64(c, op, false, false, mut path)
"#,
    );
    writeln!(out, "    let expected: Vec<(i64, i64)> = {expected:?}").unwrap();
    out.push_str(
        r#"    assert path.len() == expected.len()
    let i = 0u64
    for want in expected {
        assert path[i].x == want.0
        assert path[i].y == want.1
        i = i + 1
    }
}
"#,
    );
    out
}

const CLIPPER64_HELPERS: &str = r#"fn sweep_horz64clipper_proof(mut c: Clipper64) {
    while true {
        let next: Option<u64> = engine__Clipper64_pop_horz(mut c)
        match next { .Some(e) => engine__Clipper64_do_horizontal(mut c, e), .None => break }
    }
}
"#;

pub(super) fn generate(output: &std::path::Path) -> std::io::Result<()> {
    for (name, tests) in [
        (
            "clipper_sort_test.blood",
            sort_tests("ba_pz_clipper", false),
        ),
        (
            "clipper6_sort_test.blood",
            sort_tests("ba_pz_clipper6", true),
        ),
        ("scan_triangle_test.blood", scan_triangle_tests()),
        (
            "clipper_intersections_test.blood",
            clipper64_intersection_test(),
        ),
    ] {
        std::fs::write(output.join(name), tests)?;
    }
    Ok(())
}
