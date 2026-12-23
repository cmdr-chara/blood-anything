//! Generate Blood tests from the pinned Rust crates' return values.
use imageproc::{corners::Corner, point::Point};
use itertools::EitherOrBoth::{self, Both, Left, Right};

fn either_or_both() {
    let cases: [EitherOrBoth<i32, u32>; 3] = [Left(-7), Right(42), Both(1, 2)];
    let prefix = "either_or_both__EitherOrBoth_A__B__";
    for (i, item) in cases.into_iter().enumerate() {
        let variant = match item {
            Left(x) => format!("Left {{ field0: {x} }}"),
            Right(y) => format!("Right {{ field0: {y} }}"),
            Both(x, y) => format!("Both {{ field0: {x}, field1: {y} }}"),
        };
        println!("test \"EitherOrBoth {i}\" {{");
        println!("    let v: EitherOrBoth<i32, u32> = EitherOrBoth<i32, u32>.{variant}");
        println!("    assert {prefix}is_left(v) == {}", item.is_left());
        println!("    assert {prefix}is_right(v) == {}", item.is_right());
        for (method, result) in [
            ("just_left", item.just_left().map(i64::from)),
            ("just_right", item.just_right().map(i64::from)),
        ] {
            match result {
                Some(expected) => {
                    println!("    assert {prefix}{method}(v).unwrap_or(0) == {expected}")
                }
                None => println!("    assert {prefix}{method}(v).is_none()"),
            }
        }
        println!("}}");
    }
}

fn points() {
    for (x, y) in [(0, 1), (123, 456), (u32::MAX, 0)] {
        let p = Point::new(x, y);
        let q = Point::from(Corner::new(y, x, 0.5));
        println!("test \"Point {x}\" {{");
        println!("    let p: Point<u32> = point__Point_T__new({x}u32, {y}u32)");
        println!("    let q = point__Point_u32__from(corners__Corner_new({y}, {x}, 0.5f32))");
        println!("    assert p.x == {} && p.y == {}", p.x, p.y);
        println!("    assert q.x == {} && q.y == {}", q.x, q.y);
        println!("}}");
    }
}

fn main() {
    println!("namespace baport\n");
    match std::env::args().nth(1).as_deref() {
        Some("itertools") => either_or_both(),
        Some("imageproc") => points(),
        _ => panic!("expected itertools or imageproc"),
    }
}
