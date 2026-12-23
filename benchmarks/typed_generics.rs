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

fn algorithms() {
    use the_algorithms_rust::dynamic_programming::{
        catalan_numbers, last_digit_of_the_sum_of_nth_fibonacci_number as fibonacci_digit,
    };
    for n in [0, 1, 2, 5, 12, 20] {
        let expected = catalan_numbers(n);
        println!("test \"Sequences {n}\" {{");
        println!("    let values = catalan_numbers({n})");
        println!("    assert values.len() == {}", expected.len());
        for (i, value) in expected.iter().enumerate() {
            println!("    assert values[{i}] == {value}");
        }
        let digit = fibonacci_digit(n as i64);
        println!("    assert last_digit_of_the_sum_of_nth_fibonacci_number({n}) == {digit}");
        println!("}}");
    }
}

fn integer_cases<T: libm::support::Int>(name: &str, max: T, min: T, width: u32)
where
    T::Unsigned: std::fmt::Display,
{
    let zero = T::from_bool(false);
    let one = T::from_bool(true);
    let two = one.wrapping_add(one);
    let cases = [
        (max, one, width, max),
        (min, one, width + 1, one),
        (zero, max, u32::MAX, two),
        (max, min, width - 1, max.wrapping_sub(one)),
    ];
    for (i, (x, y, shift, positive)) in cases.into_iter().enumerate() {
        println!("test \"{name} case {i}\" {{");
        let flag = i % 2 == 0;
        println!(
            "    assert {name}_from_bool({flag}) == {}",
            T::from_bool(flag)
        );
        println!("    assert {name}_abs_diff({x}, {y}) == {}", x.abs_diff(y));
        println!(
            "    assert {name}_wrapping_neg({x}) == {}",
            x.wrapping_neg()
        );
        println!(
            "    assert {name}_leading_zeros({x}) == {}",
            x.leading_zeros()
        );
        println!(
            "    assert {name}_ilog2({positive}) == {}",
            positive.ilog2()
        );
        for (op, result) in [
            ("logical_shr", x.logical_shr(shift)),
            ("wrapping_shr", x.wrapping_shr(shift)),
            ("wrapping_shl", x.wrapping_shl(shift)),
            ("rotate_left", x.rotate_left(shift)),
        ] {
            println!("    assert {name}_{op}({x}, {shift}) == {result}");
        }
        for (op, result) in [
            ("wrapping_add", x.wrapping_add(y)),
            ("wrapping_sub", x.wrapping_sub(y)),
            ("wrapping_mul", x.wrapping_mul(y)),
        ] {
            println!("    assert {name}_{op}({x}, {y}) == {result}");
        }
        for (op, result) in [
            ("checked_add", x.checked_add(y)),
            ("checked_sub", x.checked_sub(y)),
        ] {
            println!("    let {op} = {name}_{op}({x}, {y})");
            match result {
                Some(v) => println!("    assert {op}.is_some() && {op}.unwrap_or(0) == {v}"),
                None => println!("    assert {op}.is_none()"),
            }
        }
        for (op, (value, overflow)) in [
            ("overflowing_add", x.overflowing_add(y)),
            ("overflowing_sub", x.overflowing_sub(y)),
        ] {
            println!("    let {op} = {name}_{op}({x}, {y})");
            println!("    assert {op}.0 == {value} && {op}.1 == {overflow}");
        }
        println!("}}");
    }
}

fn integers() {
    macro_rules! check {
        ($($ty:ty),*) => {
            $(integer_cases(stringify!($ty), <$ty>::MAX, <$ty>::MIN, <$ty>::BITS);)*
        };
    }
    check!(i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);
}

fn main() {
    println!("namespace baport\n");
    match std::env::args().nth(1).as_deref() {
        Some("itertools") => either_or_both(),
        Some("imageproc") => points(),
        Some("Rust") => algorithms(),
        Some("libm") => integers(),
        _ => panic!("expected itertools, imageproc, Rust or libm"),
    }
}
