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
        println!("    assert {name}_is_zero({x}) == {}", x.is_zero());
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

fn halves<H: libm::support::HInt>(small: &str, large: &str, inputs: [H; 4], wide: [H::D; 4])
where
    H::D: std::fmt::Display,
{
    use libm::support::DInt;
    println!("test \"{small} and {large} conversions\" {{");
    for (i, (x, full)) in inputs.into_iter().zip(wide).enumerate() {
        let y = inputs[3 - i];
        println!("    assert {large}_lo({full}) == {}", full.lo());
        println!("    assert {large}_hi({full}) == {}", full.hi());
        println!("    assert {small}_widen({x}) == {}", x.widen());
        println!("    assert {small}_widen_hi({x}) == {}", x.widen_hi());
        println!("    assert {small}_zero_widen({x}) == {}", x.zero_widen());
        println!(
            "    assert {small}_widen_mul({x}, {y}) == {}",
            x.widen_mul(y)
        );
        println!(
            "    assert {small}_zero_widen_mul({x}, {y}) == {}",
            x.zero_widen_mul(y)
        );
    }
    println!("}}");
}

fn floats() {
    use libm::support::{DFloat, Float, HFloat};
    println!("test \"float bit conversions\" {{");
    for x in [-0.0f32, f32::from_bits(1), f32::MAX, f32::INFINITY] {
        let bits = Float::to_bits(x);
        let roundtrip = <f32 as Float>::from_bits(bits).to_bits();
        let wide = HFloat::widen(x).to_bits();
        println!("    assert f32_to_bits(f32.from_bits({bits})) == {bits}");
        println!("    assert f32_from_bits({bits}).to_bits() == {roundtrip}");
        println!("    assert f32_widen(f32.from_bits({bits})).to_bits() == {wide}");
    }
    for x in [-0.0f64, f64::from_bits(1), f64::MAX, f64::INFINITY] {
        let bits = Float::to_bits(x);
        let roundtrip = <f64 as Float>::from_bits(bits).to_bits();
        let narrow = DFloat::narrow(x).to_bits();
        println!("    assert f64_to_bits(f64.from_bits({bits})) == {bits}");
        println!("    assert f64_from_bits({bits}).to_bits() == {roundtrip}");
        println!("    assert f64_narrow(f64.from_bits({bits})).to_bits() == {narrow}");
    }
    println!("}}");
}

fn checked_casts() {
    use libm::support::CastInto;
    // The suffixes follow CastInto's destination order in the pinned crate.
    macro_rules! cases {
        ($src:ty, $($dest:ty => $suffix:literal),*) => {
            println!("test \"{} checked casts\" {{", stringify!($src));
            $(
                let lo = (<$src>::MIN as i128).max(<$dest>::MIN as i128);
                let hi = (<$src>::MAX as i128).min(<$dest>::MAX as i128);
                for input in [lo, lo + 1, hi - 1, hi] {
                    let expected: $dest = (input as $src).cast();
                    println!("    assert {}_cast{}({input}) == {expected}", stringify!($src), $suffix);
                }
            )*
            println!("}}");
        };
    }
    macro_rules! sources {
        ($($src:ty),*) => {
            $(cases!($src, usize => "", isize => "_2", u8 => "_3", i8 => "_4",
                u16 => "_5", i16 => "_6", u32 => "_7", i32 => "_8", u64 => "_9", i64 => "_10");)*
        };
    }
    sources!(usize, isize, u8, i8, u16, i16, u32, i32, u64, i64);
}

fn integers() {
    checked_casts();
    macro_rules! check {
        ($($ty:ty),*) => {
            $(integer_cases(stringify!($ty), <$ty>::MAX, <$ty>::MIN, <$ty>::BITS);)*
        };
    }
    check!(i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);
    macro_rules! pair {
        ($small:ty, $large:ty) => {
            halves::<$small>(
                stringify!($small),
                stringify!($large),
                [<$small>::MIN, 1, 7, <$small>::MAX],
                [<$large>::MIN, 1, 1234, <$large>::MAX],
            );
        };
    }
    pair!(i8, i16);
    pair!(u8, u16);
    pair!(i16, i32);
    pair!(u16, u32);
    pair!(i32, i64);
    pair!(u32, u64);
    floats();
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
