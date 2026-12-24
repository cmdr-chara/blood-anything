//! Bit comparisons for libm functions that evaluate floating-point exceptions.

fn bits64() -> Vec<u64> {
    let mut bits = vec![
        0,
        1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3e40_0000_0000_0000,
        0x3fe9_21fb_5444_2d18,
        0x3ff0_0000_0000_0000,
        0x3ff0_0000_0000_0001,
        0x3ff9_21fb_5444_2d18,
        0x4009_21fb_5444_2d18,
        0x4086_2e42_fefa_39ef,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0x7ff8_0000_0000_0001,
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for exponent in -12..20 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        bits.push((((1023 + exponent / 2) as u64) << 52) | (state >> 12));
    }
    bits.push(0x4430_0000_0000_0123);
    let negative: Vec<_> = bits.iter().map(|bits| bits | 1 << 63).collect();
    bits.extend(negative);
    bits
}

fn bits32() -> Vec<u32> {
    let mut bits = vec![
        0,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3200_0000,
        0x3f49_0fdb,
        0x3f80_0000,
        0x3f80_0001,
        0x3fc9_0fdb,
        0x4049_0fdb,
        0x42b1_7218,
        0x7f7f_ffff,
        0x7f80_0000,
        0x7fc0_0001,
    ];
    let mut state = 0x7f4a_7c15u32;
    for exponent in -12..16 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        bits.push((((127 + exponent / 2) as u32) << 23) | (state >> 9));
    }
    bits.push(0x6000_0123);
    let negative: Vec<_> = bits.iter().map(|bits| bits | 1 << 31).collect();
    bits.extend(negative);
    bits
}

macro_rules! unary {
    ($ty:ident, $all:expr; $($name:ident $method:ident),+ $(,)?) => { $(
        for (index, inputs) in $all.chunks(24).enumerate() {
            println!("test \"{} bits {index}\" {{", stringify!($name));
            for &bits in inputs {
                let x = <$ty>::from_bits(bits);
                let arg = format!("{}.from_bits({bits})", stringify!($ty));
                println!("    assert {}({arg}).to_bits() == {}", stringify!($name), libm::$name(x).to_bits());
                println!(
                    "    assert libm_helper__Libm_{}__{}({arg}).to_bits() == {}",
                    stringify!($ty),
                    stringify!($method),
                    libm::Libm::<$ty>::$method(x).to_bits()
                );
            }
            println!("}}");
        }
    )+ };
}

macro_rules! binary {
    ($ty:ident, $all:expr; $($name:ident $method:ident),+ $(,)?) => { $(
        for (index, inputs) in $all.chunks(8).enumerate() {
            println!("test \"{} bits {index}\" {{", stringify!($name));
            for &left in inputs {
                for &right in $all.iter().step_by(5) {
                    let (x, y) = (<$ty>::from_bits(left), <$ty>::from_bits(right));
                    let ty = stringify!($ty);
                    let args = format!("{ty}.from_bits({left}), {ty}.from_bits({right})");
                    println!("    assert {}({args}).to_bits() == {}", stringify!($name), libm::$name(x, y).to_bits());
                    println!(
                        "    assert libm_helper__Libm_{ty}__{}({args}).to_bits() == {}",
                        stringify!($method),
                        libm::Libm::<$ty>::$method(x, y).to_bits()
                    );
                }
            }
            println!("}}");
        }
    )+ };
}

macro_rules! shaped {
    ($ty:ident, $all:expr, $sincos:ident, $ilogb:ident) => {
        for (index, inputs) in $all.chunks(24).enumerate() {
            println!("test \"{} and {} {index}\" {{", stringify!($sincos), stringify!($ilogb));
            for (at, &bits) in inputs.iter().enumerate() {
                let x = <$ty>::from_bits(bits);
                let ty = stringify!($ty);
                let arg = format!("{ty}.from_bits({bits})");
                for (kind, name, pair) in [
                    ("a", stringify!($sincos).to_string(), libm::$sincos(x)),
                    ("b", format!("libm_helper__Libm_{ty}__sincos"), libm::Libm::<$ty>::sincos(x)),
                ] {
                    println!("    let {kind}{at} = {name}({arg})");
                    println!("    assert {kind}{at}.0.to_bits() == {}", pair.0.to_bits());
                    println!("    assert {kind}{at}.1.to_bits() == {}", pair.1.to_bits());
                }
                println!("    assert {}({arg}) == {}", stringify!($ilogb), libm::$ilogb(x));
                println!("    assert libm_helper__Libm_{ty}__ilogb({arg}) == {}", libm::Libm::<$ty>::ilogb(x));
            }
            println!("}}");
        }
    };
}

pub fn libm() {
    let wide = bits64();
    let narrow = bits32();
    unary!(f64, wide; acosh acosh, asinh asinh, atan atan, atanh atanh, cosh cosh, erf erf, erfc erfc,
        exp exp, exp10 exp10, exp2 exp2, expm1 expm1, j0 j0, j1 j1, log1p log1p, sin sin, cos cos, sinh sinh,
        tanh tanh, tgamma tgamma, y0 y0, y1 y1);
    unary!(f32, narrow; acoshf acosh, asinhf asinh, atanf atan, atanhf atanh, cosf cos, coshf cosh,
        erff erf, erfcf erfc, expf exp, exp10f exp10, exp2f exp2, expm1f expm1, log1pf log1p, sinhf sinh,
        tanhf tanh, tgammaf tgamma);
    binary!(f64, wide; atan2 atan2, nextafter nextafter);
    binary!(f32, narrow; atan2f atan2, nextafterf nextafter);
    shaped!(f64, wide, sincos, ilogb);
    shaped!(f32, narrow, sincosf, ilogbf);

    for n in [-7, -1, 0, 1, 2, 5, 33] {
        println!("test \"Bessel order {n}\" {{");
        for &bits in wide.iter().step_by(2) {
            let x = f64::from_bits(bits);
            for (name, result) in [
                ("jn", libm::jn(n, x)),
                ("yn", libm::yn(n, x)),
                ("libm_helper__Libm_f64__jn", libm::Libm::<f64>::jn(n, x)),
                ("libm_helper__Libm_f64__yn", libm::Libm::<f64>::yn(n, x)),
            ] {
                println!("    assert {name}({n}, f64.from_bits({bits})).to_bits() == {}", result.to_bits());
            }
        }
        println!("}}");
    }

    println!("test \"private exponential scaling\" {{");
    for x in [709.0f64, 710.0, 745.5, 1000.0, 1430.0, 1500.0] {
        let bits = x.to_bits();
        println!("    assert expo2(f64.from_bits({bits})).to_bits() == {}", crate::libm_private::expo2::expo2(x).to_bits());
        println!("    assert k_expo2(f64.from_bits({bits})).to_bits() == {}", crate::libm_private::k_expo2::k_expo2(x).to_bits());
    }
    for x in [88.0f32, 89.5, 103.0, 170.0, 200.0] {
        let bits = x.to_bits();
        println!("    assert k_expo2f(f32.from_bits({bits})).to_bits() == {}", crate::libm_private::k_expo2f::k_expo2f(x).to_bits());
    }
    println!("}}");
}
