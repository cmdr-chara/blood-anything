// Compare libm kernels, enum pairs and matrix products through the original code.
use crate::typed_floats::original::{N, Projection as Matrix, TransformationClass};
use image::flat::NormalForm;
use the_algorithms_rust::math::greatest_common_divisor_stein;

#[allow(dead_code, clippy::all)]
mod j0 {
    include!("libm_j0.rs");
}
#[allow(dead_code, clippy::all)]
mod j0f {
    include!("libm_j0f.rs");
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
}
