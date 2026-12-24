// Compare libm kernels, enum pairs and matrix products through the original code.
use crate::typed_floats::original::{
    center_data, checked_binomial, dp_fits_u64, extract_remaining_primes, find_full_matches, floor,
    index, start_positions, HogOptions, HogSpec, Projection as Matrix, TransformationClass, N,
};
use image::flat::NormalForm;
use libm::support::{HInt, Int};
use the_algorithms_rust::dynamic_programming::{coin_change, egg_drop, matrix_chain_multiply};
use the_algorithms_rust::hashing::fletcher;
use the_algorithms_rust::math::{
    chinese_remainder_theorem, get_nth_frizzy, greatest_common_divisor_stein, is_armstrong_number,
};

#[allow(dead_code, clippy::all)]
mod j0 {
    include!("libm_j0.rs");
}
#[allow(dead_code, clippy::all)]
mod j0f {
    include!("libm_j0f.rs");
}

macro_rules! i {
    ($array:expr, $index:expr) => {
        *$array.get($index).unwrap()
    };
    ($array:expr, $index:expr, = , $rhs:expr) => {
        *$array.get_mut($index).unwrap() = $rhs;
    };
    ($array:expr, $index:expr, -= , $rhs:expr) => {
        *$array.get_mut($index).unwrap() -= $rhs;
    };
    ($array:expr, $index:expr, += , $rhs:expr) => {
        *$array.get_mut($index).unwrap() += $rhs;
    };
    ($array:expr, $index:expr, &= , $rhs:expr) => {
        *$array.get_mut($index).unwrap() &= $rhs;
    };
    ($array:expr, $index:expr, == , $rhs:expr) => {
        *$array.get_mut($index).unwrap() == $rhs
    };
}

macro_rules! div {
    ($a:expr, $b:expr) => {
        $a / $b
    };
}

#[allow(dead_code, clippy::all)]
mod oracle_trig {
    pub use libm::{floor, scalbn};
    pub mod rem_pio2_large {
        include!("rem_pio2_large.rs");
    }
    pub use self::rem_pio2_large::rem_pio2_large;
    pub mod rem_pio2 {
        include!("rem_pio2.rs");
    }
    pub use self::rem_pio2::rem_pio2;
    pub mod rem_pio2f {
        include!("rem_pio2f.rs");
    }
    pub use self::rem_pio2f::rem_pio2f;
}

fn bits64(x: f64) -> String {
    format!("f64.from_bits({})", x.to_bits())
}

fn bits32(x: f32) -> String {
    format!("f32.from_bits({})", x.to_bits())
}

macro_rules! same {
    ($call:expr, $value:expr) => {{
        let (call, value) = ($call, $value);
        if value.is_nan() {
            format!("({call}).is_nan()")
        } else {
            format!("({call}).to_bits() == {}", value.to_bits())
        }
    }};
}

pub fn libm() {
    println!("test \"libm gamma logarithms\" {{");
    let mut inputs = vec![
        0.0,
        -0.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MIN_POSITIVE,
        5e-324,
        1e-30,
        1.0,
        2.0,
        -1.0,
        -2.5,
        -0.3,
        -1e18,
        0.2,
        0.5,
        0.8,
        0.95,
        1.2,
        1.4616,
        1.6,
        1.9,
        2.5,
        3.5,
        4.5,
        5.5,
        6.5,
        7.5,
        8.0,
        100.25,
        1e17,
        1e18,
        1e300,
        f64::MAX,
    ];
    inputs.extend((0..40).map(|i| -9.75 + 0.61 * i as f64));
    for x in inputs {
        let (input, narrow) = (bits64(x), x as f32);
        let (y, sign) = libm::lgamma_r(x);
        for prefix in ["", "libm_helper__Libm_f64__"] {
            println!(
                "    assert match {prefix}lgamma_r({input}) {{ (y, sign) => {} && sign == {sign} }}",
                same!("y", y)
            );
            println!(
                "    assert {}",
                same!(format!("{prefix}lgamma({input})"), libm::lgamma(x))
            );
        }
        let input = bits32(narrow);
        let (y, sign) = libm::lgammaf_r(narrow);
        for call in ["lgammaf_r", "libm_helper__Libm_f32__lgamma_r"] {
            println!(
                "    assert match {call}({input}) {{ (y, sign) => {} && sign == {sign} }}",
                same!("y", y)
            );
        }
        for call in ["lgammaf", "libm_helper__Libm_f32__lgamma"] {
            println!(
                "    assert {}",
                same!(format!("{call}({input})"), libm::lgammaf(narrow))
            );
        }
    }
    println!("}}\ntest \"libm pi reduction internals\" {{");
    for x in [
        0.5f64, -0.5, 1.0, -1.0, 2.0, -2.0, 10.0, -10.0, 100.0, 1e6, -1e6, 1e20, -1e20, 1e300,
        -1e300,
    ] {
        let input = bits64(x);
        let (n, y0, y1) = oracle_trig::rem_pio2(x);
        println!(
            "    assert match rem_pio2({input}) {{ (n, y0, y1) => n == {n} && {} && {} }}",
            same!("y0", y0),
            same!("y1", y1)
        );
        let narrow = x as f32;
        let input = bits32(narrow);
        let (n, y) = oracle_trig::rem_pio2f(narrow);
        println!(
            "    assert match rem_pio2f({input}) {{ (n, y) => n == {n} && {} }}",
            same!("y", y)
        );
    }
    for (x, e0, prec) in [
        ([1.0f64, 2.0, 3.0], 5, 0usize),
        ([4.0f64, -2.0, 0.5], 11, 1),
        ([0.25f64, 8.0, -1.5], -3, 3),
    ] {
        let mut y = [0.0f64; 3];
        let n = oracle_trig::rem_pio2_large(&x, &mut y, e0, prec);
        let input = x
            .iter()
            .map(|value| bits64(*value))
            .collect::<Vec<_>>()
            .join(", ");
        println!("    let x = [{input}]");
        println!("    let y: [f64; 3] = [0.0f64, 0.0f64, 0.0f64]");
        println!(
            "    assert rem_pio2_large(x, mut y, {e0}, {prec}u64) == {n} && {}",
            [
                same!("y[0]", y[0]),
                same!("y[1]", y[1]),
                same!("y[2]", y[2]),
            ]
            .join(" && ")
        );
    }
    println!("}}\ntest \"libm cosine argument reduction\" {{");
    for x in [
        0.0f64,
        -0.0,
        0.5,
        -0.5,
        1.0,
        -1.0,
        2.0,
        -2.0,
        10.0,
        -10.0,
        100.0,
        1e6,
        -1e6,
        1e20,
        -1e20,
        1e300,
        -1e300,
        f64::MIN_POSITIVE,
        f64::MAX,
        f64::from_bits(1),
    ] {
        let input = bits64(x);
        for call in ["cos", "libm_helper__Libm_f64__cos"] {
            println!(
                "    assert {}",
                same!(format!("{call}({input})"), libm::cos(x))
            );
        }
    }
    println!("}}\ntest \"libm Bessel asymptotics\" {{");
    for x in [
        2.0f64,
        2.2,
        2.857,
        2.86,
        3.7,
        4.5454,
        4.55,
        6.0,
        7.999,
        8.0,
        50.0,
        1e10,
        -9.0,
        f64::INFINITY,
    ] {
        let (input, narrow) = (bits64(x), x as f32);
        for (name, value) in [
            ("pzero", j0::order0::pzero(x)),
            ("qzero", j0::order0::qzero(x)),
            ("pone", j0::order1::pone(x)),
            ("qone", j0::order1::qone(x)),
        ] {
            println!("    assert {}", same!(format!("{name}({input})"), value));
        }
        let input = bits32(narrow);
        for (name, value) in [
            ("pzerof", j0f::order0::pzerof(narrow)),
            ("qzerof", j0f::order0::qzerof(narrow)),
            ("ponef", j0f::order1::ponef(narrow)),
            ("qonef", j0f::order1::qonef(narrow)),
        ] {
            println!("    assert {}", same!(format!("{name}({input})"), value));
        }
    }
    println!("}}");
}

fn pair(value: u128) -> String {
    format!("({}, {})", value as u64, (value >> 64) as u64)
}

pub fn wide() {
    println!("test \"libm widening products\" {{");
    let values = [
        0,
        1,
        2,
        0xffff_ffff,
        1 << 32,
        1 << 63,
        (1 << 63) - 1,
        u64::MAX,
        0x0123_4567_89ab_cdef,
    ];
    for a in values {
        for b in values {
            println!(
                "    assert u64_widen_mul({a}, {b}) == {}",
                pair(a.widen_mul(b))
            );
            println!(
                "    assert u64_zero_widen_mul({a}, {b}) == {}",
                pair(a.zero_widen_mul(b))
            );
            let (x, y) = (a as i64, b as i64);
            println!(
                "    assert i64_widen_mul({x}, {y}) == {}",
                pair(x.widen_mul(y) as u128)
            );
            println!(
                "    assert i64_zero_widen_mul({x}, {y}) == {}",
                pair(x.zero_widen_mul(y) as u128)
            );
            let value = u128::from(a) << 64 | u128::from(b);
            for shift in [0, 1, 63, 64, 65, 127] {
                println!(
                    "    assert u128_logical_shr({}, {shift}) == {}",
                    pair(value),
                    pair(value.logical_shr(shift))
                );
                println!(
                    "    assert i128_logical_shr({}, {shift}) == {}",
                    pair(value),
                    pair((value as i128).logical_shr(shift) as u128)
                );
            }
        }
    }
    println!("}}\ntest \"libm generic square roots\" {{");
    let mut bits: Vec<u64> = vec![
        0,
        1,
        2,
        3,
        1 << 63,
        (1 << 52) - 1,
        1 << 52,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0x7ff8_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..200 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        bits.push(seed >> 1);
    }
    for x in bits {
        let wide = f64::from_bits(x);
        println!(
            "    assert {}",
            same!(format!("sqrt__f64({})", bits64(wide)), wide.sqrt())
        );
        let narrow = f32::from_bits((x >> 32) as u32);
        println!(
            "    assert {}",
            same!(format!("sqrt__f32({})", bits32(narrow)), narrow.sqrt())
        );
    }
    println!("}}");
}

fn option<T: std::fmt::Display>(call: String, value: Option<T>) {
    match value {
        Some(value) => println!("    assert {call} == .Some({value})"),
        None => println!("    assert {call}.is_none()"),
    }
}

pub fn itertools() {
    println!("test \"checked binomial coefficients\" {{");
    for n in [0, 1, 2, 5, 30, 61, 62, 63, 64, 67, 68, 100, 1 << 40] {
        for k in [0, 1, 2, 3, 15, 30, 31, 33, 34, 50, 100] {
            option(
                format!("checked_binomial({n}, {k})"),
                checked_binomial(n, k),
            );
        }
    }
    println!("}}");
}

pub fn json() {
    println!("test \"JSON number equality\" {{");
    let values = [
        (N::PosInt(0), "PosInt { field0: 0 }"),
        (
            N::PosInt(u64::MAX),
            "PosInt { field0: 18446744073709551615 }",
        ),
        (N::NegInt(-1), "NegInt { field0: -1 }"),
        (N::NegInt(-2), "NegInt { field0: -2 }"),
        (N::Float(0.0), "Float { field0: 0.0f64 }"),
        (N::Float(-0.0), "Float { field0: -0.0f64 }"),
        (
            N::Float(f64::NAN),
            "Float { field0: f64.from_bits(9221120237041090560) }",
        ),
    ];
    for (a, x) in &values {
        for (b, y) in &values {
            println!("    assert number__N_eq(N.{x}, N.{y}) == {}", a == b);
        }
    }
    println!("}}");
}

pub fn image() {
    use NormalForm::*;
    println!("test \"image normal form ordering\" {{");
    let forms = [
        Unaliased,
        PixelPacked,
        ImagePacked,
        RowMajorPacked,
        ColumnMajorPacked,
    ];
    for a in forms {
        for b in forms {
            let call =
                format!("images__flat__NormalForm_partial_cmp(NormalForm.{a:?}, NormalForm.{b:?})");
            match a.partial_cmp(&b) {
                Some(order) => println!(
                    "    assert match {call} {{ .Some(o) => o is .{order:?}, .None => false }}"
                ),
                None => println!("    assert {call}.is_none()"),
            }
        }
    }
    println!("}}");
}

pub fn imageproc() {
    use TransformationClass::*;
    let class = |c: &TransformationClass| match c {
        Translation => "Translation",
        Affine => "Affine",
        Projection => "Projection",
    };
    println!("test \"Haar start positions\" {{");
    for (inner, outer) in [
        (0, 0),
        (1, 1),
        (2, 1),
        (1, 9),
        (9, 9),
        (1, 255),
        (255, 255),
        (3, 200),
    ] {
        let range = start_positions(inner, outer);
        println!(
            "    assert start_positions({inner}, {outer}) == ({}, {})",
            range.start, range.end
        );
    }
    println!("}}");
    println!("test \"seam bounds and HOG lengths\" {{");
    for width in [0, 1, 640, 1 << 20, 1 << 40, usize::MAX] {
        for height in [0, 1, 2, 3, 480, 8193, 1 << 24] {
            println!(
                "    assert dp_fits_u64({width}, {height}) == {}",
                dp_fits_u64(width, height)
            );
        }
    }
    for (orientations, block_side, blocks_wide, blocks_high) in
        [(9, 2, 7, 15), (1, 1, 1, 1), (8, 3, 0, 4)]
    {
        let options = HogOptions {
            orientations,
            signed: true,
            cell_side: 8,
            block_side,
            block_stride: 1,
        };
        let spec = HogSpec {
            options,
            cells_wide: 8,
            cells_high: 16,
            blocks_wide,
            blocks_high,
        };
        let call = format!(
            "HogSpec {{ options: HogOptions {{ orientations: {orientations}, signed: true, cell_side: 8, block_side: {block_side}, block_stride: 1 }}, cells_wide: 8, cells_high: 16, blocks_wide: {blocks_wide}, blocks_high: {blocks_high} }}"
        );
        println!(
            "    assert hog__HogSpec_descriptor_length({call}) == {}",
            spec.descriptor_length()
        );
        println!(
            "    assert hog__HogSpec_block_descriptor_length({call}) == {}",
            spec.block_descriptor_length()
        );
        println!(
            "    assert hog__HogSpec_block_grid_lengths({call}) == {:?}",
            spec.block_grid_lengths()
        );
    }
    println!("}}");
    println!("test \"projected points\" {{");
    let transform = [1.5f32, -0.25, 3.0, 0.75, 2.0, -7.5, 0.01, -0.02, 1.0];
    for class in 0..3 {
        let name = ["Translation", "Affine", "Projection"][class];
        println!(
            "    let point{class} = Projection {{ transform: {transform:?}, inverse: {transform:?}, class: TransformationClass.{name} }}"
        );
        for (x, y) in [
            (0.0f32, 0.0f32),
            (-0.0, 1.0),
            (13.25, -4.5),
            (-100.0, 0.0),
            (1e30, 1e30),
        ] {
            let matrix = Matrix {
                transform,
                inverse: transform,
                class: match class {
                    0 => TransformationClass::Translation,
                    1 => TransformationClass::Affine,
                    _ => TransformationClass::Projection,
                },
            };
            let (a, b) = matrix * (x, y);
            println!(
                "    let (a, b): (f32, f32) = geometric_transformations__Projection_mul_2(point{class}, ({}, {}))",
                bits32(x),
                bits32(y)
            );
            println!(
                "    assert {}\n    assert {}",
                same!("a".to_string(), a),
                same!("b".to_string(), b)
            );
        }
    }
    println!("}}");
    println!("test \"projection composition\" {{");
    let classes = || [Translation, Affine, Projection];
    for (i, a) in classes().into_iter().enumerate() {
        for (j, b) in classes().into_iter().enumerate() {
            let m = |k: usize| {
                core::array::from_fn::<f32, 9, _>(|n| ((n * 7 + k * 5) % 11) as f32 * 0.3 - 1.4)
            };
            let text = |k: usize, c| {
                format!(
                    "Projection {{ transform: {:?}, inverse: {:?}, class: TransformationClass.{c} }}",
                    m(k),
                    m(k + 1)
                )
            };
            println!(
                "    let p{i}{j} = geometric_transformations__Projection_mul({}, {})",
                text(i, class(&a)),
                text(j + 3, class(&b))
            );
            let a = classes().into_iter().nth(i).unwrap();
            let p = Matrix {
                transform: m(i),
                inverse: m(i + 1),
                class: a,
            } * Matrix {
                transform: m(j + 3),
                inverse: m(j + 4),
                class: b,
            };
            println!("    assert p{i}{j}.class is .{}", class(&p.class));
            for n in 0..9 {
                println!(
                    "    assert p{i}{j}.transform[{n}].to_bits() == {} && p{i}{j}.inverse[{n}].to_bits() == {}",
                    p.transform[n].to_bits(),
                    p.inverse[n].to_bits()
                );
            }
        }
    }
    println!("}}");
}

pub fn algorithms() {
    println!("test \"binary greatest common divisor\" {{");
    for a in [0, 1, 2, 6, 17, 48, 270, 1 << 40, u64::MAX, u64::MAX - 1] {
        for b in [0, 1, 3, 18, 192, 1 << 33, u64::MAX] {
            println!(
                "    assert greatest_common_divisor_stein({a}, {b}) == {}",
                greatest_common_divisor_stein(a, b)
            );
        }
    }
    println!("}}");
    println!("test \"optional algorithm results\" {{");
    let coins: [&[usize]; 5] = [&[], &[1, 2, 5], &[2], &[2, 3, 5, 7, 11], &[7, 3]];
    for (i, coins) in coins.iter().enumerate() {
        println!("    let coins{i}: Vec<u64> = {coins:?}");
        for amount in [0, 1, 3, 5, 8, 11, 119] {
            option(
                format!("coin_change(coins{i}, {amount})"),
                coin_change(coins, amount),
            );
        }
    }
    let systems: [(&[i32], &[i32]); 5] = [
        (&[3, 5, 7], &[2, 3, 1]),
        (&[1, 4, 6], &[3, 5, 7]),
        (&[2, 3, 2], &[3, 5, 7]),
        (&[1, 1], &[4, 6]),
        (&[2, 5], &[2, 4]),
    ];
    for (i, (a, m)) in systems.iter().enumerate() {
        println!("    let residues{i}: Vec<i32> = {a:?}\n    let moduli{i}: Vec<i32> = {m:?}");
        option(
            format!("chinese_remainder_theorem(residues{i}, moduli{i})"),
            chinese_remainder_theorem(a, m),
        );
    }
    println!("}}");
    println!("test \"integer powers in algorithms\" {{");
    for eggs in 0..6 {
        for floors in 0..13 {
            option(
                format!("egg_drop({eggs}, {floors})"),
                egg_drop(eggs, floors),
            );
        }
    }
    for text in [
        "",
        "a",
        "abcde",
        "abcdefgh",
        "h\u{e9}\u{1f600}",
        "~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~",
    ] {
        println!("    assert fletcher(\"{text}\") == {}", fletcher(text));
    }
    for n in [
        0, 1, 9, 10, 153, 154, 370, 371, 407, 1634, 8208, 9474, 9475, 1741725, 146511208,
    ] {
        println!(
            "    assert is_armstrong_number({n}) == {}",
            is_armstrong_number(n)
        );
    }
    for base in [-3, 0, 1, 2, 3, 7] {
        for n in [-1, 0, 1, 2, 3, 8, 21, 100] {
            println!(
                "    assert {}",
                same!(
                    format!("get_nth_frizzy({base}, {n})"),
                    get_nth_frizzy(base, n)
                )
            );
        }
    }
    let mut collected = 0;
    let mut list = |call: String, ty: &str, values: Vec<usize>| {
        println!(
            "    let collected{collected}: Vec<u64> = {call}\n    let expected{collected}: {ty} = {values:?}\n    assert collected{collected} == expected{collected}"
        );
        collected += 1;
    };
    for sieve in [
        vec![],
        vec![true],
        vec![false, false, true, true, false, true],
        vec![false; 4],
    ] {
        for start in 0..=sieve.len() {
            let call = format!("extract_remaining_primes({sieve:?}, {start})");
            list(call, "Vec<u64>", extract_remaining_primes(&sieve, start));
        }
    }
    for z in [vec![], vec![3], vec![0, 3, 1, 3, 3], vec![0, 0, 2]] {
        for size in 0..4 {
            let call = format!("find_full_matches({z:?}, {size})");
            list(call, "Vec<u64>", find_full_matches(&z, size));
        }
    }
    for (case, (data, means)) in [
        (vec![], vec![1.0]),
        (vec![vec![]], vec![1.0]),
        (vec![vec![1.5, -2.0], vec![0.1, 1e300]], vec![0.2, -1e300]),
        (vec![vec![1.0, 2.0, 3.0], vec![4.0]], vec![0.5, 0.25]),
    ]
    .into_iter()
    .enumerate()
    {
        let rows = center_data(&data, &means);
        println!(
            "    let centered{case}: Vec<Vec<f64>> = center_data({data:?}, {means:?})\n    assert centered{case}.len() == {}",
            rows.len()
        );
        for (i, row) in rows.iter().enumerate() {
            println!("    assert centered{case}[{i}].len() == {}", row.len());
            for (j, value) in row.iter().enumerate() {
                println!(
                    "    assert centered{case}[{i}][{j}].to_bits() == {}",
                    value.to_bits()
                );
            }
        }
    }
    for p in [2, 3, 5, 7, 97] {
        for n in [0, 1, 4, 10, 99, 100, 1000] {
            println!("    assert index({p}, {n}) == {}", index(p, n));
        }
    }
    for x in [0.0, -0.0, 1.2345, -1.2345, 7.999, 1e9] {
        for scale in [0, 1, 3, 9] {
            println!(
                "    assert {}",
                same!(format!("floor({}, {scale})", bits64(x)), floor(x, scale))
            );
        }
    }
    for dimensions in [
        vec![2, 3],
        vec![40, 20, 30, 10, 30],
        vec![1, 2, 3, 4, 3],
        vec![10, 20, 30],
        vec![5, 4, 6, 2, 7, 9],
    ] {
        println!(
            "    assert (try matrix_chain_multiply({dimensions:?})).ok() == .Some({})",
            matrix_chain_multiply(dimensions.clone()).unwrap()
        );
    }
    for dimensions in [vec![], vec![5]] {
        assert!(matrix_chain_multiply(dimensions.clone()).is_err());
        println!("    assert (try matrix_chain_multiply({dimensions:?})).is_err()");
    }
    println!("}}");
}
