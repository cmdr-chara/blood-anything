//! Rust-backed workspace proofs for the clipper sweep internals and triangle scan.
//!
//! The public engines own the intersection state, so the generated Blood tests build
//! small sweep states explicitly and then invoke the translated private bodies directly.
//! Rust executes the corresponding public clipping operations below as an oracle for
//! the polygon fixtures; degenerate and open-path state transitions are checked field
//! by field in Blood.

#[path = "clipper64_cxxsort.rs"]
mod clipper64_cxxsort;
#[path = "clipper6_cxxsort.rs"]
mod clipper6_cxxsort;

use pz_clipper::{ClipType as ClipType64, Clipper64, FillRule, PathType, Point64};
use pz_clipper6::{
    ClipType as ClipType6, Clipper as Clipper6, IntPoint, PolyFillType, PolyTree, PolyType,
};
use pz_iso_render::weather_fx_mask::scan_triangle;
use std::fmt::Write;

fn pair_list(values: &[(u64, u64)]) -> String {
    values
        .iter()
        .map(|(key, payload)| format!("({key}, {payload})"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn int_pair_list(values: &[(i64, i64)]) -> String {
    values
        .iter()
        .map(|(x, y)| format!("({x}, {y})"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn cell_list(values: &[(i32, i32)]) -> String {
    values
        .iter()
        .map(|(x, y)| format!("({x}, {y})"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn sort_input(len: usize) -> Vec<(u64, u64)> {
    (0..len as u64)
        .map(|i| ((i * 37 + 11) % 9, i))
        .collect()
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
        writeln!(out, "    let v: Vec<(u64, u64)> = [{}]", pair_list(&input)).unwrap();
        writeln!(out, "    sort<(u64, u64)>(mut v, less_pair_clipper_proof)").unwrap();
        writeln!(out, "    let expected: Vec<(u64, u64)> = [{}]", pair_list(&expected)).unwrap();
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
        writeln!(out, "    let expected: Vec<(i32, i32)> = [{}]", cell_list(&cells)).unwrap();
        writeln!(out, "    assert cells == expected").unwrap();
        writeln!(out, "}}").unwrap();
    }
    out
}

fn clipper64_fixture() -> (Vec<(i64, i64)>, Vec<(i64, i64)>) {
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
    let output: Vec<(i64, i64)> = closed[0].iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(output.len(), 8);
    (subject.iter().map(|p| (p.x, p.y)).collect(), output)
}

fn validate_clipper6_oracles() {
    let subject = vec![
        IntPoint::new(0, 0),
        IntPoint::new(12, 0),
        IntPoint::new(12, 12),
        IntPoint::new(0, 12),
    ];
    let clip = vec![
        IntPoint::new(6, -3),
        IntPoint::new(15, 6),
        IntPoint::new(6, 15),
        IntPoint::new(-3, 6),
    ];
    let mut clipper = Clipper6::new(0);
    assert_eq!(
        clipper.add_path(&subject, PolyType::Subject, true).unwrap(),
        true
    );
    assert_eq!(clipper.add_path(&clip, PolyType::Clip, true).unwrap(), true);
    let mut solution = Default::default();
    assert_eq!(
        clipper
            .execute(
                ClipType6::Intersection,
                &mut solution,
                PolyFillType::NonZero,
                PolyFillType::NonZero,
            )
            .unwrap(),
        true
    );
    assert_eq!(solution.len(), 1);
    assert_eq!(solution[0].len(), 8);

    let first = vec![IntPoint::new(0, 0), IntPoint::new(10, 10)];
    let second = vec![IntPoint::new(10, 0), IntPoint::new(0, 10)];
    let mut open = Clipper6::new(0);
    assert_eq!(open.add_path(&first, PolyType::Subject, false).unwrap(), true);
    assert_eq!(open.add_path(&second, PolyType::Subject, false).unwrap(), true);
    let mut tree = Default::default();
    assert!(open.execute_tree(
        ClipType6::Union,
        &mut tree,
        PolyFillType::NonZero,
        PolyFillType::NonZero,
    ));
    let contours: Vec<Vec<(i64, i64)>> = tree
        .childs(PolyTree::ROOT)
        .iter()
        .map(|&id| tree.contour(id).iter().map(|p| (p.x, p.y)).collect())
        .collect();
    assert_eq!(
        contours,
        vec![vec![(0, 0), (10, 10)], vec![(10, 0), (0, 10)]]
    );
}

fn point64_vec(points: &[(i64, i64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("Point64 {{ x: {x}, y: {y} }}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn clipper64_prepare(subject: &[(i64, i64)]) -> String {
    let mut out = String::new();
    writeln!(out, "    let c = engine__Clipper64_new()").unwrap();
    writeln!(out, "    let subj: Vec<Point64> = [{}]", point64_vec(subject)).unwrap();
    writeln!(out, "    let clip: Vec<Point64> = [Point64 {{ x: 6, y: -3 }}, Point64 {{ x: 15, y: 6 }}, Point64 {{ x: 6, y: 15 }}, Point64 {{ x: -3, y: 6 }}]").unwrap();
    writeln!(out, "    engine__Clipper64_add_path(mut c, subj, PathType.Subject, false)").unwrap();
    writeln!(out, "    engine__Clipper64_add_path(mut c, clip, PathType.Clip, false)").unwrap();
    writeln!(out, "    c.cliptype = ClipType.Intersection").unwrap();
    writeln!(out, "    c.fillrule = FillRule.NonZero").unwrap();
    writeln!(out, "    c.using_polytree = false").unwrap();
    writeln!(out, "    engine__Clipper64_reset(mut c)").unwrap();
    out
}

const CLIPPER64_HELPERS: &str = r#"fn sweep_horz64clipper_proof(mut c: Clipper64) {
    while true {
        let next: Option<u64> = engine__Clipper64_pop_horz(mut c)
        match next { .Some(e) => engine__Clipper64_do_horizontal(mut c, e), .None => break }
    }
}
"#;

fn clipper64_intersection_tests() -> String {
    let (subject, output) = clipper64_fixture();
    let mut ring = output.clone();
    let last = ring.pop().expect("ring");
    ring.insert(0, last);
    let mut out = String::from("namespace ba_pz_clipper\n");
    out.push_str(CLIPPER64_HELPERS);

    out.push_str(r#"
test "process_intersect_list mutates crossing actives" {
"#);
    out.push_str(&clipper64_prepare(&subject));
    out.push_str(r#"    let first: Option<i64> = engine__Clipper64_pop_scanline(mut c)
    let y: i64 = match first { .Some(v) => v, .None => { assert false } }
    let found = false
    while c.succeeded && !found {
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
        if engine__Clipper64_build_intersect_list(mut c, y) { found = true } else {
            engine__Clipper64_do_top_of_scanbeam(mut c, y)
            sweep_horz64clipper_proof(mut c)
        }
    }
    assert found
    assert y == 6
    assert c.intersect_nodes.len() == 2
    assert c.outpts.len() == 2
    assert c.outrec_list.len() == 1
    assert c.actives == 3
    assert c.actives_arena[3].next_in_ael == 1
    assert c.actives_arena[1].next_in_ael == 0
    assert c.actives_arena[0].next_in_ael == 2
    assert c.actives_arena[2].next_in_ael == 18446744073709551615u64
    assert c.intersect_nodes[0].edge1 == 3
    assert c.intersect_nodes[0].edge2 == 1
    assert c.intersect_nodes[0].pt.x == 0
    assert c.intersect_nodes[0].pt.y == 9
    assert c.intersect_nodes[1].edge1 == 0
    assert c.intersect_nodes[1].edge2 == 2
    assert c.intersect_nodes[1].pt.x == 12
    assert c.intersect_nodes[1].pt.y == 9
    engine__Clipper64_process_intersect_list(mut c)
    assert c.outpts.len() == 4
    assert c.outrec_list.len() == 1
    assert c.actives == 1
    assert c.actives_arena[1].next_in_ael == 3
    assert c.actives_arena[3].next_in_ael == 2
    assert c.actives_arena[2].next_in_ael == 0
    assert c.actives_arena[0].next_in_ael == 18446744073709551615u64
    assert c.actives_arena[1].curr_x == 0
    assert c.actives_arena[3].curr_x == 0
    assert c.actives_arena[2].curr_x == 12
    assert c.actives_arena[0].curr_x == 12
    assert c.outpts[2].pt.x == 0
    assert c.outpts[2].pt.y == 9
    assert c.outpts[3].pt.x == 12
    assert c.outpts[3].pt.y == 9
}
"#);

    out.push_str(r#"
test "do_intersections feeds a complete intersecting sweep" {
"#);
    out.push_str(&clipper64_prepare(&subject));
    out.push_str(r#"    let first: Option<i64> = engine__Clipper64_pop_scanline(mut c)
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
    assert c.actives == 18446744073709551615u64
    assert c.outrec_list.len() == 1
    assert c.outpts.len() == 8
    let op: u64 = c.outrec_list[0].pts
    let expected: Vec<(i64, i64)> = ["#);
    out.push_str(&int_pair_list(&ring));
    out.push_str(r#"]
    for want in expected {
        assert c.outpts[op].pt.x == want.0
        assert c.outpts[op].pt.y == want.1
        op = c.outpts[op].next
    }
    assert op == c.outrec_list[0].pts
}
"#);
    out
}

const CLIPPER6_HELPERS: &str = r#"fn open_edge_clipper_proof(x0: i64, y0: i64, x1: i64, y1: i64, dx: f64) -> TEdge {
    TEdge { bot: IntPoint { x: x0, y: y0 }, curr: IntPoint { x: x0, y: y0 }, top: IntPoint { x: x1, y: y1 }, dx: dx, poly_typ: PolyType.Subject, side: 0, wind_delta: 0, wind_cnt: 0, wind_cnt2: 0, out_idx: -1, next: 18446744073709551615u64, prev: 18446744073709551615u64, next_in_lml: 18446744073709551615u64, next_in_ael: 18446744073709551615u64, prev_in_ael: 18446744073709551615u64, next_in_sel: 18446744073709551615u64, prev_in_sel: 18446744073709551615u64 }
}
fn reset_edge_clipper_proof(botx: i64, boty: i64, curx: i64, cury: i64) -> TEdge {
    TEdge { bot: IntPoint { x: botx, y: boty }, curr: IntPoint { x: curx, y: cury }, top: IntPoint { x: botx, y: boty + 10 }, dx: 0.0, poly_typ: PolyType.Subject, side: 0, wind_delta: 1, wind_cnt: 3, wind_cnt2: 4, out_idx: 7, next: 18446744073709551615u64, prev: 18446744073709551615u64, next_in_lml: 18446744073709551615u64, next_in_ael: 18446744073709551615u64, prev_in_ael: 18446744073709551615u64, next_in_sel: 18446744073709551615u64, prev_in_sel: 18446744073709551615u64 }
}
fn crossing_open_clipper_proof() -> Clipper {
    let c = clipper__engine__Clipper_new(0)
    c.edges = [open_edge_clipper_proof(0, 0, 10, 10, 1.0), open_edge_clipper_proof(10, 0, 0, 10, -1.0)]
    c.edges[0].next_in_ael = 1
    c.edges[1].prev_in_ael = 0
    c.active_edges = 0
    c
}
"#;

fn clipper6_intersection_tests() -> String {
    validate_clipper6_oracles();
    let mut out = String::from("namespace ba_pz_clipper6\n");
    out.push_str(CLIPPER6_HELPERS);
    out.push_str(r#"
test "process_intersections swaps crossing open edges" {
    let c = crossing_open_clipper_proof()
    let ok: bool = clipper__engine__Clipper_process_intersections(mut c, 6) catch { _ => false }
    assert ok
    assert c.intersect_list.len() == 0
    assert c.out_pts.len() == 0
    assert c.sorted_edges == 18446744073709551615u64
    assert c.active_edges == 1
    assert c.edges[1].next_in_ael == 0
    assert c.edges[0].next_in_ael == 18446744073709551615u64
    assert c.edges[0].curr.x == 6
    assert c.edges[0].curr.y == 0
    assert c.edges[1].curr.x == 4
    assert c.edges[1].curr.y == 0
}

test "process_intersect_list directly swaps an open-edge node" {
    let c = crossing_open_clipper_proof()
    c.intersect_list = [IntersectNode { edge1: 0, edge2: 1, pt: IntPoint { x: 5, y: 5 } }]
    clipper__engine__Clipper_process_intersect_list(mut c)
    assert c.intersect_list.len() == 0
    assert c.out_pts.len() == 0
    assert c.active_edges == 1
    assert c.edges[1].next_in_ael == 0
    assert c.edges[0].next_in_ael == 18446744073709551615u64
    assert c.edges[0].curr == IntPoint { x: 0, y: 0 }
    assert c.edges[1].curr == IntPoint { x: 10, y: 0 }
}

test "fixup_intersection_order sorts and rewires sel" {
    let c = clipper__engine__Clipper_new(0)
    c.edges = [open_edge_clipper_proof(0, 0, 0, 10, 0.0), open_edge_clipper_proof(2, 0, 2, 10, 0.0), open_edge_clipper_proof(4, 0, 4, 10, 0.0), open_edge_clipper_proof(6, 0, 6, 10, 0.0)]
    c.edges[0].next_in_ael = 1
    c.edges[1].prev_in_ael = 0
    c.edges[1].next_in_ael = 2
    c.edges[2].prev_in_ael = 1
    c.edges[2].next_in_ael = 3
    c.edges[3].prev_in_ael = 2
    c.active_edges = 0
    c.intersect_list = [
        IntersectNode { edge1: 0, edge2: 1, pt: IntPoint { x: 1, y: 5 } },
        IntersectNode { edge1: 2, edge2: 3, pt: IntPoint { x: 5, y: 9 } },
    ]
    assert clipper__engine__Clipper_fixup_intersection_order(mut c)
    assert c.intersect_list.len() == 2
    assert c.intersect_list[0].pt.y == 9
    assert c.intersect_list[1].pt.y == 5
    assert c.edges[1].next_in_sel == 0
    assert c.edges[0].next_in_sel == 3
    assert c.edges[3].next_in_sel == 2
    assert c.edges[2].next_in_sel == 18446744073709551615u64
    assert c.edges[1].prev_in_sel == 18446744073709551615u64
    assert c.edges[0].prev_in_sel == 1
    assert c.edges[3].prev_in_sel == 0
    assert c.edges[2].prev_in_sel == 3
}

test "fixup_intersection_order rejects a permanently nonadjacent node" {
    let c = clipper__engine__Clipper_new(0)
    c.edges = [open_edge_clipper_proof(0, 0, 0, 10, 0.0), open_edge_clipper_proof(2, 0, 2, 10, 0.0), open_edge_clipper_proof(4, 0, 4, 10, 0.0)]
    c.edges[0].next_in_ael = 1
    c.edges[1].prev_in_ael = 0
    c.edges[1].next_in_ael = 2
    c.edges[2].prev_in_ael = 1
    c.active_edges = 0
    c.intersect_list = [IntersectNode { edge1: 0, edge2: 2, pt: IntPoint { x: 2, y: 7 } }]
    assert !clipper__engine__Clipper_fixup_intersection_order(mut c)
    assert c.edges[0].next_in_sel == 1
    assert c.edges[1].next_in_sel == 2
    assert c.edges[2].next_in_sel == 18446744073709551615u64
}

test "reset sorts minima and is idempotent" {
    let c = clipper__engine__Clipper_new(0)
    c.edges = [reset_edge_clipper_proof(1, 3, 99, 99), reset_edge_clipper_proof(5, 8, -7, -7)]
    c.minima_list = [
        LocalMinimum { y: 3, left_bound: 0, right_bound: 18446744073709551615u64 },
        LocalMinimum { y: 8, left_bound: 18446744073709551615u64, right_bound: 1 },
    ]
    c.active_edges = 0
    c.current_lm = 9
    clipper__engine__Clipper_reset(mut c)
    clipper__engine__Clipper_reset(mut c)
    assert c.current_lm == 0
    assert c.active_edges == 18446744073709551615u64
    assert c.minima_list[0].y == 8
    assert c.minima_list[1].y == 3
    assert c.scanbeam.data.len() == 2
    assert clipper__engine__Clipper_pop_scanbeam(mut c) == Option<i64>.Some(8)
    assert clipper__engine__Clipper_pop_scanbeam(mut c) == Option<i64>.Some(3)
    assert clipper__engine__Clipper_pop_scanbeam(mut c) == Option<i64>.None
    assert c.edges[0].curr == IntPoint { x: 1, y: 3 }
    assert c.edges[0].side == 1
    assert c.edges[0].out_idx == -1
    assert c.edges[1].curr == IntPoint { x: 5, y: 8 }
    assert c.edges[1].side == 2
    assert c.edges[1].out_idx == -1
}
"#);
    out
}

pub fn tests() -> Vec<(&'static str, String)> {
    vec![
        ("clipper_sort_test.blood", sort_tests("ba_pz_clipper", false)),
        ("clipper6_sort_test.blood", sort_tests("ba_pz_clipper6", true)),
        ("scan_triangle_test.blood", scan_triangle_tests()),
        ("clipper_intersections_test.blood", clipper64_intersection_tests()),
        ("clipper6_intersections_test.blood", clipper6_intersection_tests()),
    ]
}
