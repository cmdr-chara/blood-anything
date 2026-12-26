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
            println!(
                "test \"{} and {} {index}\" {{",
                stringify!($sincos),
                stringify!($ilogb)
            );
            for (at, &bits) in inputs.iter().enumerate() {
                let x = <$ty>::from_bits(bits);
                let ty = stringify!($ty);
                let arg = format!("{ty}.from_bits({bits})");
                for (kind, name, pair) in [
                    ("a", stringify!($sincos).to_string(), libm::$sincos(x)),
                    (
                        "b",
                        format!("libm_helper__Libm_{ty}__sincos"),
                        libm::Libm::<$ty>::sincos(x),
                    ),
                ] {
                    println!("    let {kind}{at} = {name}({arg})");
                    println!("    assert {kind}{at}.0.to_bits() == {}", pair.0.to_bits());
                    println!("    assert {kind}{at}.1.to_bits() == {}", pair.1.to_bits());
                }
                println!(
                    "    assert {}({arg}) == {}",
                    stringify!($ilogb),
                    libm::$ilogb(x)
                );
                println!(
                    "    assert libm_helper__Libm_{ty}__ilogb({arg}) == {}",
                    libm::Libm::<$ty>::ilogb(x)
                );
            }
            println!("}}");
        }
    };
}

fn check_hex<T>(ty: &str, value: &str, formatter: &str, input: T)
where
    libm::support::Hexf<T>: std::fmt::LowerHex,
{
    let expected = libm::support::Hexf(input);
    let prefix = "math__support__hex_float__Hexf";
    let lower = format!("{prefix}_{formatter}");
    let arg = format!("Hexf<{ty}> {{ field0: {value} }}");
    println!("    assert {lower}({arg}) == \"{expected:x}\"");
    println!("    assert {prefix}_T__fmt<{ty}>({arg}, {lower}) == \"{expected}\"");
    println!("    assert {prefix}_T__fmt_debug<{ty}>({arg}, {lower}) == \"{expected:?}\"");
}

fn hex_formatters() {
    println!("test \"Hexf integer\" {{");
    for n in [i32::MIN, -1, 0, 15, i32::MAX] {
        check_hex("i32", &format!("{n}i32"), "i32__fmt", n);
    }
    println!("}}");

    macro_rules! floats {
        ($float:ident, $int:ident, $signed:ident) => {{
            let ty = stringify!($float);
            let args = format!("<{}, {}, {ty}>", stringify!($int), stringify!($signed));
            let tiny = $float::from_bits(1);
            let inputs = [
                0.0,
                -0.0,
                tiny,
                -tiny,
                $float::MIN_POSITIVE,
                1.0,
                -1.5,
                $float::MAX,
                $float::INFINITY,
                $float::NEG_INFINITY,
                $float::NAN,
                -$float::NAN,
            ];
            println!("test \"Hexf {ty} and pairs\" {{");
            for (index, x) in inputs.into_iter().enumerate() {
                let y = inputs[inputs.len() - 1 - index];
                let n = index as i32 - 6;
                let a = format!("{ty}.from_bits({})", x.to_bits());
                let b = format!("{ty}.from_bits({})", y.to_bits());
                println!(
                    "    assert fmt_any_hex{args}({a}) == \"{:x}\"",
                    libm::support::Hexf(x)
                );
                check_hex(ty, &a, &format!("F__fmt{args}"), x);
                check_hex(
                    &format!("({ty}, {ty})"),
                    &format!("({a}, {b})"),
                    &format!("_F__F___fmt{args}"),
                    (x, y),
                );
                check_hex(
                    &format!("({ty}, i32)"),
                    &format!("({a}, {n}i32)"),
                    &format!("_F__i32___fmt{args}"),
                    (x, n),
                );
            }
            println!("}}");
        }};
    }
    floats!(f32, u32, i32);
    floats!(f64, u64, i64);
}

pub fn libm() {
    hex_formatters();
    let wide = bits64();
    let narrow = bits32();
    unary!(f64, wide; acosh acosh, asinh asinh, atan atan, atanh atanh, cosh cosh, erf erf, erfc erfc,
        exp exp, exp10 exp10, exp2 exp2, expm1 expm1, j0 j0, j1 j1, log1p log1p, sin sin, cos cos, sinh sinh,
        tan tan, cbrt cbrt, rint rint, tanh tanh, tgamma tgamma, y0 y0, y1 y1);
    unary!(f32, narrow; acoshf acosh, asinhf asinh, atanf atan, atanhf atanh, cosf cos, coshf cosh,
        erff erf, erfcf erfc, expf exp, exp10f exp10, exp2f exp2, expm1f expm1, log1pf log1p, sinf sin, sinhf sinh,
        tanf tan, cbrtf cbrt, rintf rint, j0f j0, j1f j1, y0f y0, y1f y1, tanhf tanh, tgammaf tgamma);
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
                println!(
                    "    assert {name}({n}, f64.from_bits({bits})).to_bits() == {}",
                    result.to_bits()
                );
            }
            let x32 = f32::from_bits(bits as u32);
            for (name, result) in [
                ("jnf", libm::jnf(n, x32)),
                ("ynf", libm::ynf(n, x32)),
                ("libm_helper__Libm_f32__jn", libm::Libm::<f32>::jn(n, x32)),
                ("libm_helper__Libm_f32__yn", libm::Libm::<f32>::yn(n, x32)),
            ] {
                println!(
                    "    assert {name}({n}, f32.from_bits({})).to_bits() == {}",
                    bits as u32,
                    result.to_bits()
                );
            }
        }
        println!("}}");
    }

    // With libm's default features, math/arch/mod.rs adds a second body
    // for these four functions only on NEON. The wasm32 rounding routines
    // require unstable-intrinsics, which the benchmark does not enable.
    let has_neon = cfg!(all(
        any(target_arch = "aarch64", target_arch = "arm64ec"),
        target_feature = "neon"
    ));
    let available = |name: &&str| has_neon || !name.ends_with("_2");
    println!("test \"fma and rounding modes\" {{");
    for (index, &xb) in wide.iter().step_by(3).enumerate() {
        let yb = wide[(index * 5 + 1) % wide.len()];
        let zb = wide[(index * 7 + 2) % wide.len()];
        let (x, y, z) = (f64::from_bits(xb), f64::from_bits(yb), f64::from_bits(zb));
        let result = libm::fma(x, y, z).to_bits();
        let args = format!("f64.from_bits({xb}), f64.from_bits({yb}), f64.from_bits({zb})");
        for name in ["fma", "fma_2", "f64_fma", "libm_helper__Libm_f64__fma"]
            .into_iter()
            .filter(available)
        {
            println!("    assert {name}({args}).to_bits() == {result}");
        }
        let (x, y, z) = (
            f32::from_bits(xb as u32),
            f32::from_bits(yb as u32),
            f32::from_bits(zb as u32),
        );
        let result = libm::fmaf(x, y, z).to_bits();
        let args = format!(
            "f32.from_bits({}), f32.from_bits({}), f32.from_bits({})",
            xb as u32, yb as u32, zb as u32
        );
        for name in ["fmaf", "fmaf_2", "f32_fma", "libm_helper__Libm_f32__fma"]
            .into_iter()
            .filter(available)
        {
            println!("    assert {name}({args}).to_bits() == {result}");
        }
    }
    for &bits in wide.iter().step_by(2) {
        let x = f64::from_bits(bits);
        let result = libm::rint(x).to_bits();
        for name in ["rint", "rint_2", "libm_helper__Libm_f64__rint"]
            .into_iter()
            .filter(available)
        {
            println!("    assert {name}(f64.from_bits({bits})).to_bits() == {result}");
        }
        let x32 = f32::from_bits(bits as u32);
        let result = libm::rintf(x32).to_bits();
        for name in ["rintf", "rintf_2", "libm_helper__Libm_f32__rint"]
            .into_iter()
            .filter(available)
        {
            println!(
                "    assert {name}(f32.from_bits({})).to_bits() == {result}",
                bits as u32
            );
        }
    }
    println!("}}");

    println!("test \"private f32 Bessel common\" {{");
    for &bits in narrow.iter().step_by(3) {
        let x = f32::from_bits(bits);
        let ix = x.to_bits() & 0x7fff_ffff;
        for y0 in [false, true] {
            let result = crate::typed_kernels::j0f::order0::common(ix, x, y0);
            println!(
                "    assert common_2({ix}u32, f32.from_bits({bits}), {y0}).to_bits() == {}",
                result.to_bits()
            );
        }
        for (y1, sign) in [(false, false), (true, false), (false, true), (true, true)] {
            let result = crate::typed_kernels::j0f::order1::common(ix, x, y1, sign);
            println!(
                "    assert common_4({ix}u32, f32.from_bits({bits}), {y1}, {sign}).to_bits() == {}",
                result.to_bits()
            );
        }
    }
    println!("}}");

    println!("test \"normalize and private cbrt rounding\" {{");
    use libm::support::{Float, Round};
    for bits in [0u32, 1, 2, 0x007f_ffff, 0x0080_0000, 0x00ff_ffff] {
        let (exp, sig) = <f32 as Float>::normalize(bits);
        println!("    let n32_{bits} = f32_normalize({bits}u32)");
        println!("    assert n32_{bits}.0 == {exp} && n32_{bits}.1 == {sig}u32");
    }
    for bits in [
        0u64,
        1,
        2,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x001f_ffff_ffff_ffff,
    ] {
        let (exp, sig) = <f64 as Float>::normalize(bits);
        println!("    let n64_{bits} = f64_normalize({bits}u64)");
        println!("    assert n64_{bits}.0 == {exp} && n64_{bits}.1 == {sig}u64");
    }
    for (index, &bits) in wide.iter().step_by(4).enumerate() {
        let round = [
            Round::Nearest,
            Round::Negative,
            Round::Positive,
            Round::Zero,
        ][index % 4];
        let result = crate::libm_private::cbrt_original::cbrt_round(f64::from_bits(bits), round);
        let variant = format!("Round.{round:?}");
        println!("    let cr{index} = cbrt_round(f64.from_bits({bits}), {variant})");
        println!(
            "    assert cr{index}.val.to_bits() == {}",
            result.val.to_bits()
        );
        println!("    assert cr{index}.status.field0 == 0u8");
    }
    println!("}}");

    println!("test \"generic float instances\" {{");
    for (index, &bits) in narrow.iter().step_by(7).enumerate() {
        if index != 0 {
            println!("}}");
            println!("test \"generic float instances narrow {index}\" {{");
        }
        let x = f32::from_bits(bits);
        println!(
            "    assert fabs__f32(f32.from_bits({bits})).to_bits() == {}",
            libm::generic::fabs(x).to_bits()
        );
        println!(
            "    assert fabs(f32.from_bits({bits})).to_bits() == {}",
            libm::generic::fabs(x).to_bits()
        );
        println!(
            "    assert exp_unbiased__f32(f32.from_bits({bits})) == {}",
            <f32 as libm::support::Float>::exp_unbiased(x)
        );
        println!(
            "    assert exp_unbiased(f32.from_bits({bits})) == {}",
            <f32 as libm::support::Float>::exp_unbiased(x)
        );
        println!(
            "    assert is_subnormal(f32.from_bits({bits})) == {}",
            <f32 as libm::support::Float>::is_subnormal(x)
        );
        println!(
            "    assert signum(f32.from_bits({bits})).to_bits() == {}",
            <f32 as libm::support::Float>::signum(x).to_bits()
        );
        println!(
            "    assert to_bits_signed(f32.from_bits({bits})) == {}",
            <f32 as libm::support::Float>::to_bits_signed(x)
        );
        println!(
            "    assert frac(f32.from_bits({bits})) == {}",
            <f32 as libm::support::Float>::frac(x)
        );
        for (name, result) in [
            ("ceil", libm::generic::ceil(x)),
            ("floor", libm::generic::floor(x)),
            ("trunc", libm::generic::trunc(x)),
            ("round", libm::generic::round(x)),
        ] {
            println!(
                "    assert {name}(f32.from_bits({bits})).to_bits() == {}",
                result.to_bits()
            );
        }
        let scale = [-73i32, -13, 0, 9, 120][index % 5];
        println!(
            "    assert scalbn(f32.from_bits({bits}), {scale}).to_bits() == {}",
            libm::generic::scalbn(x, scale).to_bits()
        );
        let y = f32::from_bits(narrow[(index * 3 + 1) % narrow.len()]);
        let ybits = y.to_bits();
        let args = format!("f32.from_bits({bits}), f32.from_bits({ybits})");
        for (name, result) in [
            ("copysign__f32", libm::generic::copysign(x, y)),
            ("fdim__f32", libm::generic::fdim(x, y)),
            ("fmax__f32", libm::generic::fmax(x, y)),
            ("fmaximum__f32", libm::generic::fmaximum(x, y)),
            ("fmaximum_num__f32", libm::generic::fmaximum_num(x, y)),
            ("fmin__f32", libm::generic::fmin(x, y)),
            ("fminimum__f32", libm::generic::fminimum(x, y)),
            ("fminimum_num__f32", libm::generic::fminimum_num(x, y)),
        ] {
            println!(
                "    assert {name}({args}).to_bits() == {}",
                result.to_bits()
            );
        }
        for (name, result) in [
            ("copysign", libm::generic::copysign(x, y)),
            ("fdim", libm::generic::fdim(x, y)),
            ("fmax", libm::generic::fmax(x, y)),
            ("fmaximum", libm::generic::fmaximum(x, y)),
            ("fmaximum_num", libm::generic::fmaximum_num(x, y)),
            ("fmin", libm::generic::fmin(x, y)),
            ("fminimum", libm::generic::fminimum(x, y)),
            ("fminimum_num", libm::generic::fminimum_num(x, y)),
        ] {
            println!(
                "    assert {name}({args}).to_bits() == {}",
                result.to_bits()
            );
        }
        println!(
            "    assert biteq(f32.from_bits({bits}), f32.from_bits({ybits})) == {}",
            <f32 as libm::support::Float>::biteq(x, y)
        );
    }
    println!("}}");
    println!("test \"generic float instances wide\" {{");
    for (index, &bits) in wide.iter().step_by(9).enumerate() {
        if index != 0 {
            println!("}}");
            println!("test \"generic float instances wide {index}\" {{");
        }
        let x = f64::from_bits(bits);
        println!(
            "    assert fabs__f64(f64.from_bits({bits})).to_bits() == {}",
            libm::generic::fabs(x).to_bits()
        );
        println!(
            "    assert fabs(f64.from_bits({bits})).to_bits() == {}",
            libm::generic::fabs(x).to_bits()
        );
        println!(
            "    assert exp_unbiased__f64(f64.from_bits({bits})) == {}",
            <f64 as libm::support::Float>::exp_unbiased(x)
        );
        println!(
            "    assert exp_unbiased(f64.from_bits({bits})) == {}",
            <f64 as libm::support::Float>::exp_unbiased(x)
        );
        println!(
            "    assert is_subnormal(f64.from_bits({bits})) == {}",
            <f64 as libm::support::Float>::is_subnormal(x)
        );
        println!(
            "    assert signum(f64.from_bits({bits})).to_bits() == {}",
            <f64 as libm::support::Float>::signum(x).to_bits()
        );
        println!(
            "    assert to_bits_signed(f64.from_bits({bits})) == {}",
            <f64 as libm::support::Float>::to_bits_signed(x)
        );
        println!(
            "    assert frac(f64.from_bits({bits})) == {}",
            <f64 as libm::support::Float>::frac(x)
        );
        for (name, result) in [
            ("ceil", libm::generic::ceil(x)),
            ("floor", libm::generic::floor(x)),
            ("trunc", libm::generic::trunc(x)),
            ("round", libm::generic::round(x)),
        ] {
            println!(
                "    assert {name}(f64.from_bits({bits})).to_bits() == {}",
                result.to_bits()
            );
        }
        let scale = [-73i32, -13, 0, 9, 120][index % 5];
        println!(
            "    assert scalbn(f64.from_bits({bits}), {scale}).to_bits() == {}",
            libm::generic::scalbn(x, scale).to_bits()
        );
        let y = f64::from_bits(wide[(index * 5 + 1) % wide.len()]);
        let ybits = y.to_bits();
        let args = format!("f64.from_bits({bits}), f64.from_bits({ybits})");
        for (name, result) in [
            ("copysign__f64", libm::generic::copysign(x, y)),
            ("fdim__f64", libm::generic::fdim(x, y)),
            ("fmax__f64", libm::generic::fmax(x, y)),
            ("fmaximum__f64", libm::generic::fmaximum(x, y)),
            ("fmaximum_num__f64", libm::generic::fmaximum_num(x, y)),
            ("fmin__f64", libm::generic::fmin(x, y)),
            ("fminimum__f64", libm::generic::fminimum(x, y)),
            ("fminimum_num__f64", libm::generic::fminimum_num(x, y)),
        ] {
            println!(
                "    assert {name}({args}).to_bits() == {}",
                result.to_bits()
            );
        }
        for (name, result) in [
            ("copysign", libm::generic::copysign(x, y)),
            ("fdim", libm::generic::fdim(x, y)),
            ("fmax", libm::generic::fmax(x, y)),
            ("fmaximum", libm::generic::fmaximum(x, y)),
            ("fmaximum_num", libm::generic::fmaximum_num(x, y)),
            ("fmin", libm::generic::fmin(x, y)),
            ("fminimum", libm::generic::fminimum(x, y)),
            ("fminimum_num", libm::generic::fminimum_num(x, y)),
        ] {
            println!(
                "    assert {name}({args}).to_bits() == {}",
                result.to_bits()
            );
        }
        println!(
            "    assert biteq(f64.from_bits({bits}), f64.from_bits({ybits})) == {}",
            <f64 as libm::support::Float>::biteq(x, y)
        );
    }
    println!("}}");

    use libm::support::DInt;
    println!("test \"generic integer halves\" {{");
    for (lo, hi) in [(0u8, 0u8), (1, 2), (0xab, 0xcd)] {
        let expected = <u16 as libm::support::DInt>::from_lo_hi(lo, hi);
        println!("    assert from_lo_hi<u8, u16>({lo}u8, {hi}u8) == {expected}u16");
    }
    for (lo, hi) in [(0u16, 0u16), (1, 2), (0xabcd, 0xef01)] {
        let expected = <u32 as libm::support::DInt>::from_lo_hi(lo, hi);
        println!("    assert from_lo_hi<u16, u32>({lo}u16, {hi}u16) == {expected}u32");
    }
    for (lo, hi) in [(0u32, 0u32), (1, 2), (0x89ab_cdef, 0x0123_4567)] {
        let expected = <u64 as libm::support::DInt>::from_lo_hi(lo, hi);
        println!("    assert from_lo_hi<u32, u64>({lo}u32, {hi}u32) == {expected}u64");
    }
    for (a, b) in [(0u8, 0u8), (0xff, 0xff), (0x35, 0x91)] {
        let expected = <u8 as libm::support::HInt>::widen_mul(a, b).hi();
        println!("    assert wmulh<u16, u8>({a}u8, {b}u8) == {expected}u8");
    }
    for (a, b) in [(0u16, 0u16), (0xffff, 0xffff), (0x3579, 0x91bd)] {
        let expected = <u16 as libm::support::HInt>::widen_mul(a, b).hi();
        println!("    assert wmulh<u32, u16>({a}u16, {b}u16) == {expected}u16");
    }
    for (a, b) in [
        (0u32, 0u32),
        (0xffff_ffff, 0xffff_ffff),
        (0x3579_91bd, 0x0246_8ace),
    ] {
        let expected = <u32 as libm::support::HInt>::widen_mul(a, b).hi();
        println!("    assert wmulh<u64, u32>({a}u32, {b}u32) == {expected}u32");
    }
    for (a, b) in [
        (0u64, 0u64),
        (0xffff_ffff_ffff_ffff, 0xffff_ffff_ffff_ffff),
        (0x3579_91bd_0246_8ace, 0xfedc_ba98_7654_3210),
    ] {
        let expected = <u64 as libm::support::HInt>::widen_mul(a, b).hi();
        println!("    assert wmulh<(u64, u64), u64>({a}u64, {b}u64) == {expected}u64");
    }
    println!("}}");

    fn status_bits(status: libm::support::Status) -> u8 {
        use libm::support::Status;
        match status {
            Status::OK => 0,
            Status::UNDERFLOW => 16,
            Status::INEXACT => 32,
            other => panic!("unexpected rounding status {other:?}"),
        }
    }

    // Public fmaf uses the wide algorithm and discards the status.
    macro_rules! check_fma_round {
        ($ty:ident, $int:ident, $signed:ident) => {{
            let ty = stringify!($ty);
            let int = stringify!($int);
            let signed = stringify!($signed);
            let tiny = $ty::from_bits(16);
            let eps = $ty::EPSILON;
            let cases = [
                (1.5, 2.0, -0.5),
                (1.0 + eps, 1.0 - eps, -1.0),
                (-tiny, tiny, 0.0),
                (-0.0, 1.0, -0.0),
                ($ty::MAX, 2.0, 1.0),
                (1.0, 1.0, -$ty::NAN),
                (1.0, 1.0, $ty::INFINITY),
                (tiny, tiny, $ty::from_bits($ty::MIN_POSITIVE.to_bits() - 8)),
                (tiny, tiny, -$ty::MIN_POSITIVE),
            ];
            println!("test \"generic fma_round {ty}\" {{");
            use libm::support::Round;
            for round in [Round::Nearest, Round::Negative, Round::Positive, Round::Zero] {
                for (index, (x, y, z)) in cases.into_iter().enumerate() {
                    let result = crate::libm_private::fma_original::fma_round::<$ty>(x, y, z, round);
                    let var = format!("r{round:?}{index}");
                    println!(
                        "    let {var} = fma_round<{int}, {signed}, {ty}>({ty}.from_bits({}), {ty}.from_bits({}), {ty}.from_bits({}), Round.{round:?})",
                        x.to_bits(), y.to_bits(), z.to_bits()
                    );
                    println!("    assert {var}.val.to_bits() == {}", result.val.to_bits());
                    println!("    assert {var}.status.field0 == {}u8", status_bits(result.status));
                }
            }
            println!("}}");
        }};
    }
    check_fma_round!(f32, u32, i32);
    check_fma_round!(f64, u64, i64);

    println!("test \"generic rounding status instances\" {{");
    for (index, &bits) in narrow.iter().step_by(8).enumerate() {
        if index != 0 {
            println!("}}");
            println!("test \"generic rounding status narrow {index}\" {{");
        }
        let x = f32::from_bits(bits);
        for (name, result) in [
            (
                "ceil_status__f32",
                crate::libm_private::ceil_original::ceil_status(x),
            ),
            (
                "floor_status__f32",
                crate::libm_private::floor_original::floor_status(x),
            ),
            (
                "trunc_status__f32",
                crate::libm_private::trunc_original::trunc_status(x),
            ),
        ] {
            println!("    let gs32_{index}_{name} = {name}(f32.from_bits({bits}))");
            println!(
                "    assert gs32_{index}_{name}.val.to_bits() == {}",
                result.val.to_bits()
            );
            println!(
                "    assert gs32_{index}_{name}.status.field0 == {}u8",
                status_bits(result.status)
            );
            let direct = name.trim_end_matches("__f32");
            println!("    let gd32_{index}_{direct} = {direct}(f32.from_bits({bits}))");
            println!(
                "    assert gd32_{index}_{direct}.val.to_bits() == {}",
                result.val.to_bits()
            );
            println!(
                "    assert gd32_{index}_{direct}.status.field0 == {}u8",
                status_bits(result.status)
            );
        }
    }
    println!("}}");
    println!("test \"generic rounding status wide\" {{");
    for (index, &bits) in wide.iter().step_by(10).enumerate() {
        if index != 0 {
            println!("}}");
            println!("test \"generic rounding status wide {index}\" {{");
        }
        let x = f64::from_bits(bits);
        for (name, result) in [
            (
                "ceil_status__f64",
                crate::libm_private::ceil_original::ceil_status(x),
            ),
            (
                "floor_status__f64",
                crate::libm_private::floor_original::floor_status(x),
            ),
            (
                "trunc_status__f64",
                crate::libm_private::trunc_original::trunc_status(x),
            ),
        ] {
            println!("    let gs64_{index}_{name} = {name}(f64.from_bits({bits}))");
            println!(
                "    assert gs64_{index}_{name}.val.to_bits() == {}",
                result.val.to_bits()
            );
            println!(
                "    assert gs64_{index}_{name}.status.field0 == {}u8",
                status_bits(result.status)
            );
            let direct = name.trim_end_matches("__f64");
            println!("    let gd64_{index}_{direct} = {direct}(f64.from_bits({bits}))");
            println!(
                "    assert gd64_{index}_{direct}.val.to_bits() == {}",
                result.val.to_bits()
            );
            println!(
                "    assert gd64_{index}_{direct}.status.field0 == {}u8",
                status_bits(result.status)
            );
        }
    }
    println!("}}");

    println!("test \"generic integer combining\" {{");
    for (lo, hi) in [
        (0u32, 0u32),
        (3, 5),
        (u32::MAX, 17),
        (0x1234_5678, 0x9abc_def0),
    ] {
        let result = <u64 as libm::support::DInt>::from_lo_hi(lo, hi);
        println!("    assert from_lo_hi<u32, u64>({lo}u32, {hi}u32) == {result}u64");
    }
    println!("}}");

    println!("test \"private exponential scaling\" {{");
    for x in [709.0f64, 710.0, 745.5, 1000.0, 1430.0, 1500.0] {
        let bits = x.to_bits();
        println!(
            "    assert expo2(f64.from_bits({bits})).to_bits() == {}",
            crate::libm_private::expo2::expo2(x).to_bits()
        );
        println!(
            "    assert k_expo2(f64.from_bits({bits})).to_bits() == {}",
            crate::libm_private::k_expo2::k_expo2(x).to_bits()
        );
    }
    for x in [88.0f32, 89.5, 103.0, 170.0, 200.0] {
        let bits = x.to_bits();
        println!(
            "    assert k_expo2f(f32.from_bits({bits})).to_bits() == {}",
            crate::libm_private::k_expo2f::k_expo2f(x).to_bits()
        );
    }
    println!("}}");
}
