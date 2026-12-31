//! Runtime comparisons for generic bodies that previously had no direct oracle.
include!("missing_rust.rs");
include!("missing_imageproc.rs");
include!("missing_image.rs");
include!("missing_itertools.rs");

pub mod json_fix_original {
    use serde_json::error::Category;
    use std::io;
    include!("json_private.rs");
}

use std::fmt::Debug;

#[derive(Clone, Copy)]
struct DefaultAlphaNoPixel([u8; 2]);
#[derive(Clone, Copy)]
struct DefaultAlphaYesPixel([u8; 2]);

macro_rules! impl_alpha_probe_pixel {
    ($name:ident, $has_alpha:expr, $to_luma_alpha:expr) => {
        impl image::Pixel for $name {
            type Subpixel = u8;
            const CHANNEL_COUNT: u8 = 2;
            const COLOR_MODEL: &'static str = "alpha-probe";
            const HAS_ALPHA: bool = $has_alpha;

            fn channels(&self) -> &[u8] {
                &self.0
            }
            fn channels_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
            fn from_slice(_slice: &[u8]) -> &Self {
                unimplemented!()
            }
            fn from_slice_mut(_slice: &mut [u8]) -> &mut Self {
                unimplemented!()
            }
            fn pixels_from_channels(_slice: &[u8]) -> &[Self] {
                unimplemented!()
            }
            fn pixels_from_channels_mut(_slice: &mut [u8]) -> &mut [Self] {
                unimplemented!()
            }
            fn pixels_as_channels(_slice: &[Self]) -> &[u8] {
                unimplemented!()
            }
            fn pixels_as_channels_mut(_slice: &mut [Self]) -> &mut [u8] {
                unimplemented!()
            }
            fn broadcast(_value: u8) -> Self {
                unimplemented!()
            }
            fn to_rgb(&self) -> image::Rgb<u8> {
                unimplemented!()
            }
            fn to_rgba(&self) -> image::Rgba<u8> {
                unimplemented!()
            }
            fn to_luma(&self) -> image::Luma<u8> {
                unimplemented!()
            }
            fn to_luma_alpha(&self) -> image::LumaA<u8> {
                ($to_luma_alpha)(self)
            }
            fn apply<F>(&mut self, f: F)
            where
                F: FnMut(u8) -> u8,
            {
                self.0 = self.0.map(f);
            }
            fn apply_with_alpha<F, G>(&mut self, mut f: F, mut g: G)
            where
                F: FnMut(u8) -> u8,
                G: FnMut(u8) -> u8,
            {
                self.0[0] = f(self.0[0]);
                self.0[1] = if $has_alpha { g(self.0[1]) } else { f(self.0[1]) };
            }
            fn apply2<F>(&mut self, other: &Self, mut f: F)
            where
                F: FnMut(u8, u8) -> u8,
            {
                self.0[0] = f(self.0[0], other.0[0]);
                self.0[1] = f(self.0[1], other.0[1]);
            }
            fn invert(&mut self) {
                unimplemented!()
            }
            fn blend(&mut self, _other: &Self) {
                unimplemented!()
            }
        }
    };
}

impl_alpha_probe_pixel!(
    DefaultAlphaNoPixel,
    false,
    |_pixel: &DefaultAlphaNoPixel| {
        unreachable!("the no-alpha branch never asks for luma-alpha")
    }
);
impl_alpha_probe_pixel!(
    DefaultAlphaYesPixel,
    true,
    |pixel: &DefaultAlphaYesPixel| { image::LumaA([pixel.0[0], pixel.0[1]]) }
);

trait CopiedEnlargeable: Sized + num::Bounded + num::NumCast {
    type Larger: Copy
        + num::NumCast
        + num::Num
        + PartialOrd<Self::Larger>
        + Clone
        + num::Bounded
        + std::ops::AddAssign;

    // Exact default bodies copied from the pinned Enlargeable trait.
    fn clamp_from(n: Self::Larger) -> Self {
        if n > Self::max_value().to_larger() {
            Self::max_value()
        } else if n < Self::min_value().to_larger() {
            Self::min_value()
        } else {
            num::NumCast::from(n).unwrap()
        }
    }

    fn to_larger(self) -> Self::Larger {
        num::NumCast::from(self).unwrap()
    }
}
impl CopiedEnlargeable for u8 { type Larger = u32; }
impl CopiedEnlargeable for u16 { type Larger = u32; }
impl CopiedEnlargeable for u32 { type Larger = u64; }


trait CopiedRgbToLuma: Copy + Sized + CopiedEnlargeable {
    // Exact default body copied from the pinned private RgbToLuma trait.
    fn rgb_to_luma(r: Self, g: Self, b: Self) -> Self {
        use num::NumCast;
        const SRGB_LUMA: [u32; 3] = [2126, 7152, 722];
        const SRGB_LUMA_DIV: u32 = 10000;
        let l = <Self::Larger as NumCast>::from(SRGB_LUMA[0]).unwrap() * r.to_larger()
            + <Self::Larger as NumCast>::from(SRGB_LUMA[1]).unwrap() * g.to_larger()
            + <Self::Larger as NumCast>::from(SRGB_LUMA[2]).unwrap() * b.to_larger();
        Self::clamp_from(l / <Self::Larger as NumCast>::from(SRGB_LUMA_DIV).unwrap())
    }
}
impl CopiedRgbToLuma for u16 {}
impl CopiedRgbToLuma for u32 {}

fn rgb_to_luma_u16_oracle(r: u16, g: u16, b: u16) -> u16 {
    <u16 as CopiedRgbToLuma>::rgb_to_luma(r, g, b)
}

fn rgb_to_luma_u32_oracle(r: u32, g: u32, b: u32) -> u32 {
    <u32 as CopiedRgbToLuma>::rgb_to_luma(r, g, b)
}

mod copied_color_conversions {
    use image::{Luma, LumaA, Pixel, Primitive, Rgb, Rgba};
    use num::Zero;

    pub trait FromPrimitive<Component> {
        /// Converts from any pixel component type to this type.
        fn from_primitive(component: Component) -> Self;
    }

    impl FromPrimitive<u8> for u8 {
        fn from_primitive(sample: u8) -> Self {
            sample
        }
    }
    impl FromPrimitive<u16> for u16 {
        fn from_primitive(sample: u16) -> Self {
            sample
        }
    }
    impl FromPrimitive<u16> for u8 {
        fn from_primitive(c16: u16) -> Self {
            // This expression calculates:
            //    round(c * u8::MAX / u16::MAX)
            //  = round(c * 255 / 65535)
            //  = round(c / 257)
            //  = trunc((c + 128) / 257)
            let x: u32 = c16.into();
            ((x + 128) / 257) as u8
        }
    }
    impl FromPrimitive<u8> for u16 {
        fn from_primitive(c8: u8) -> Self {
            // This weird casting to u64 and back to u16 is to help the compiler
            // optimize RGBA8 -> RGBA16 conversions. Without it, the conversion is
            // not properly vectorized and about 30% slower.
            let x: u64 = c8.into();
            ((x << 8) | x) as u16
        }
    }

    pub trait FromColor<Other> {
        /// Changes `self` to represent `Other` in the color space of `Self`
        #[allow(clippy::wrong_self_convention)]
        fn from_color(&mut self, _: &Other);
    }

    /// Copy-based conversions to target pixel types using `FromColor`.
    pub(crate) trait IntoColor<Other> {
        /// Constructs a pixel of the target type and converts this pixel into it.
        #[allow(clippy::wrong_self_convention)]
        fn into_color(&self) -> Other;
    }

    impl<O, S> IntoColor<O> for S
    where
        O: Pixel + FromColor<S>,
    {
        #[allow(clippy::wrong_self_convention)]
        fn into_color(&self) -> O {
            let mut pix = O::broadcast(Zero::zero());
            pix.from_color(self);
            pix
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Luma<S>> for Luma<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Luma<S>) {
            let own = self.channels_mut();
            let other = other.channels();
            own[0] = T::from_primitive(other[0]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<LumaA<S>> for Luma<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &LumaA<S>) {
            self.channels_mut()[0] = T::from_primitive(other.channels()[0]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<LumaA<S>> for LumaA<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &LumaA<S>) {
            let own = self.channels_mut();
            let other = other.channels();
            own[0] = T::from_primitive(other[0]);
            own[1] = T::from_primitive(other[1]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Luma<S>> for LumaA<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Luma<S>) {
            let gray_a = self.channels_mut();
            gray_a[0] = T::from_primitive(other.channels()[0]);
            gray_a[1] = T::DEFAULT_MAX_VALUE;
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Rgba<S>> for Rgba<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Rgba<S>) {
            let own = &mut self.0;
            let other = &other.0;
            own[0] = T::from_primitive(other[0]);
            own[1] = T::from_primitive(other[1]);
            own[2] = T::from_primitive(other[2]);
            own[3] = T::from_primitive(other[3]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Rgb<S>> for Rgba<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Rgb<S>) {
            let rgba = &mut self.0;
            let rgb = &other.0;
            rgba[0] = T::from_primitive(rgb[0]);
            rgba[1] = T::from_primitive(rgb[1]);
            rgba[2] = T::from_primitive(rgb[2]);
            rgba[3] = T::DEFAULT_MAX_VALUE;
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<LumaA<S>> for Rgba<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, gray: &LumaA<S>) {
            let rgba = &mut self.0;
            let gray = &gray.0;
            rgba[0] = T::from_primitive(gray[0]);
            rgba[1] = T::from_primitive(gray[0]);
            rgba[2] = T::from_primitive(gray[0]);
            rgba[3] = T::from_primitive(gray[1]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Luma<S>> for Rgba<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, gray: &Luma<S>) {
            let rgba = &mut self.0;
            let gray = gray.0[0];
            rgba[0] = T::from_primitive(gray);
            rgba[1] = T::from_primitive(gray);
            rgba[2] = T::from_primitive(gray);
            rgba[3] = T::DEFAULT_MAX_VALUE;
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Rgb<S>> for Rgb<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Rgb<S>) {
            let own = &mut self.0;
            let other = &other.0;
            own[0] = T::from_primitive(other[0]);
            own[1] = T::from_primitive(other[1]);
            own[2] = T::from_primitive(other[2]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Rgba<S>> for Rgb<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Rgba<S>) {
            let rgb = &mut self.0;
            let rgba = &other.0;
            rgb[0] = T::from_primitive(rgba[0]);
            rgb[1] = T::from_primitive(rgba[1]);
            rgb[2] = T::from_primitive(rgba[2]);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<LumaA<S>> for Rgb<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &LumaA<S>) {
            let rgb = &mut self.0;
            let gray = other.0[0];
            rgb[0] = T::from_primitive(gray);
            rgb[1] = T::from_primitive(gray);
            rgb[2] = T::from_primitive(gray);
        }
    }

    impl<S: Primitive, T: Primitive> FromColor<Luma<S>> for Rgb<T>
    where
        T: FromPrimitive<S>,
    {
        fn from_color(&mut self, other: &Luma<S>) {
            let rgb = &mut self.0;
            let gray = other.0[0];
            rgb[0] = T::from_primitive(gray);
            rgb[1] = T::from_primitive(gray);
            rgb[2] = T::from_primitive(gray);
        }
    }

    pub fn into_color<S, O>(value: &S) -> O
    where
        S: IntoColor<O>,
        O: Pixel + FromColor<S>,
    {
        value.into_color()
    }
}

#[derive(Clone, Copy)]
struct Rgbe8PixelOracle {
    c: [u8; 3],
    e: u8,
}

fn rl_marker_oracle(pix: Rgbe8PixelOracle) -> Option<usize> {
    // Exact nested body copied from the pinned HDR decoder.
    if pix.c == [1, 1, 1] {
        Some(pix.e as usize)
    } else {
        None
    }
}

fn blood_debug<T: Debug>(values: &[T]) -> String {
    format!("{values:?}")
}

fn f64_expr(x: f64) -> String {
    format!("f64.from_bits({})", x.to_bits())
}

fn f32_expr(x: f32) -> String {
    format!("f32.from_bits({})", x.to_bits())
}

fn blood_vec_f64(values: &[f64]) -> String {
    values.iter().map(|x| f64_expr(*x)).collect::<Vec<_>>().join(", ")
}


fn blood_bytes(bytes: &[u8]) -> String {
    format!("{bytes:?}")
}

fn json_slice_expr(bytes: &[u8], index: usize) -> String {
    assert!(bytes.len() <= 64);
    let mut padded = bytes.to_vec();
    padded.resize(64, 0);
    format!("MissingSliceRead {{ data: {}, len: {}, index: {index} }}", blood_bytes(&padded), bytes.len())
}

fn json_str_expr(bytes: &[u8], index: usize) -> String {
    format!("MissingStrRead {{ delegate: {} }}", json_slice_expr(bytes, index))
}

fn json_index_expr(kind: &str, var: &str) -> String {
    if kind == "MissingSliceRead" { format!("{var}.index") } else { format!("{var}.delegate.index") }
}

fn json_error_assert(call: &str, variant: &str, line: usize, column: usize) -> String {
    format!(
        "match (try {call}) {{ .Ok(_) => false, .Err(e) => json_error_line(e) == {line} && json_error_column(e) == {column} && json_err_is_{variant}(e) }}"
    )
}

fn json_variant_prefix(message: &str) -> &'static str {
    if message.starts_with("EOF while parsing a string") { "eof_string" }
    else if message.starts_with("invalid escape") { "invalid_escape" }
    else if message.starts_with("control character") { "control" }
    else { panic!("unexpected json error message: {message}") }
}

fn opt_bits(value: Option<f64>) -> String {
    value.map(|x| x.to_bits().to_string()).unwrap_or_else(|| "none".into())
}

fn print_rust_missing_impls() {
    println!("impl BaTrait_std_convert_From<u8> for i32 {{ fn from_T(move x: u8) -> i32 {{ x.to_i32() }} }}");
    for ty in ["i32", "u32", "f64"] {
    }
    println!("impl BaTrait_std_default_Default for i32 {{ fn default() -> i32 {{ 0 }} }}");
    println!("impl BaTrait_std_default_Default for i64 {{ fn default() -> i64 {{ 0 }} }}");
    println!("impl BaTrait_std_default_Default for u32 {{ fn default() -> u32 {{ 0u32 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_Zero for i32 {{ fn zero() -> i32 {{ 0 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_Zero for u32 {{ fn zero() -> u32 {{ 0u32 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_Zero for f64 {{ fn zero() -> f64 {{ 0.0 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_One for i32 {{ fn one() -> i32 {{ 1 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_One for u32 {{ fn one() -> u32 {{ 1u32 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_One for f64 {{ fn one() -> f64 {{ 1.0 }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_FromPrimitive for i32 {{ fn from_usize(move arg0: u64) -> Option<i32> {{ if arg0 <= 2147483647 {{ Option<i32>.Some(arg0.to_i32()) }} else {{ Option<i32>.None }} }} }}");
    println!("impl BaTrait_math_binomial_coefficient_num_traits_FromPrimitive for f64 {{ fn from_usize(move arg0: u64) -> Option<f64> {{ Option<f64>.Some(arg0.to_f64()) }} }}");
}

fn print_field_impls() {
    for (name, modulus) in [("FieldMod7", 7u64), ("FieldMod13", 13u64)] {
        println!("@derive(Copy)");
        println!("pub struct {name} {{ a: u64 }}");
        println!("impl BaTrait_std_marker_Copy for {name} {{");
        println!("    fn copy_value(value: Self) -> Self {{ value }}");
        println!("    fn copy_result(move value: Self) -> Self {{ value }}");
        println!("}}");
        println!("@derive(Copy)");
        println!("pub struct {name}Elements {{  }}");
        println!("impl BaTrait_std_iter_Iterator<{name}> for {name}Elements {{  }}");
        println!("impl BaTrait_math_field_Field<{name}Elements> for {name} {{");
        println!("    fn CHARACTERISTIC() -> u64 {{ {modulus} }}");
        println!("    fn ONE() -> Self {{ {name} {{ a: 1 }} }}");
        println!("    fn ZERO() -> Self {{ {name} {{ a: 0 }} }}");
        println!("    fn from_integer(move arg0: i64) -> Self {{ from_integer<{name}Elements, {name}>(arg0) }}");
        println!("    fn integer_mul(move arg0: Self, move arg1: i64) -> Self {{");
        println!("        let acc = {name} {{ a: 0 }}");
        println!("        let x = arg0");
        println!("        let n = arg1");
        println!("        if n < 0 {{");
        println!("            x = {name} {{ a: if x.a == 0 {{ 0 }} else {{ {modulus} - x.a }} }}");
        println!("            n = 0 - n");
        println!("        }}");
        println!("        while n > 0 {{");
        println!("            if (n % 2) == 1 {{ acc = {name} {{ a: (acc.a + x.a) % {modulus} }} }}");
        println!("            x = {name} {{ a: (x.a + x.a) % {modulus} }}");
        println!("            n = n / 2");
        println!("        }}");
        println!("        acc");
        println!("    }}");
        println!("}}");
        println!("impl BaTrait_std_clone_Clone for {name} {{");
        println!("    fn clone_op(arg0: Self) -> Self {{ arg0 }}");
        println!("    fn clone_from(mut dst: Self, src: Self) -> () {{ dst = src }}");
        println!("}}");
    }
}

macro_rules! missing_test_field {
    ($name:ident, $modulus:expr) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name(u64);
        impl std::ops::Neg for $name {
            type Output = Self;
            fn neg(self) -> Self { Self(if self.0 == 0 { 0 } else { $modulus - self.0 }) }
        }
        impl std::ops::Add for $name {
            type Output = Self;
            fn add(self, rhs: Self) -> Self { Self((self.0 + rhs.0) % $modulus) }
        }
        impl std::ops::Sub for $name {
            type Output = Self;
            fn sub(self, rhs: Self) -> Self { self + (-rhs) }
        }
        impl std::ops::Mul for $name {
            type Output = Self;
            fn mul(self, rhs: Self) -> Self { Self((self.0 * rhs.0) % $modulus) }
        }
        impl std::ops::Div for $name {
            type Output = Self;
            fn div(self, rhs: Self) -> Self { self * <Self as field_original::Field>::inverse(rhs) }
        }
        impl field_original::Field for $name {
            const CHARACTERISTIC: u64 = $modulus;
            const ZERO: Self = Self(0);
            const ONE: Self = Self(1);
            fn inverse(self) -> Self {
                assert_ne!(self.0, 0);
                let mut result = 1u64;
                let mut base = self.0;
                let mut power = $modulus - 2;
                while power > 0 {
                    if power % 2 == 1 { result = result * base % $modulus; }
                    base = base * base % $modulus;
                    power /= 2;
                }
                Self(result)
            }
            fn integer_mul(self, a: i64) -> Self {
                let mut acc = Self(0);
                let mut x = self;
                let mut n = a;
                if n < 0 {
                    x = -x;
                    n = -n;
                }
                while n > 0 {
                    if n % 2 == 1 { acc = acc + x; }
                    x = x + x;
                    n /= 2;
                }
                acc
            }
            type ElementsIter = std::vec::IntoIter<Self>;
            fn elements() -> Self::ElementsIter { Vec::new().into_iter() }
        }
    };
}

missing_test_field!(FieldMod7, 7);
missing_test_field!(FieldMod13, 13);

fn fenwick_data<T>(capacity: usize, updates: &[(usize, T)]) -> Vec<T>
where
    T: Copy + std::ops::AddAssign + Default,
{
    let mut data = vec![T::default(); capacity + 1];
    for &(index, value) in updates {
        let mut idx = index + 1;
        while idx < data.len() {
            data[idx] += value;
            idx += idx & (!idx + 1);
        }
    }
    data
}

fn blood_usize_vec(values: &[usize]) -> String {
    values.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
}

fn blood_typed_vec<T: std::fmt::Display>(values: &[T], suffix: &str) -> String {
    values.iter().map(|x| format!("{x}{suffix}")).collect::<Vec<_>>().join(", ")
}

fn print_rmq_case<T>(ty: &str, suffix: &str, input: &[T])
where
    T: Copy + PartialOrd + std::fmt::Debug + std::fmt::Display,
{
    let table = sparse_original::build_sparse_table(input);
    let input_b = blood_typed_vec(input, suffix);
    println!("    let st_{ty} = build_sparse_table<{ty}>([{input_b}])");
    println!("    assert st_{ty}.len() == {}", table.len());
    for (row_index, row) in table.iter().enumerate() {
        println!("    assert st_{ty}[{row_index}].len() == {}", row.len());
        println!("    assert st_{ty}[{row_index}] == [{}]", blood_usize_vec(row));
    }
    println!("    let rmq_{ty} = data_structures__range_minimum_query__RangeMinimumQuery_T__new<{ty}>([{input_b}])");
    println!("    assert rmq_{ty}.data.len() == {}", input.len());
    println!("    assert rmq_{ty}.sparse_table.len() == {}", table.len());
    let oracle = the_algorithms_rust::data_structures::RangeMinimumQuery::new(input);
    for start in 0..input.len() {
        for end in start + 1..=input.len() {
            let expected = oracle.get_range_min(start, end).unwrap();
            println!(
                "    assert match (try data_structures__range_minimum_query__RangeMinimumQuery_T__get_range_min<{ty}>(rmq_{ty}, {start}, {end})) {{ .Ok(v) => v == {expected}{suffix}, .Err(_) => false }}"
            );
        }
    }
    println!(
        "    assert match (try data_structures__range_minimum_query__RangeMinimumQuery_T__get_range_min<{ty}>(rmq_{ty}, 1, 1)) {{ .Err(e) => match e.value {{ .InvalidRange => true, _ => false }}, .Ok(_) => false }}"
    );
    println!(
        "    assert match (try data_structures__range_minimum_query__RangeMinimumQuery_T__get_range_min<{ty}>(rmq_{ty}, 0, 99)) {{ .Err(e) => match e.value {{ .IndexOutOfBound => true, _ => false }}, .Ok(_) => false }}"
    );
}

fn print_fenwick_case<T>(ty: &str, suffix: &str, capacity: usize, updates: &[(usize, T)])
where
    T: Copy
        + Default
        + std::fmt::Debug
        + std::fmt::Display
        + std::ops::Add<Output = T>
        + std::ops::AddAssign
        + std::ops::Sub<Output = T>
        + std::ops::SubAssign,
{
    let data = fenwick_data(capacity, updates);
    let mut oracle = the_algorithms_rust::data_structures::FenwickTree::with_capacity(capacity);
    for &(index, value) in updates {
        oracle.update(index, value).unwrap();
    }
    println!("    let fw_{ty} = FenwickTree<{ty}> {{ data: [{}] }}", blood_typed_vec(&data, suffix));
    for index in 0..capacity {
        let expected = oracle.prefix_query(index).unwrap();
        println!(
            "    assert match (try data_structures__fenwick_tree__FenwickTree_T__prefix_query<{ty}>(fw_{ty}, {index})) {{ .Ok(v) => v == {expected}{suffix}, .Err(_) => false }}"
        );
    }
    println!(
        "    assert match (try data_structures__fenwick_tree__FenwickTree_T__prefix_query<{ty}>(fw_{ty}, {capacity})) {{ .Err(e) => match e.value {{ .IndexOutOfBounds => true, _ => false }}, .Ok(_) => false }}"
    );
    for index in 0..capacity {
        let expected = oracle.point_query(index).unwrap();
        println!(
            "    assert match (try data_structures__fenwick_tree__FenwickTree_T__point_query<{ty}>(fw_{ty}, {index})) {{ .Ok(v) => v == {expected}{suffix}, .Err(_) => false }}"
        );
    }
    println!(
        "    assert match (try data_structures__fenwick_tree__FenwickTree_T__point_query<{ty}>(fw_{ty}, {capacity})) {{ .Err(e) => match e.value {{ .IndexOutOfBounds => true, _ => false }}, .Ok(_) => false }}"
    );
    let mut ranges = vec![(0usize, 0usize), (0, capacity - 1), (capacity / 2, capacity - 1)];
    ranges.sort();
    ranges.dedup();
    for (left, right) in ranges {
        let expected = oracle.range_query(left, right).unwrap();
        println!(
            "    assert match (try data_structures__fenwick_tree__FenwickTree_T__range_query<{ty}>(fw_{ty}, {left}, {right})) {{ .Ok(v) => v == {expected}{suffix}, .Err(_) => false }}"
        );
    }
    for (left, right) in [(1usize, 0usize), (0, capacity)] {
        println!(
            "    assert match (try data_structures__fenwick_tree__FenwickTree_T__range_query<{ty}>(fw_{ty}, {left}, {right})) {{ .Err(e) => match e.value {{ .InvalidRange => true, _ => false }}, .Ok(_) => false }}"
        );
    }
}

fn print_dinic_case<T>(ty: &str, suffix: &str, capacity: usize, edge_capacity: T)
where
    T: Clone
        + Copy
        + std::fmt::Display
        + std::ops::Add<Output = T>
        + std::ops::AddAssign
        + std::ops::Sub<Output = T>
        + std::ops::SubAssign
        + std::ops::Neg
        + Ord
        + Default,
{
    let five = T::default() + T::default();
    let _ = five;
    let mut oracle: the_algorithms_rust::graph::DinicMaxFlow<T> = the_algorithms_rust::graph::DinicMaxFlow::new(1, 3, capacity);
    oracle.add_edge(1, 2, edge_capacity);
    oracle.add_edge(2, 3, T::default());
    println!("    let flow_{ty}_{capacity} = graph__dinic_maxflow__DinicMaxFlow_T__new<{ty}>(1, 3, {capacity})");
    println!("    graph__dinic_maxflow__DinicMaxFlow_T__add_edge<{ty}>(mut flow_{ty}_{capacity}, 1, 2, {edge_capacity}{suffix})");
    println!("    graph__dinic_maxflow__DinicMaxFlow_T__add_edge<{ty}>(mut flow_{ty}_{capacity}, 2, 3, 0{suffix})");
    println!("    assert flow_{ty}_{capacity}.num_edges == {}", oracle.num_edges);
    for (edge_index, edge) in oracle.edges.iter().enumerate() {
        println!("    assert flow_{ty}_{capacity}.edges[{edge_index}].sink == {}", edge.sink);
        println!("    assert flow_{ty}_{capacity}.edges[{edge_index}].capacity == {}{suffix}", edge.capacity);
        println!("    assert flow_{ty}_{capacity}.edges[{edge_index}].flow == 0{suffix}");
    }
    for node in 1..=capacity {
        let adjacency = oracle.adj[node].iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ");
        println!("    assert flow_{ty}_{capacity}.adj[{node}] == [{adjacency}]");
    }
    let direct = &oracle.edges[0];
    println!("    let edge_{ty}_{capacity} = graph__dinic_maxflow__FlowEdge_T__new<{ty}>({}, {}{suffix})", direct.sink, direct.capacity);
    println!("    assert edge_{ty}_{capacity}.sink == {} && edge_{ty}_{capacity}.capacity == {}{suffix} && edge_{ty}_{capacity}.flow == 0{suffix}", direct.sink, direct.capacity);
}


fn blood_f64_bits(value: f64) -> String {
    if value.is_nan() {
        "f64.from_bits(0x7ff8000000000000)".to_string()
    } else if value == f64::INFINITY {
        "f64.from_bits(0x7ff0000000000000)".to_string()
    } else if value == f64::NEG_INFINITY {
        "f64.from_bits(0xfff0000000000000)".to_string()
    } else {
        format!("{value:?}f64")
    }
}

mod tournament {
    include!("tournament.rs");

    mod rand {
        pub trait RngExt {
            fn random_range(&mut self, range: std::ops::Range<usize>) -> usize;
        }
    }

    struct Draws(usize);

    impl rand::RngExt for Draws {
        fn random_range(&mut self, range: std::ops::Range<usize>) -> usize {
            assert_eq!(range, 0..5);
            let value = [4, 2, 4, 1][self.0];
            self.0 += 1;
            value
        }
    }

    impl Chromosome<Draws, u32> for i32 {
        fn mutate(&mut self, _: &mut Draws) { unreachable!() }
        fn crossover(&self, _: &Self, _: &mut Draws) -> Self { unreachable!() }
        fn fitness(&self) -> u32 { unreachable!() }
    }

    pub fn select(population: &[i32]) -> (i32, i32, usize) {
        let mut game = Tournament::<3, _>::new(Draws(0));
        let (first, second) = game.select(population);
        (*first, *second, game.rng.0)
    }
}

fn print_ordered_set_tests() {
    println!("test \"minimum excluded value via ordered set\" {{");
    for input in [&[][..], &[0, 1, 2], &[2, 0, 0, -1], &[i64::MAX, 1, 4], &[1, 0, 3, 2, 5]] {
        let expected = the_algorithms_rust::general::mex_using_set(input);
        println!("    assert mex_using_set({input:?}) == {expected}");
    }
    println!("}}");
    let population = [61, 42, 13, 24, 55];
    let (first, second, draws) = tournament::select(&population);
    println!("struct TournamentSize {{}}");
    println!("impl BaConst_usize for TournamentSize {{ fn value() -> u64 {{ 3 }} }}");
    println!("test \"tournament discards repeated indices and returns the two lowest\" {{");
    println!("    let rng = RouletteTestRng {{ spin: 0.0, draws: 0 }}");
    println!("    let game = general__genetic__Tournament_K__Rng__new<TournamentSize, RouletteTestRng>(move rng)");
    println!("    let pair = general__genetic__Tournament_K__Rng__select<TournamentSize, RouletteTestRng, u32, i32>(mut game, {population:?})");
    println!("    assert pair == ({first}i32, {second}i32)");
    println!("    assert game.rng.draws == {draws}");
    println!("}}");
}

fn print_roulette_wheel_tests() {
    println!("@derive(Copy)");
    println!("pub struct RouletteTestRng {{ spin: f64, draws: u64 }}");
    println!("@derive(Copy)");
    println!("pub struct RouletteChromosome {{ id: i32, fitness: u32 }}");
    println!("impl BaTrait_rand_RngExt for RouletteTestRng {{");
    println!("    fn random_range_usize_std__ops__Range_usize_(mut arg0: Self, move arg1: (u64, u64)) -> u64 {{");
    println!("        assert arg1 == (0u64, 5u64)");
    println!("        let values: Vec<u64> = [4, 2, 4, 1]");
    println!("        let value = values[arg0.draws]");
    println!("        arg0.draws += 1");
    println!("        value");
    println!("    }}");
    println!("    fn random_range_f64_std__ops__RangeInclusive_f64_(mut arg0: Self, move arg1: Ext_std__ops__RangeInclusive<f64>) -> f64 {{ arg0.spin }}");
    println!("}}");
    println!("impl BaTrait_std_convert_Into<f64> for u32 {{");
    println!("    fn into_T(move arg0: Self) -> f64 {{ arg0.to_f64() }}");
    println!("}}");
    println!("impl BaTrait_general_genetic_Chromosome<RouletteTestRng, u32> for RouletteChromosome {{");
    println!("    fn fitness_Rng_Eval(arg0: Self) -> u32 {{ arg0.fitness }}");
    println!("}}");
    println!("test \"missing roulette wheel select generic\" {{");
    for (case, spin, fitnesses) in [
        (0, 1.5f64, [1u32, 4, 1]),
        (1, 0.25, [2u32, 8, 1]),
        (2, 0.0, [0u32, 0, 3]),
    ] {
        let population: Vec<_> = fitnesses
            .iter()
            .enumerate()
            .map(|(id, fitness)| copied_roulette_wheel::TestChromosome {
                id: id as i32,
                fitness: *fitness,
            })
            .collect();
        let expected = copied_roulette_wheel::select(spin, &population);
        let spin_text = blood_f64_bits(spin);
        println!("    let rw{case} = RouletteWheel<RouletteTestRng> {{ rng: RouletteTestRng {{ spin: {spin_text}, draws: 0 }} }}");
        let values = population
            .iter()
            .map(|c| format!("RouletteChromosome {{ id: {}, fitness: {}u32 }}", c.id, c.fitness))
            .collect::<Vec<_>>()
            .join(", ");
        println!("    let rp{case} = general__genetic__RouletteWheel_Rng__select<RouletteTestRng, u32, RouletteChromosome>(mut rw{case}, [{values}])");
        println!("    assert rp{case}.0.id == {} && rp{case}.1.id == {}", expected.0, expected.1);
    }
    println!("}}");
}

fn print_vector_updates() {
    use the_algorithms_rust::machine_learning::perceptron;
    use the_algorithms_rust::math::gaussian_error_linear_unit;

    println!("test \"GELU updates a copy and preserves signed zero\" {{");
    let input = vec![-3.0, -1.5, -0.0, 0.0, 0.5, 1.0, 3.0];
    let expected = gaussian_error_linear_unit(&input);
    println!("    let input: Vec<f64> = [{}]", blood_vec_f64(&input));
    println!("    let result = gaussian_error_linear_unit(input)");
    println!("    assert result.len() == {}u64", expected.len());
    for (i, value) in expected.iter().enumerate() {
        println!("    assert result[{i}].to_bits() == {}", value.to_bits());
        println!("    assert input[{i}].to_bits() == {}", input[i].to_bits());
    }
    println!("}}");

    println!("test \"perceptron updates only the overlapping features\" {{");
    for (i, (data, rounds)) in [
        (vec![], 3),
        (vec![(vec![], 1.0)], 3),
        (vec![(vec![1.0, 2.0], -1.0)], 0),
        (vec![(vec![2.0, 3.0], -1.0), (vec![1.0], 1.0)], 4),
        (vec![(vec![1.0], -1.0), (vec![2.0, 3.0], 1.0)], 5),
    ].into_iter().enumerate() {
        let items = data.iter().map(|(features, label)| {
            format!("([{}], {})", blood_vec_f64(features), f64_expr(*label))
        }).collect::<Vec<_>>().join(", ");
        println!("    let points{i}: Vec<(Vec<f64>, f64)> = [{items}]");
        println!("    match perceptron(move points{i}, {rounds}, 0.25f64) {{");
        if let Some((weights, bias)) = perceptron(data, rounds, 0.25) {
            println!("        .Some(result) => {{");
            println!("            assert result.0.len() == {}u64", weights.len());
            for (j, weight) in weights.iter().enumerate() {
                println!("            assert result.0[{j}].to_bits() == {}", weight.to_bits());
            }
            println!("            assert result.1.to_bits() == {}", bias.to_bits());
            println!("        }}, .None => assert false,");
        } else {
            println!("        .None => {{}}, .Some(_) => assert false,");
        }
        println!("    }}");
    }
    println!("}}");
}

pub fn rust() {
    for value in [0u32, 3, u32::MAX] {
        let expected = linked_list_original::node_value(value);
        println!("test \"generic linked list node {value}\" {{");
        println!("    let node = data_structures__linked_list__Node_T__new<u32>(move {value}u32)");
        println!("    assert node.val == {expected}u32");
        println!("}}");
    }
    print_vector_updates();
    print_roulette_wheel_tests();
    print_ordered_set_tests();
    println!("test \"lossy UTF-8 at byte chunk boundaries\" {{");
    for text in ["", "A", "AAAAA", "AAAABAAAAB", "AAAAéAAAA", "界界", "AAAA😀A"] {
        let expected = the_algorithms_rust::ciphers::baconian_decode(text);
        println!("    assert baconian_decode({text:?}) == {expected:?}");
    }
    println!("}}");
    use the_algorithms_rust::data_structures::{FenwickTree, RangeMinimumQuery};
    use the_algorithms_rust::graph::DinicMaxFlow;
    use the_algorithms_rust::searching::kth_smallest;
    use the_algorithms_rust::sorting::{partition, quick_sort};

    print_rust_missing_impls();
    print_field_impls();

    println!("test \"missing field from_integer modular\" {{");
    for (name, type_name, values) in [
        ("FieldMod7", "FieldMod7", vec![-9i64, -1, 0, 1, 2, 8, i64::MIN + 1]),
        ("FieldMod13", "FieldMod13", vec![-9i64, -1, 0, 1, 2, 14, i64::MIN + 1]),
    ] {
        for a in values {
            let expected = if name == "FieldMod7" {
                <FieldMod7 as field_original::Field>::from_integer(a).0
            } else {
                <FieldMod13 as field_original::Field>::from_integer(a).0
            };
            println!(
                "    assert from_integer<{type_name}Elements, {type_name}>({a}).a == {expected}"
            );
        }
    }
    println!("}}");

    println!("test \"missing average sum and mean_of_two\" {{");
    for (ty, values) in [
        ("i32", vec![-4, 0, 2, 9]),
        ("u32", vec![0, 2, 9, 17]),
    ] {
        let blood = blood_debug(&values);
        let rust_sum: i64 = values.iter().map(|x| i64::from(*x)).sum();
        println!("    assert sum<{ty}>({blood}) == {rust_sum}");
    }
    let fvals = [0.0, -0.0, 1.5, f64::MAX, f64::MAX];
    println!(
        "    assert sum<f64>([{}]).to_bits() == {}",
        blood_vec_f64(&fvals),
        fvals.iter().sum::<f64>().to_bits()
    );
    for (a, b) in [(-7i32, 8i32), (i32::MIN + 1, -1), (0, 0)] {
        println!("    assert mean_of_two<i32>({a}, {b}) == {}", (a + b) / 2);
    }
    for (a, b) in [(0.0, -0.0), (1.5, 2.5), (f64::MAX, f64::MAX), (f64::MIN, f64::MAX)] {
        println!(
            "    assert mean_of_two<f64>({}, {}).to_bits() == {}",
            f64_expr(a),
            f64_expr(b),
            ((a + b) / 2.0).to_bits()
        );
    }
    println!("}}");

    println!("test \"missing quick sort partition and kth\" {{");
    let i32_cases: Vec<Vec<i32>> = vec![
        vec![],
        vec![1],
        vec![3, 1, 2],
        vec![4, 3, 2, 1],
        vec![2, 2, 1, 3, 1, 3],
        vec![i32::MIN, 0, i32::MAX, -1, 1],
    ];
    for (case, input) in i32_cases.iter().enumerate() {
        let mut rust_sorted = input.clone();
        quick_sort(&mut rust_sorted);
        let input_b = blood_debug(input);
        let expected_b = blood_debug(&rust_sorted);
        println!("    let qs{case}: [i32; {}] = {input_b}", input.len());
        println!("    quick_sort<i32>(mut qs{case})");
        for (i, expected) in rust_sorted.iter().enumerate() {
            println!("    assert qs{case}[{i}] == {expected}");
        }
        if input.len() > 1 {
            let mut direct_rust = input.clone();
            quick_kth_original::_quick_sort(&mut direct_rust, 0, input.len() - 1);
            println!("    let dqs{case}: [i32; {}] = {input_b}", input.len());
            println!("    _quick_sort<i32>(mut dqs{case}, 0, {})", input.len() - 1);
            for (i, expected) in direct_rust.iter().enumerate() {
                println!("    assert dqs{case}[{i}] == {expected}");
            }
            let mut part_rust = input.clone();
            let pivot = partition(&mut part_rust, 0, input.len() - 1);
            println!("    let part{case}: [i32; {}] = {input_b}", input.len());
            println!("    assert partition_4<i32>(mut part{case}, 0, {}) == {pivot}", input.len() - 1);
            for (i, expected) in part_rust.iter().enumerate() {
                println!("    assert part{case}[{i}] == {expected}");
            }
        }
        if !input.is_empty() {
            for k in [1, input.len()].into_iter().collect::<std::collections::BTreeSet<_>>() {
                let mut oracle = input.clone();
                let expected = kth_smallest(&mut oracle, k);
                println!("    let kth{case}_{k}: [i32; {}] = {input_b}", input.len());
                match expected {
                    Some(value) => println!("    assert match kth_smallest<i32>(mut kth{case}_{k}, {k}) {{ .Some(v) => v == {value}, .None => false }}"),
                    None => println!("    assert match kth_smallest<i32>(mut kth{case}_{k}, {k}) {{ .Some(_) => false, .None => true }}"),
                }
                println!("    let kthp{case}_{k}: [i32; {}] = {input_b}", input.len());
                let mut direct_oracle = input.clone();
                let direct_expected = quick_kth_original::_kth_smallest(&mut direct_oracle, k, 0, input.len() - 1);
                println!(
                    "    assert _kth_smallest<i32>(mut kthp{case}_{k}, {k}, 0, {}) == {}",
                    input.len() - 1,
                    direct_expected
                );
            }
        } else {
            println!("    assert match kth_smallest<i32>(mut qs{case}, 1) {{ .Some(_) => false, .None => true }}");
        }
    }
    let u32_input = vec![9u32, 0, 4, 4, u32::MAX, 1];
    let mut u32_sorted = u32_input.clone();
    quick_sort(&mut u32_sorted);
    println!("    let qsu: [u32; {}] = {}", u32_input.len(), blood_debug(&u32_input));
    println!("    quick_sort<u32>(mut qsu)");
    for (i, expected) in u32_sorted.iter().enumerate() {
        println!("    assert qsu[{i}] == {expected}u32");
    }
    let mut u32_direct = u32_input.clone();
    quick_kth_original::_quick_sort(&mut u32_direct, 0, u32_input.len() - 1);
    println!("    let dqsu: [u32; {}] = {}", u32_input.len(), blood_debug(&u32_input));
    println!("    _quick_sort<u32>(mut dqsu, 0, {})", u32_input.len() - 1);
    for (i, expected) in u32_direct.iter().enumerate() {
        println!("    assert dqsu[{i}] == {expected}u32");
    }
    println!("}}");

    println!("test \"missing range minimum query\" {{");
    print_rmq_case("i32", "", &[5i32, 1, 7, -2, 3, 3, 0]);
    print_rmq_case("u32", "u32", &[5u32, 1, 7, 2, 3, 3, 0]);
    println!("}}");

    println!("test \"missing generic abs\" {{");
    for value in [0i32, -1, 17, i32::MIN + 1] {
        println!("    assert abs<i32>({value}) == {}", the_algorithms_rust::math::abs(value));
    }
    for value in [0.0f64, -0.0, -2.5, 9.25] {
        println!("    assert abs<f64>({}).to_bits() == {}", f64_expr(value), the_algorithms_rust::math::abs(value).to_bits());
    }
    println!("}}");

    println!("test \"missing z algorithm generics\" {{");
    fn print_vec_usize(name: &str, values: &[usize]) {
        println!("    assert {name}.len() == {}", values.len());
        for (i, value) in values.iter().enumerate() {
            println!("    assert {name}[{i}] == {value}");
        }
    }
    for (case, input, pattern) in [
        (0usize, b"abcabcabc".as_slice(), b"abc".as_slice()),
        (1, b"aaaa".as_slice(), b"aa".as_slice()),
        (2, b"abc".as_slice(), b"z".as_slice()),
    ] {
        let z = z_original::z_array(input);
        let matches = z_original::match_pattern(input, pattern);
        let input_b = blood_bytes(input);
        let pattern_b = blood_bytes(pattern);
        println!("    let zv{case} = z_array<u8>({input_b})");
        print_vec_usize(&format!("zv{case}"), &z);
        println!("    let zm{case} = match_pattern<u8>({input_b}, {pattern_b})");
        print_vec_usize(&format!("zm{case}"), &matches);
        println!("    let zw{case} = match_with_z_array<u8>({input_b}, {pattern_b}, 0, false)");
        print_vec_usize(&format!("zw{case}"), &z_original::match_with_z_array(input, pattern, 0, false));
        println!("    let zf{case} = match_with_z_array<u8>({input_b}, {pattern_b}, 0, true)");
        print_vec_usize(&format!("zf{case}"), &matches);
        println!("    assert calculate_z_value<u8>({input_b}, {pattern_b}, 1, 0) == {}", z_original::calculate_z_value(input, pattern, 1, 0));
    }
    let input16 = [1u16, 2, 1, 2, 1];
    let pattern16 = [1u16, 2];
    let z16 = z_original::z_array(&input16);
    println!("    let zv16 = z_array<u16>({input16:?})");
    print_vec_usize("zv16", &z16);
    println!("    assert calculate_z_value<u16>({input16:?}, {pattern16:?}, 1, 0) == {}", z_original::calculate_z_value(&input16, &pattern16, 1, 0));
    println!("}}");

    println!("test \"missing fenwick prefix query\" {{");
    print_fenwick_case("i32", "", 5, &[(0usize, 3i32), (1, -2), (2, 7), (4, 5)]);
    print_fenwick_case("u32", "u32", 5, &[(0usize, 3u32), (1, 2), (2, 7), (4, 11)]);
    println!("}}");

    println!("test \"missing dinic edge insertion\" {{");
    print_dinic_case("i32", "", 3, 0i32);
    print_dinic_case("i32", "", 4, i32::MAX);
    print_dinic_case("i64", "i64", 3, 0i64);
    print_dinic_case("i64", "i64", 4, i64::MAX);
    println!("}}");

    println!("test \"missing mean direct generic\" {{");
    println!("    assert match mean<i32>([]) {{ .Some(_) => false, .None => true }}");
    for values in [
        vec![2023.1112f64],
        vec![0.0, 1.0, 2.0, 3.0, 4.0],
        vec![-7.0, 4.0, 53.0, 2.0, 1.0, -9.0, 0.0, 2.0, 3.0, -6.0],
    ] {
        let oracle = the_algorithms_rust::math::mean(values.clone()).unwrap();
        let rendered = values.iter().map(|x| f64_expr(*x)).collect::<Vec<_>>().join(", ");
        println!("    assert match mean<f64>([{rendered}]) {{ .Some(v) => v.to_bits() == {}, .None => false }}", oracle.to_bits());
    }
    println!("    assert match mean<f64>([]) {{ .Some(_) => false, .None => true }}");
    println!("    assert match mean<i32>([1, 2]) {{ .Some(v) => v == 1, .None => false }}");
    println!("}}");
    rust_stdmethod_bodies();
    rust_deque_sort_bodies();
    rust_private_order_bodies();
    rust_batch86_bodies();
}

pub fn rust_stdmethod_bodies() {
    use the_algorithms_rust::ciphers::another_rot13 as another_rot13_real;
    use the_algorithms_rust::conversions::{convert_pressure as cp_real, convert_weight as cw_real, PressureUnit, WeightUnit};
    use the_algorithms_rust::graph::solve_two_satisfiability as ts_real;
    use the_algorithms_rust::math::LinearSieve;

    println!("test \"stdmethods another_rot13\" {{");
    for text in ["", "ABCzyx", "The quick brown fox jumps over the lazy dog", "hello123WORLD!", "héllo wörld 99"] {
        println!("    assert another_rot13({text:?}) == {:?}", another_rot13_real(text));
    }
    println!("}}");

    println!("test \"stdmethods graph colorings\" {{");
    let gc_cases: Vec<(Vec<Vec<bool>>, usize)> = vec![
        (
            vec![
                vec![false, true, true, true],
                vec![true, false, true, false],
                vec![true, true, false, true],
                vec![true, false, true, false],
            ],
            3usize,
        ),
        (
            vec![
                vec![false, true, false, false],
                vec![true, false, true, false],
                vec![false, true, false, true],
                vec![false, false, true, false],
            ],
            2usize,
        ),
        (vec![vec![false]], 1usize),
    ];
    for (case, entry) in gc_cases.iter().enumerate() {
        let matrix = &entry.0;
        let num_colors = entry.1;
        let golden = gc_original::generate_colorings(matrix.clone(), num_colors);
        let mb = blood_debug_matrix(matrix);
        println!("    let gm{case}: Vec<Vec<bool>> = {mb}");
        match golden {
            Ok(Some(solutions)) => {
                let sb = blood_debug_nested(&solutions);
                println!("    assert match (try generate_colorings(gm{case}, {num_colors})) {{ .Ok(s) => match s {{ .Some(v) => v == {sb}, .None => false }}, .Err(_) => false }}");
                println!("    let gm{case}b: Vec<Vec<bool>> = {mb}");
                println!("    let gc{case} = try backtracking__graph_coloring__GraphColoring_new(gm{case}b)");
                println!("    assert match gc{case} {{ .Ok(g) => match backtracking__graph_coloring__GraphColoring_find_solutions(mut g, {num_colors}) {{ .Some(v) => v == {sb}, .None => false }}, .Err(_) => false }}");
            }
            Ok(None) => {
                println!("    assert match (try generate_colorings(gm{case}, {num_colors})) {{ .Ok(s) => match s {{ .Some(_) => false, .None => true }}, .Err(_) => false }}");
            }
            Err(e) => {
                let variant = format!("{e:?}").replace("EmptyAdjacencyMatrix", ".EmptyAdjacencyMatrix").replace("ImproperAdjacencyMatrix", ".ImproperAdjacencyMatrix");
                println!("    assert match (try generate_colorings(gm{case}, {num_colors})) {{ .Ok(_) => false, .Err(e) => match e.value {{ {variant} => true, _ => false }} }}");
            }
        }
    }
    for (case, matrix) in [
        Vec::<Vec<bool>>::new(),
        vec![vec![false, true], vec![true]],
    ]
    .into_iter()
    .enumerate()
    {
        let golden = gc_original::generate_colorings(matrix.clone(), 3);
        let mb = blood_debug_matrix(&matrix);
        println!("    let ge{case}: Vec<Vec<bool>> = {mb}");
        if let Err(e) = golden {
            let variant = if matches!(e, gc_original::GraphColoringError::EmptyAdjacencyMatrix) { ".EmptyAdjacencyMatrix" } else { ".ImproperAdjacencyMatrix" };
            println!("    assert match (try generate_colorings(ge{case}, 3)) {{ .Ok(_) => false, .Err(e) => match e.value {{ {variant} => true, _ => false }} }}");
        }
    }
    println!("}}");

    println!("test \"stdmethods hill cipher encrypt decrypt\" {{");
    for (case, (key, texts)) in [
        (vec![vec![1i32, 2], vec![3, 5]], vec!["ABC", "HELLO", "A", "ABC123xyz", "", "HELLO WORLD!"]),
        (vec![vec![1i32, 2, 3], vec![0, 1, 4], vec![0, 0, 1]], vec!["HELLO", "ABC", "TEST99"]),
    ]
    .into_iter()
    .enumerate()
    {
        let cipher = crate::hill_extract::HillCipher::new(key.clone()).unwrap();
        let n = key.len();
        println!("    let hk{case}: Vec<Vec<i32>> = {key:?}");
        println!("    let hc{case} = HillCipher {{ encrypt_key: hk{case}, break_key: {n} }}");
        for (ti, text) in texts.iter().enumerate() {
            let enc = cipher.encrypt(text);
            let dec = cipher.decrypt(&enc);
            let proc_g = cipher.process_text(text);
            println!("    assert ciphers__hill_cipher__HillCipher_process_text(hc{case}, {text:?}) == {proc_g:?}");
            println!("    assert ciphers__hill_cipher__HillCipher_encrypt(hc{case}, {text:?}) == {enc:?}");
            println!("    assert ciphers__hill_cipher__HillCipher_decrypt(hc{case}, {enc:?}) == {dec:?}");
            let _ = ti;
        }
    }
    println!("}}");

    let p_units = [
        (PressureUnit::Pascal, "PressureUnit.Pascal", "p_pa"),
        (PressureUnit::Kilopascal, "PressureUnit.Kilopascal", "p_kpa"),
        (PressureUnit::Bar, "PressureUnit.Bar", "p_bar"),
        (PressureUnit::Atmosphere, "PressureUnit.Atmosphere", "p_atm"),
        (PressureUnit::Psi, "PressureUnit.Psi", "p_psi"),
    ];
    let p_values = [0.0f64, -0.0, 1.0, -273.15, 1e6, f64::MAX / 1e10, 1e-300];
    for (value, vi) in p_values.iter().zip(0..) {
        println!("test \"stdmethods pressure bit exact v{vi}\" {{");
        for (fi, (funit, fblood, _)) in p_units.iter().enumerate() {
            for (ti, (tunit, tblood, _)) in p_units.iter().enumerate() {
                if fi == 4 && ti == 4 { continue; }
                if let Ok(expected) = cp_real(*value, *funit, *tunit) {
                    println!("    let pv{vi}_{fi}_{ti}: f64 = {}", f64_expr(*value));
                    println!("    let pr{vi}_{fi}_{ti} = try convert_pressure(pv{vi}_{fi}_{ti}, {fblood}, {tblood})");
                    println!("    assert match pr{vi}_{fi}_{ti} {{ .Ok(v) => v.to_bits() == {}, .Err(_) => false }}", expected.to_bits());
                }
            }
        }
        println!("}}");
    }

    let w_units = [
        (WeightUnit::Kilogram, "WeightUnit.Kilogram"),
        (WeightUnit::Gram, "WeightUnit.Gram"),
        (WeightUnit::Pound, "WeightUnit.Pound"),
        (WeightUnit::Ounce, "WeightUnit.Ounce"),
        (WeightUnit::MetricTon, "WeightUnit.MetricTon"),
    ];
    let w_values = [0.0f64, 1.0, -5.5, 1e3, f64::MAX / 1e12, 1e-300];
    for (value, vi) in w_values.iter().zip(0..) {
        println!("test \"stdmethods weight bit exact v{vi}\" {{");
        for (fi, (funit, fblood)) in w_units.iter().enumerate() {
            for (ti, (tunit, tblood)) in w_units.iter().enumerate() {
                if fi == 4 && ti == 4 { continue; }
                if let Ok(expected) = cw_real(*value, *funit, *tunit) {
                    println!("    let wv{vi}_{fi}_{ti}: f64 = {}", f64_expr(*value));
                    println!("    let wr{vi}_{fi}_{ti} = try convert_weight(wv{vi}_{fi}_{ti}, {fblood}, {tblood})");
                    println!("    assert match wr{vi}_{fi}_{ti} {{ .Ok(v) => v.to_bits() == {}, .Err(_) => false }}", expected.to_bits());
                }
            }
        }
        println!("}}");
    }

    println!("test \"stdmethods linear sieve prepare\" {{");
    for (case, max_number) in [1usize, 2, 10, 30, 100].into_iter().enumerate() {
        let mut oracle = LinearSieve::new();
        let outcome = oracle.prepare(max_number);
        println!("    let ls{case} = math__linear_sieve__LinearSieve_new()");
        match outcome {
            Ok(()) => {
                println!("    let lr{case} = try math__linear_sieve__LinearSieve_prepare(mut ls{case}, {max_number})");
                println!("    assert lr{case}.is_ok()");
                println!("    assert ls{case}.primes == {:?}", oracle.primes);
                println!("    assert ls{case}.minimum_prime_factor == {:?}", oracle.minimum_prime_factor);
                let mut oracle2 = oracle;
                let second = oracle2.prepare(max_number + 1);
                println!("    let lsx{case} = math__linear_sieve__LinearSieve_new()");
                println!("    let lrx{case} = try math__linear_sieve__LinearSieve_prepare(mut lsx{case}, {max_number})");
                println!("    assert lrx{case}.is_ok()");
                assert!(second.is_err());
                println!("    assert match (try math__linear_sieve__LinearSieve_prepare(mut lsx{case}, {})) {{ .Ok(_) => false, .Err(e) => e.value == {:?} }}", max_number + 1, second.unwrap_err());
            }
            Err(text) => {
                println!("    assert match (try math__linear_sieve__LinearSieve_prepare(mut ls{case}, {max_number})) {{ .Ok(_) => false, .Err(e) => e.value == {text:?} }}");
            }
        }
    }
    println!("}}");

    println!("test \"stdmethods trifid prepare\" {{");
    for (case, (message, alphabet)) in [
        ("HELLO", "ABCDEFGHIJKLMNOPQRSTUVWXYZ+"),
        ("hello world", "abcdefghij klmnopqrstuvwxyz+"),
        ("", "ABCDEFGHIJKLMNOPQRSTUVWXYZ+"),
        ("HELLO", "SHORT"),
        ("HELLO?", "ABCDEFGHIJKLMNOPQRSTUVWXYZ+"),
        ("XYZ", "ABCDEFGHIJKLMNOPQRSTUVWXYZAB"),
    ]
    .into_iter()
    .enumerate()
    {
        let golden = trifid_original::prepare(message, alphabet);
        match golden {
            Ok((msg, alpha, c2n, n2c)) => {
                println!("    assert match (try prepare({message:?}, {alphabet:?})) {{ .Ok(t) => t.0 == {msg:?} && t.1 == {alpha:?} && t.2.len() == {}u64 && t.3.len() == {}u64, .Err(_) => false }}", c2n.len(), n2c.len());
            }
            Err(text) => {
                println!("    assert match (try prepare({message:?}, {alphabet:?})) {{ .Ok(_) => false, .Err(e) => e.value == {text:?} }}");
            }
        }
    }
    println!("}}");

    println!("test \"stdmethods two satisfiability\" {{");
    for (case, (expression, num_variables)) in [
        (vec![(1i64, 2i64), (-1, 2), (1, -2)], 2usize),
        (vec![(1i64, 1i64), (-1, -1)], 1usize),
        (vec![(1i64, 2i64), (-1, 2), (-2, 3), (1, 3)], 3usize),
        (vec![], 1usize),
    ]
    .into_iter()
    .enumerate()
    {
        let golden = ts_real(&expression, num_variables);
        let eb = format!("{expression:?}");
        println!("    let ts{case}: [(i64, i64); {}] = {eb}", expression.len());
        match golden {
            Ok(solution) => {
                println!("    assert match (try solve_two_satisfiability(ts{case}, {num_variables})) {{ .Ok(v) => v == {solution:?}, .Err(_) => false }}");
            }
            Err(code) => {
                println!("    assert match (try solve_two_satisfiability(ts{case}, {num_variables})) {{ .Ok(_) => false, .Err(e) => e.value == {code} }}");
            }
        }
    }
    println!("}}");
}

fn blood_debug_matrix(matrix: &[Vec<bool>]) -> String {
    format!("{matrix:?}")
}

fn blood_debug_nested(values: &[Vec<usize>]) -> String {
    format!("{values:?}")
}



mod copied_roulette_wheel {
    use std::ops::RangeInclusive;

    pub trait CopiedRngExt {
        fn random_range(&mut self, range: RangeInclusive<f64>) -> f64;
    }

    #[derive(Clone, Copy)]
    pub struct FixedRng {
        pub spin: f64,
    }

    impl CopiedRngExt for FixedRng {
        fn random_range(&mut self, _range: RangeInclusive<f64>) -> f64 {
            self.spin
        }
    }

    pub trait Chromosome<Rng: CopiedRngExt, Eval> {
        /// Mutates this Chromosome, changing its genes
        fn mutate(&mut self, rng: &mut Rng);

        /// Mixes this chromosome with another one
        fn crossover(&self, other: &Self, rng: &mut Rng) -> Self;

        /// How well this chromosome fits the problem we're trying to solve
        /// **The smaller the better it fits** (we could use abs(... - expected_value) for instance
        fn fitness(&self) -> Eval;
    }

    pub trait SelectionStrategy<Rng: CopiedRngExt> {
        fn new(rng: Rng) -> Self;

        /// Selects a portion of the population for reproduction
        /// Could be totally random ones or the ones that fit best, etc.
        /// This assumes the population is sorted by how it fits the solution (the first the better)
        fn select<'a, Eval: Into<f64>, C: Chromosome<Rng, Eval>>(
            &mut self,
            population: &'a [C],
        ) -> (&'a C, &'a C);
    }

    /// A roulette wheel selection strategy
    /// https://en.wikipedia.org/wiki/Fitness_proportionate_selection
    #[allow(dead_code)]
    pub struct RouletteWheel<Rng: CopiedRngExt> {
        rng: Rng,
    }
    impl<Rng: CopiedRngExt> SelectionStrategy<Rng> for RouletteWheel<Rng> {
        fn new(rng: Rng) -> Self {
            Self { rng }
        }

        fn select<'a, Eval: Into<f64>, C: Chromosome<Rng, Eval>>(
            &mut self,
            population: &'a [C],
        ) -> (&'a C, &'a C) {
            // We will assign a probability for every item in the population, based on its proportion towards the sum of all fitness
            // This would work well for an increasing fitness function, but not in our case of a fitness function for which "lower is better"
            // We thus need to take the reciprocal
            let mut parents = Vec::with_capacity(2);
            let fitnesses: Vec<f64> = population
                .iter()
                .filter_map(|individual| {
                    let fitness = individual.fitness().into();
                    if individual.fitness().into() == 0.0 {
                        parents.push(individual);
                        None
                    } else {
                        Some(1.0 / fitness)
                    }
                })
                .collect();
            if parents.len() == 2 {
                return (parents[0], parents[1]);
            }
            let sum: f64 = fitnesses.iter().sum();
            let mut spin = self.rng.random_range(0.0..=sum);
            for individual in population {
                let fitness: f64 = individual.fitness().into();
                if spin <= fitness {
                    parents.push(individual);
                    if parents.len() == 2 {
                        return (parents[0], parents[1]);
                    }
                } else {
                    spin -= fitness;
                }
            }
            panic!("Could not select parents");
        }
    }

    #[derive(Clone, Copy)]
    pub struct TestChromosome {
        pub id: i32,
        pub fitness: u32,
    }

    impl Chromosome<FixedRng, u32> for TestChromosome {
        fn mutate(&mut self, _rng: &mut FixedRng) {}
        fn crossover(&self, _other: &Self, _rng: &mut FixedRng) -> Self {
            *self
        }
        fn fitness(&self) -> u32 {
            self.fitness
        }
    }

    pub fn select(
        spin: f64,
        population: &[TestChromosome],
    ) -> (i32, i32) {
        let mut wheel = RouletteWheel::new(FixedRng { spin });
        let (left, right) = wheel.select(population);
        (left.id, right.id)
    }
}

fn print_pair_all(item: &str) {
    println!("    fn all_G(mut it: Self, predicate: (move {item}) -> bool) -> bool {{");
    println!("        while it.at < 2 {{");
    println!("            let value = it.values[it.at]");
    println!("            it.at += 1");
    println!("            if !predicate(move value) {{ return false }}");
    println!("        }}");
    println!("        true");
    println!("    }}");
}

fn print_itertools_trait_operation_tests() {
    println!("impl BaTrait_adaptors_coalesce_DedupPredicate<i32> for DedupEq {{");
    println!("    fn dedup_pair_T(mut arg0: Self, arg1: i32, arg2: i32) -> bool {{");
    println!("        adaptors__coalesce__DedupEq_dedup_pair<i32>(mut arg0, arg1, arg2)");
    println!("    }}");
    println!("}}");
    println!("impl BaTrait_std_convert_Into<i64> for i32 {{");
    println!("    fn into_T(move arg0: Self) -> i64 {{ arg0.to_i64() }}");
    println!("}}");

    println!("test \"missing itertools coalesce pair generic\" {{");
    for (case, a, b) in [(0, 7i32, 7), (1, 7, 9), (2, -3, -3), (3, -3, 3)] {
        let expected = copied_itertools_trait_ops::coalesce(a, b);
        println!("    let cp{case} = adaptors__coalesce__DedupPred2CoalescePred_DP__coalesce_pair<DedupEq, i32>(mut DedupPred2CoalescePred<DedupEq> {{ field0: DedupEq {{  }} }}, move {a}, move {b})");
        match expected {
            Ok(value) => println!("    assert match cp{case} {{ .Ok(v) => v == {value}, .Err(_) => false }}"),
            Err((x, y)) => println!("    assert match cp{case} {{ .Ok(_) => false, .Err(v) => v.0 == {x} && v.1 == {y} }}"),
        }
    }
    for (case, count, a, b) in [(4, 2usize, 7i32, 7), (5, 3, 7, 9)] {
        let expected = copied_itertools_trait_ops::coalesce_count(count, a, b);
        println!("    let cp{case} = adaptors__coalesce__DedupPredWithCount2CoalescePred_DP__coalesce_pair<DedupEq, i32>(mut DedupPredWithCount2CoalescePred<DedupEq> {{ field0: DedupEq {{  }} }}, move ({count}u64, {a}), move {b})");
        match expected {
            Ok((c, value)) => println!("    assert match cp{case} {{ .Ok(v) => v.0 == {c}u64 && v.1 == {value}, .Err(_) => false }}"),
            Err(((c0, x), (c1, y))) => println!("    assert match cp{case} {{ .Ok(_) => false, .Err(v) => v.0.0 == {c0}u64 && v.0.1 == {x} && v.1.0 == {c1}u64 && v.1.1 == {y} }}"),
        }
    }
    println!("}}");

    println!("test \"missing itertools map into call generic\" {{");
    for (case, value) in [(0, 0i32), (1, -7), (2, i32::MAX)] {
        let expected: i64 = copied_itertools_trait_ops::map_into(value);
        println!("    assert adaptors__map__MapSpecialCaseFnInto_U__call<i32, i64>(mut MapSpecialCaseFnInto<i64> {{ field0: () }}, move {value}) == {expected}");
    }
    println!("}}");

    println!("test \"missing itertools either into side generic\" {{");
    for (case, variant, blood) in [
        (0, itertools::EitherOrBoth::<i64, i32>::Left(11), "EitherOrBoth<i64, i32>.Left { field0: 11 }"),
        (1, itertools::EitherOrBoth::<i64, i32>::Right(12), "EitherOrBoth<i64, i32>.Right { field0: 12 }"),
        (2, itertools::EitherOrBoth::<i64, i32>::Both(13, 14), "EitherOrBoth<i64, i32>.Both { field0: 13, field1: 14 }"),
    ] {
        let expected = variant.into_left();
        println!("    assert either_or_both__EitherOrBoth_A__B__into_left<i64, i32>(move {blood}) == {expected}");
    }
    for (case, variant, blood) in [
        (3, itertools::EitherOrBoth::<i32, i64>::Left(15), "EitherOrBoth<i32, i64>.Left { field0: 15 }"),
        (4, itertools::EitherOrBoth::<i32, i64>::Right(16), "EitherOrBoth<i32, i64>.Right { field0: 16 }"),
        (5, itertools::EitherOrBoth::<i32, i64>::Both(17, 18), "EitherOrBoth<i32, i64>.Both { field0: 17, field1: 18 }"),
    ] {
        let expected = variant.into_right();
        println!("    assert either_or_both__EitherOrBoth_A__B__into_right<i32, i64>(move {blood}) == {expected}");
    }
    println!("}}");

    println!("@derive(Copy)");
    println!("pub struct TuplePairIter {{ values: [(i32, i32); 2], at: u64 }}");
    println!("impl BaTrait_Itertools<(i32, i32)> for TuplePairIter {{  }}");
    println!("impl BaTrait_std_iter_Iterator<(i32, i32)> for TuplePairIter {{");
    print_pair_all("(i32, i32)");
    println!("    fn item_eq(a: (i32, i32), b: (i32, i32)) -> bool {{ a.0 == b.0 && a.1 == b.1 }}");
    println!("    fn item_ne(a: (i32, i32), b: (i32, i32)) -> bool {{ a.0 != b.0 || a.1 != b.1 }}");
    println!("    fn count(move arg0: Self) -> u64 {{ assert false }}");
    println!("    fn last(move arg0: Self) -> Option<(i32, i32)> {{ assert false }}");
    println!("    fn item_clone(arg0: (i32, i32)) -> (i32, i32) {{ arg0 }}");
    println!("    fn item_cmp(arg0: (i32, i32), arg1: (i32, i32)) -> Ext_std__cmp__Ordering {{ if arg0.0 < arg1.0 || (arg0.0 == arg1.0 && arg0.1 < arg1.1) {{ Ext_std__cmp__Ordering.Less }} else if arg0.0 > arg1.0 || (arg0.0 == arg1.0 && arg0.1 > arg1.1) {{ Ext_std__cmp__Ordering.Greater }} else {{ Ext_std__cmp__Ordering.Equal }} }}");
    println!("    fn item_lt(arg0: (i32, i32), arg1: (i32, i32)) -> bool {{ arg0.0 < arg1.0 || (arg0.0 == arg1.0 && arg0.1 < arg1.1) }}");
    println!("    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<(i32, i32)> {{ assert false }}");
    println!("    fn next(mut arg0: Self) -> Option<(i32, i32)> {{");
    println!("        if arg0.at >= 2 {{ Option<(i32, i32)>.None }} else {{ let i = arg0.at\n        arg0.at += 1\n        Option<(i32, i32)>.Some(arg0.values[i]) }}");
    println!("    }}");
    println!("    fn nth(mut arg0: Self, move arg1: u64) -> Option<(i32, i32)> {{ assert false }}");
    println!("    fn size_hint(arg0: Self) -> (u64, Option<u64>) {{ assert false }}");
    println!("}}");
    println!("impl BaTrait_unziptuple_MultiUnzip<(Vec<i32>, Vec<i32>)> for TuplePairIter {{");
    println!("    fn multiunzip_FromI(move arg0: Self) -> (Vec<i32>, Vec<i32>) {{");
    println!("        if arg0.at == 0 {{ ([arg0.values[0].0, arg0.values[1].0], [arg0.values[0].1, arg0.values[1].1]) }} else if arg0.at == 1 {{ ([arg0.values[1].0], [arg0.values[1].1]) }} else {{ ([], []) }}");
    println!("    }}");
    println!("}}");
    println!("test \"missing itertools multiunzip generic\" {{");
    use itertools::Itertools as _;
    for (case, pairs) in [
        (0, vec![(1i32, 20i32), (3, 40)]),
        (1, vec![(-5i32, 6i32), (7, -8)]),
    ] {
        let expected: (Vec<i32>, Vec<i32>) = pairs.clone().into_iter().multiunzip();
        println!("    let mz{case} = TuplePairIter {{ values: {:?}, at: 0 }}", pairs.as_slice());
        println!("    let mzout{case} = multiunzip_2<(i32, i32), TuplePairIter, (Vec<i32>, Vec<i32>)>(move mz{case})");
        println!("    assert mzout{case}.0.len() == {} && mzout{case}.1.len() == {}", expected.0.len(), expected.1.len());
        for (index, value) in expected.0.iter().enumerate() {
            println!("    assert mzout{case}.0[{index}] == {value}");
        }
        for (index, value) in expected.1.iter().enumerate() {
            println!("    assert mzout{case}.1[{index}] == {value}");
        }
    }
    println!("}}");
}

pub fn itertools() {
    print_itertools_trait_operation_tests();
    use itertools::Itertools as _;
    let values = [(1i32, 20i32), (3, 40)];
    for (start, wanted) in [(0, 1), (0, 3), (0, 5), (1, 1), (2, 3)] {
        let mut calls = 0;
        let result = values.into_iter().skip(start).find_or_first(|item| {
            calls += 1;
            item.0 == wanted
        });
        let expected = match result {
            Some(pair) => format!("Option<(i32, i32)>.Some({pair:?})"),
            None => "Option<(i32, i32)>.None".into(),
        };
        println!(r#"test "find_or_first from {start} looking for {wanted}" {{
    let calls = 0u64
    let result = find_or_first<(i32, i32), TuplePairIter>(
        TuplePairIter {{ values: {values:?}, at: {start} }},
        {{ (item: (i32, i32)) -> bool => calls += 1; item.0 == {wanted} }})
    assert result == {expected}
    assert calls == {calls}
}}"#);
    }
    use crate::typed_external::merge_original::{MergeLte, OrderingOrBool};
    println!("test \"missing merge lte ordering\" {{");
    for (case, (left, right)) in [(-3i32, -3i32), (-4, 7), (9, -2), (i32::MIN, i32::MAX)].into_iter().enumerate() {
        let mut oracle = MergeLte;
        let (either, result) = oracle.merge(left, right);
        let variant = match either.unwrap() {
            either::Either::Left(value) => format!("match e {{ .Left(v) => v == {value}, _ => false }}"),
            either::Either::Right(value) => format!("match e {{ .Right(v) => v == {value}, _ => false }}"),
        };
        println!("    let r_i32_{case} = merge_join__MergeLte_merge<i32>(mut MergeLte {{  }}, {left}, {right})");
        println!("    assert r_i32_{case}.1 == {result}");
        println!("    assert match r_i32_{case}.0 {{ .Some(e) => {variant}, .None => false }}");
    }
    for (case, (left, right)) in [(3u32, 3u32), (4, 7), (9, 2), (u32::MAX, 0)].into_iter().enumerate() {
        let mut oracle = MergeLte;
        let (either, result) = oracle.merge(left, right);
        let variant = match either.unwrap() {
            either::Either::Left(value) => format!("match e {{ .Left(v) => v == {value}u32, _ => false }}"),
            either::Either::Right(value) => format!("match e {{ .Right(v) => v == {value}u32, _ => false }}"),
        };
        println!("    let r_u32_{case} = merge_join__MergeLte_merge<u32>(mut MergeLte {{  }}, {left}u32, {right}u32)");
        println!("    assert r_u32_{case}.1 == {result}u32");
        println!("    assert match r_u32_{case}.0 {{ .Some(e) => {variant}, .None => false }}");
    }
    println!("}}");

    #[derive(Clone, Debug)]
    struct TwoIter(u32);
    impl Iterator for TwoIter {
        type Item = u32;
        fn next(&mut self) -> Option<Self::Item> { None }
    }
    println!("@derive(Copy)");
    println!("pub struct TwoIter {{ field0: u32 }}");
    println!("impl BaTrait_std_clone_Clone for TwoIter {{ fn clone_op(arg0: Self) -> Self {{ arg0 }} }}");
    println!("test \"missing multi product iterator new\" {{");
    for value in [0u32, 7, u32::MAX] {
        let oracle = multi_product_original::MultiProductIter::new(TwoIter(value));
        println!("    let mp{value} = adaptors__multi_product__MultiProductIter_I__new<TwoIter>(TwoIter {{ field0: {value}u32 }})");
        println!("    assert mp{value}.iter.field0 == {}u32 && mp{value}.iter_orig.field0 == {}u32", oracle.iter.0, oracle.iter_orig.0);
    }
    println!("}}");

    println!("test \"missing intersperse element generate\" {{");
    for (case, value) in [(0usize, 0u32), (1, 77), (2, u32::MAX)] {
        let mut oracle = intersperse_original::IntersperseElementSimple(value);
        let expected = intersperse_original::IntersperseElement::generate(&mut oracle);
        println!("    assert intersperse__IntersperseElementSimple_Item__generate<u32>(mut IntersperseElementSimple<u32> {{ field0: {value}u32 }}) == {expected}u32");
    }
    for value in [0u16, 42, u16::MAX] {
        let mut oracle = intersperse_original::IntersperseElementSimple(value);
        let expected = intersperse_original::IntersperseElement::generate(&mut oracle);
        println!("    assert intersperse__IntersperseElementSimple_Item__generate<u16>(mut IntersperseElementSimple<u16> {{ field0: {value}u16 }}) == {expected}u16");
    }
    println!("}}");

    println!("test \"missing minmax into option\" {{");
    fn print_minmax<T: Copy + Debug + std::fmt::Display>(name: &str, result: itertools::MinMaxResult<T>, suffix: &str)
    where
        Option<(T, T)>: Debug,
    {
        let expected = result.into_option();
        match expected {
            None => println!("    assert match minmax__MinMaxResult_T__into_option({name}) {{ .Some(_) => false, .None => true }}"),
            Some((a, b)) => println!("    assert match minmax__MinMaxResult_T__into_option({name}) {{ .Some(v) => v.0 == {a}{suffix} && v.1 == {b}{suffix}, .None => false }}"),
        }
    }
    println!("    let mm0 = MinMaxResult<u32>.NoElements");
    print_minmax("mm0", itertools::MinMaxResult::<u32>::NoElements, "u32");
    println!("    let mm1 = MinMaxResult<u32>.OneElement {{ field0: 7u32 }}");
    print_minmax("mm1", itertools::MinMaxResult::OneElement(7u32), "u32");
    println!("    let mm2 = MinMaxResult<u32>.MinMax {{ field0: 3u32, field1: 9u32 }}");
    print_minmax("mm2", itertools::MinMaxResult::MinMax(3u32, 9u32), "u32");
    println!("    let mm3 = MinMaxResult<u16>.MinMax {{ field0: 300u16, field1: 9u16 }}");
    print_minmax("mm3", itertools::MinMaxResult::MinMax(300u16, 9u16), "u16");
    println!("}}");

    println!("impl BaTrait_tuple_impl_HomogeneousTuple for (u32, u32) {{  }}");
    println!("impl BaTrait_tuple_impl_TupleCollect<u32, [Option<u32>; 1]> for (u32, u32) {{ fn buffer_default() -> [Option<u32>; 1] {{ [Option<u32>.None] }} fn buffer_len(arg0: [Option<u32>; 1]) -> u64 {{ if arg0[0].is_some() {{ 1u64 }} else {{ 0u64 }} }} fn left_shift_push(mut arg0: Self, move item: u32) {{ arg0 = (arg0.1, item) }} fn num_items() -> u64 {{ 2u64 }} }}");
    println!("impl BaTrait_std_default_Default for [Option<u32>; 1] {{ fn default() -> Self {{ [Option<u32>.None; 1] }} }}");
    println!("impl BaTrait_tuple_impl_HomogeneousTuple for (u16, u16, u16) {{  }}");
    println!("impl BaTrait_tuple_impl_TupleCollect<u16, [Option<u16>; 2]> for (u16, u16, u16) {{ fn buffer_default() -> [Option<u16>; 2] {{ [Option<u16>.None, Option<u16>.None] }} fn buffer_len(arg0: [Option<u16>; 2]) -> u64 {{ if arg0[0].is_none() {{ 0u64 }} else if arg0[1].is_none() {{ 1u64 }} else {{ 2u64 }} }} fn left_shift_push(mut arg0: Self, move item: u16) {{ arg0 = (arg0.1, arg0.2, item) }} fn num_items() -> u64 {{ 3u64 }} }}");
    println!("impl BaTrait_std_default_Default for [Option<u16>; 2] {{ fn default() -> Self {{ [Option<u16>.None; 2] }} }}");
    println!("test \"missing tuple buffer new\" {{");
    let buf2: [Option<u32>; 1] = [Some(7)];
    let oracle2 = tuplebuffer_original::TupleBuffer::<(u32, u32)>::new(buf2);
    println!("    let tb2 = tuple_impl__TupleBuffer_T__new<u32, [Option<u32>; 1], (u32, u32)>([Option<u32>.Some(7u32)])");
    println!("    assert tb2.cur == {}", oracle2.cur);
    println!("    assert match tb2.buf[0] {{ .Some(v) => v == 7u32, .None => false }}");
    let buf3: [Option<u16>; 2] = [Some(7), None];
    let oracle3 = tuplebuffer_original::TupleBuffer::<(u16, u16, u16)>::new(buf3);
    println!("    let tb3 = tuple_impl__TupleBuffer_T__new<u16, [Option<u16>; 2], (u16, u16, u16)>([Option<u16>.Some(7u16), Option<u16>.None])");
    println!("    assert tb3.cur == {}", oracle3.cur);
    println!("    assert match tb3.buf[0] {{ .Some(v) => v == 7u16, .None => false }}");
    println!("    assert match tb3.buf[1] {{ .Some(_) => false, .None => true }}");
    println!("}}");

    #[derive(Clone, Debug)]
    struct PairIter {
        values: [u32; 2],
        at: usize,
    }
    impl Iterator for PairIter {
        type Item = u32;
        fn next(&mut self) -> Option<Self::Item> {
            let value = *self.values.get(self.at)?;
            self.at += 1;
            Some(value)
        }
    }
    println!("@derive(Copy)");
    println!("pub struct PairIter {{ values: [u32; 2], at: u64 }}");
    println!("impl BaTrait_std_clone_Clone for PairIter {{ fn clone_op(arg0: Self) -> Self {{ arg0 }} }}");
    println!("impl BaTrait_std_iter_IntoIterator<u32, PairIter> for PairIter {{");
    println!("    fn into_iter(move arg0: Self) -> PairIter {{ arg0 }}");
    println!("    fn into_iter_join(mut arg0: PairIter, sep: str) -> str {{ join_2<u32, PairIter>(mut arg0, sep) }}");
    println!("    fn into_iter_intersperse(move arg0: PairIter, move arg1: u32) -> IntersperseWith<PairIter, IntersperseElementSimple<u32>, u32> {{ IntersperseWith<PairIter, IntersperseElementSimple<u32>, u32> {{ peek: Option<Option<u32>>.None, iter: Ext_std__iter__Fuse<PairIter> {{ iter: Option<PairIter>.Some(arg0) }}, element: IntersperseElementSimple<u32> {{ field0: arg1 }} }} }}");
    println!("{}", "    fn into_iter_max(move arg0: PairIter) -> Option<u32> { if arg0.at >= 2 { .None } else if arg0.at == 1 { .Some(arg0.values[1]) } else { .Some(if arg0.values[0] >= arg0.values[1] { arg0.values[0] } else { arg0.values[1] }) } }");
    println!("{}", "    fn into_iter_min(move arg0: PairIter) -> Option<u32> { if arg0.at >= 2 { .None } else if arg0.at == 1 { .Some(arg0.values[1]) } else { .Some(if arg0.values[0] <= arg0.values[1] { arg0.values[0] } else { arg0.values[1] }) } }");
    println!("    fn into_iter_next(mut arg0: PairIter) -> Option<u32> {{");
    println!("        if arg0.at >= 2 {{ Option<u32>.None }} else {{ let i = arg0.at\n        arg0.at += 1\n        Option<u32>.Some(arg0.values[i]) }}");
    println!("    }}");
    println!("    fn into_iter_rev(move arg0: PairIter) -> Ext_std__iter__Rev<PairIter> {{ Ext_std__iter__Rev<PairIter> {{ iter: arg0 }} }}");
    for method in ["sorted", "sorted_unstable"] {
        println!("    fn into_iter_{method}(move arg0: PairIter) -> Vec<u32> {{ {method}_2<u32, PairIter>(move arg0) }}");
    }
    println!("}}");
    println!("impl BaTrait_std_iter_Iterator<u32> for PairIter {{");
    print_pair_all("u32");
    println!("    fn item_eq(a: u32, b: u32) -> bool {{ a == b }}");
    println!("    fn item_ne(a: u32, b: u32) -> bool {{ a != b }}");
    println!("    fn count(move arg0: Self) -> u64 {{ if arg0.at >= 2 {{ 0 }} else {{ 2 - arg0.at }} }}");
    println!("    fn item_clone(arg0: u32) -> u32 {{ arg0 }}");
    println!("    fn item_cmp(arg0: u32, arg1: u32) -> Ext_std__cmp__Ordering {{ if arg0 < arg1 {{ Ext_std__cmp__Ordering.Less }} else if arg0 > arg1 {{ Ext_std__cmp__Ordering.Greater }} else {{ Ext_std__cmp__Ordering.Equal }} }}");
    println!("    fn item_lt(arg0: u32, arg1: u32) -> bool {{ arg0 < arg1 }}");
    println!("    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u32> {{ if arg0.at >= 2 {{ [] }} else if arg0.at == 1 {{ [arg0.values[1]] }} else {{ [arg0.values[0], arg0.values[1]] }} }}");
    println!("    fn last(move arg0: Self) -> Option<u32> {{ if arg0.at >= 2 {{ .None }} else {{ .Some(arg0.values[1]) }} }}");
    println!("    fn next(mut arg0: Self) -> Option<u32> {{");
    println!("        if arg0.at >= 2 {{ Option<u32>.None }} else {{ let i = arg0.at\n        arg0.at += 1\n        Option<u32>.Some(arg0.values[i]) }}");
    println!("    }}");
    println!("    fn nth(mut arg0: Self, move arg1: u64) -> Option<u32> {{");
    println!("        if arg0.at >= 2 {{ Option<u32>.None }} else if arg1 >= 2 - arg0.at {{ arg0.at = 2\n        Option<u32>.None }} else {{ arg0.at += arg1\n        let i = arg0.at\n        arg0.at += 1\n        Option<u32>.Some(arg0.values[i]) }}");
    println!("    }}");
    println!("    fn size_hint(arg0: Self) -> (u64, Option<u64>) {{ let remaining = if arg0.at >= 2 {{ 0 }} else {{ 2 - arg0.at }}\n        (remaining, Option<u64>.Some(remaining)) }}");
    println!("}}");
    println!("impl BaTrait_Itertools<u32> for PairIter {{  }}");
    println!("impl BaTrait_std_iter_DoubleEndedIterator<u32> for PairIter {{");
    println!("    fn next_back(mut arg0: Self) -> Option<u32> {{");
    println!("        if arg0.at >= 2 {{ return Option<u32>.None }}");
    println!("        let last = arg0.values[1]");
    println!("        if arg0.at == 0 {{ arg0.values[1] = arg0.values[0] }}");
    println!("        arg0.at += 1");
    println!("        Option<u32>.Some(last)");
    println!("    }}");
    println!("    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u32> {{");
    println!("        let skipped: u64 = 0");
    println!("        while skipped < arg1 && arg0.at < 2 {{");
    println!("            let ignored = BaTrait_std_iter_DoubleEndedIterator.next_back(mut arg0)");
    println!("            skipped += 1");
    println!("        }}");
    println!("        BaTrait_std_iter_DoubleEndedIterator.next_back(mut arg0)");
    println!("    }}");
    println!("}}");
    println!("test \"join consumes the remaining iterator\" {{");
    for at in 0..=2 {
        for (index, sep) in ["", ", ", "→"].iter().enumerate() {
            let source = PairIter { values: [0, u32::MAX], at };
            let expected = itertools::join(source, sep);
            println!("    let src{at}_{index} = PairIter {{ values: [0u32, 4294967295u32], at: {at} }}");
            println!("    assert join<u32, PairIter, PairIter>(move src{at}_{index}, {sep:?}) == {expected:?}");
        }
    }
    println!("}}");
    println!("test \"sorting consumes the remaining iterator\" {{");
    for (case, values) in [[u32::MAX, 0], [7, 7], [2, 13]].into_iter().enumerate() {
        for at in 0..=2 {
            let source = PairIter { values, at };
            let expected = source.clone().sorted().collect_vec();
            assert_eq!(expected, source.sorted_unstable().collect_vec());
            println!("    let expected{case}_{at}: Vec<u32> = {expected:?}");
            for method in ["sorted", "sorted_unstable"] {
                let input = format!("PairIter {{ values: {values:?}, at: {at} }}");
                println!("    assert {method}_2<u32, PairIter>(move {input}) == expected{case}_{at}");
                println!("    assert {method}<u32, PairIter, PairIter>(move {input}) == expected{case}_{at}");
            }
        }
    }
    println!("}}");
    println!("test \"interleave and zip_eq constructors\" {{");
    use itertools::Itertools as _;
    for case in 0..2 {
        let left = PairIter { values: [10 + case, 20 + case], at: 0 };
        let right = PairIter { values: [30 + case, 40 + case], at: 0 };
        let oracle = left.clone().interleave(right.clone());
        let debug = format!("{oracle:?}");
        assert!(debug.contains("next_coming_from_j: false"));
        println!("    let il{case}a = PairIter {{ values: [{}u32, {}u32], at: 0 }}", left.values[0], left.values[1]);
        println!("    let il{case}b = PairIter {{ values: [{}u32, {}u32], at: 0 }}", right.values[0], right.values[1]);
        println!("    let il{case} = interleave_2<u32, PairIter, PairIter, PairIter>(move il{case}a, move il{case}b)");
        println!("    assert il{case}.next_coming_from_j == false");
        println!("    assert match il{case}.i.iter {{ .Some(v) => v.at == 0 && v.values == [{}u32, {}u32], .None => false }}", left.values[0], left.values[1]);
        println!("    assert match il{case}.j.iter {{ .Some(v) => v.at == 0 && v.values == [{}u32, {}u32], .None => false }}", right.values[0], right.values[1]);
        let oracle_zip = left.clone().zip_eq(right.clone());
        let zip_debug = format!("{oracle_zip:?}");
        assert!(zip_debug.contains("PairIter"));
        println!("    let zq{case}a = PairIter {{ values: [{}u32, {}u32], at: 0 }}", left.values[0], left.values[1]);
        println!("    let zq{case}b = PairIter {{ values: [{}u32, {}u32], at: 0 }}", right.values[0], right.values[1]);
        println!("    let zq{case} = zip_eq_2<u32, PairIter, u32, PairIter, PairIter>(move zq{case}a, move zq{case}b)");
        println!("    assert zq{case}.a.at == 0 && zq{case}.a.values == [{}u32, {}u32]", left.values[0], left.values[1]);
        println!("    assert zq{case}.b.at == 0 && zq{case}.b.values == [{}u32, {}u32]", right.values[0], right.values[1]);
        let mut pairs = left.values.into_iter().zip_eq(right.values);
        for back in [case == 0, case != 0, case == 0] {
            let (method, result) = if back {
                ("next_back", pairs.next_back())
            } else {
                ("next", pairs.next())
            };
            let expected = match result {
                Some((a, b)) => format!("Some(({a}u32, {b}u32))"),
                None => "None".to_string(),
            };
            println!("    assert zip_eq_impl__ZipEq_I__J__{method}<u32, PairIter, u32, PairIter>(mut zq{case}) == Option<(u32, u32)>.{expected}");
        }
        let oracle_product = left.clone().cartesian_product(right.clone());
        let product_debug = format!("{oracle_product:?}");
        assert!(product_debug.contains("a_cur: None"));
        println!("    let cp{case}a = PairIter {{ values: [{}u32, {}u32], at: 0 }}", left.values[0], left.values[1]);
        println!("    let cp{case}b = PairIter {{ values: [{}u32, {}u32], at: 0 }}", right.values[0], right.values[1]);
        println!("    let cp{case} = cartesian_product_2<u32, PairIter, u32, PairIter, PairIter>(move cp{case}a, move cp{case}b)");
        println!("    assert match cp{case}.a_cur {{ .Some(_) => false, .None => true }}");
        println!("    assert cp{case}.a.at == 0 && cp{case}.a.values == [{}u32, {}u32]", left.values[0], left.values[1]);
        println!("    assert cp{case}.b.at == 0 && cp{case}.b.values == [{}u32, {}u32]", right.values[0], right.values[1]);
        println!("    assert cp{case}.b_orig.at == 0 && cp{case}.b_orig.values == [{}u32, {}u32]", right.values[0], right.values[1]);
    }
    println!("}}");

    for a in 0..=2 {
        for b in 0..=2 {
            let left = [11u32, 23].into_iter().skip(a);
            let right = [37u32, 41].into_iter().skip(b);
            let mut product = left.cartesian_product(right);
            println!("test \"cartesian product from offsets {a} and {b}\" {{");
            println!("    let left = PairIter {{ values: [11u32, 23u32], at: {a} }}");
            println!("    let right = PairIter {{ values: [37u32, 41u32], at: {b} }}");
            println!("    let p = cartesian_product<u32, PairIter, PairIter>(move left, move right)");
            // Include repeated polls after exhaustion and a reset of the right cursor.
            for _ in 0..6 {
                let (low, high) = product.size_hint();
                let high = high.unwrap();
                println!("    assert adaptors__Product_I__J__size_hint<u32, PairIter, u32, PairIter>(p) == ({low}u64, Option<u64>.Some({high}u64))");
                let expected = match product.next() {
                    Some((x, y)) => format!("Some(({x}u32, {y}u32))"),
                    None => "None".into(),
                };
                println!("    assert adaptors__Product_I__J__next<u32, PairIter, u32, PairIter>(mut p) == Option<(u32, u32)>.{expected}");
            }
            println!("}}");
        }
    }

    println!("test \"collect_vec constructor\" {{");
    for case in 0..2 {
        let left = PairIter { values: [10 + case, 20 + case], at: 0 };
        let collected = left.clone().collect_vec();
        println!("    let cv{case} = collect_vec<u32, PairIter>(move PairIter {{ values: [{}u32, {}u32], at: 0 }})", left.values[0], left.values[1]);
        println!("    assert cv{case}.len() == {}", collected.len());
        for (index, value) in collected.iter().enumerate() {
            println!("    assert cv{case}[{index}] == {value}u32");
        }
    }
    println!("}}");

    println!("test \"missing tuples into buffer\" {{");
    let oracle_ib2 = tuplebuffer_original::Tuples::<std::iter::Empty<u32>, (u32, u32)> { iter: std::iter::empty::<u32>().fuse(), buf: buf2 }.into_buffer();
    println!("    let ib2 = Tuples<u8, (u32, u32), [Option<u32>; 1]> {{ iter: Ext_std__iter__Fuse<u8> {{ iter: Option<u8>.None }}, buf: [Option<u32>.Some(7u32)] }}");
    println!("    let ob2 = tuple_impl__Tuples_I__T__into_buffer<u8, u32, [Option<u32>; 1], (u32, u32)>(move ib2)");
    println!("    assert ob2.cur == {}", oracle_ib2.cur);
    println!("    assert match ob2.buf[0] {{ .Some(v) => v == 7u32, .None => false }}");
    let oracle_ib3 = tuplebuffer_original::Tuples::<std::iter::Empty<u16>, (u16, u16, u16)> { iter: std::iter::empty::<u16>().fuse(), buf: buf3 }.into_buffer();
    println!("    let ib3 = Tuples<u8, (u16, u16, u16), [Option<u16>; 2]> {{ iter: Ext_std__iter__Fuse<u8> {{ iter: Option<u8>.None }}, buf: [Option<u16>.Some(7u16), Option<u16>.None] }}");
    println!("    let ob3 = tuple_impl__Tuples_I__T__into_buffer<u8, u16, [Option<u16>; 2], (u16, u16, u16)>(move ib3)");
    println!("    assert ob3.cur == {}", oracle_ib3.cur);
    println!("    assert match ob3.buf[0] {{ .Some(v) => v == 7u16, .None => false }}");
    println!("    assert match ob3.buf[1] {{ .Some(_) => false, .None => true }}");
    println!("}}");
}

fn print_point_specializations() {
    use point_distance_original::Point;
    use std::collections::VecDeque;

    let point = Point::new(i32::MAX as usize, 11usize).to_i32();
    let difference = point - Point::new(3, 16);
    let key = Point::new(2, 3);
    let mut points = VecDeque::from([Point::new(7, 4), key, Point::new(7, 2), key]);
    crate::typed_floats::original::rotate_to_value(&mut points, key);
    println!("{}", r#"impl BaTrait_std_cmp_PartialEq for Point<i32> {
    fn eq(arg0: Self, arg1: Self) -> bool { arg0.x == arg1.x && arg0.y == arg1.y }
    fn ne(arg0: Self, arg1: Self) -> bool { arg0.x != arg1.x || arg0.y != arg1.y }
}
test "generic and specialized point conversions and rotation" {
    let a = point__Point_T__new<u64>(move 2147483647u64, move 11u64)
    let b = point__Point_T__new__usize(2147483647u64, 11u64)
    let c = point__Point_T__to_i32<u64>(a)
    let d = point__Point_T__to_i32__usize(b)
    let z = Point<i32> { x: 3, y: 16 }
    let e = point__Point_T__sub<i32>(move c, move z)
    let f = point__Point_T__sub__i32(d, z)
    let key = Point<i32> { x: 2, y: 3 }
    let generic: Vec<Point<i32>> = [Point<i32> { x: 7, y: 4 }, key, Point<i32> { x: 7, y: 2 }, key]
    let specialized = generic.clone()
    rotate_to_value<Point<i32>>(mut generic, move key)
    rotate_to_value__point__Point_i32_(mut specialized, key)"#);
    println!("    assert c.x == {} && c.y == {} && d.x == c.x && d.y == c.y", point.x, point.y);
    println!("    assert e.x == {} && e.y == {} && f.x == e.x && f.y == e.y", difference.x, difference.y);
    for name in ["generic", "specialized"] {
        println!("    assert {name}.len() == {}", points.len());
        for (i, point) in points.iter().enumerate() {
            println!("    assert {name}[{i}].x == {} && {name}[{i}].y == {}", point.x, point.y);
        }
    }
    println!("}}");
}

pub fn imageproc() {
    use crate::CanvasProbe;
    use imageproc::image::{GenericImage, GenericImageView, Luma};

    #[derive(Clone, Copy)]
    struct TinyCanvas {
        data: [u8; 6],
        width: u32,
        height: u32,
    }
    impl GenericImageView for TinyCanvas {
        type Pixel = Luma<u8>;
        fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
        fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel { Luma([self.data[(y * self.width + x) as usize]]) }
    }
    impl GenericImage for TinyCanvas {
        fn get_pixel_mut(&mut self, _x: u32, _y: u32) -> &mut Self::Pixel { unimplemented!() }
        fn put_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) { self.data[(y * self.width + x) as usize] = pixel.0[0]; }
        fn blend_pixel(&mut self, _x: u32, _y: u32, _pixel: Self::Pixel) { unimplemented!() }
    }

    for ty in ["u32", "u64"] {
        println!("impl BaTrait_num_ToPrimitive for {ty} {{");
        println!("    fn to_f64(arg0: Self) -> Option<f64> {{ Option<f64>.Some(arg0.to_f64()) }}");
        println!("    fn to_i16(arg0: Self) -> Option<i16> {{ if arg0 <= 32767{ty} {{ Option<i16>.Some(arg0.to_i16()) }} else {{ Option<i16>.None }} }}");
        println!("    fn to_i32(arg0: Self) -> Option<i32> {{ if arg0 <= 2147483647{ty} {{ Option<i32>.Some(arg0.to_i32()) }} else {{ Option<i32>.None }} }}");
        println!("}}");
    }
    println!("impl BaTrait_num_ToPrimitive for i32 {{");
    println!("    fn to_f64(arg0: Self) -> Option<f64> {{ Option<f64>.Some(arg0.to_f64()) }}");
    println!("    fn to_i16(arg0: Self) -> Option<i16> {{ if (arg0 >= -32768) && (arg0 <= 32767) {{ Option<i16>.Some(arg0.to_i16()) }} else {{ Option<i16>.None }} }}");
    println!("    fn to_i32(arg0: Self) -> Option<i32> {{ Option<i32>.Some(arg0) }}");
    println!("}}");
    print_point_specializations();
    println!("@derive(Copy)");
    println!("pub struct TinyCanvas {{ data: [u8; 6], width: u32, height: u32 }}");
    println!("impl BaTrait_image_GenericImage<u8> for TinyCanvas {{");
    println!("    fn put_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: u8) -> () {{ arg0.data[((y * arg0.width) + x).to_u64()] = pixel }}");
    println!("}}");
    println!("impl BaTrait_image_GenericImageView<u8> for TinyCanvas {{");
    println!("    fn pixels(p: Self) -> Ext_image__Pixels<TinyCanvas> {{");
    println!("        Ext_image__Pixels<TinyCanvas> {{ image: p, x: 0u32, y: 0u32, width: p.width, height: p.height }}");
    println!("    }}");
    println!("    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool {{ x < p.width && y < p.height }}");
    println!("    fn pixel_CHANNEL_COUNT() -> u8 {{ 1u8 }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (arg0.width, arg0.height) }}");
    println!("    fn width(arg0: Self) -> u32 {{ arg0.width }}");
    println!("    fn height(arg0: Self) -> u32 {{ arg0.height }}");
    for method in ["get_pixel", "unsafe_get_pixel"] {
        println!("    fn {method}(arg0: Self, move x: u32, move y: u32) -> u8 {{ arg0.data[((y * arg0.width) + x).to_u64()] }}");
    }
    println!("    fn pixel_black() -> u8 {{ 0 }}");
    println!("    fn pixel_eq(arg0: u8, arg1: u8) -> bool {{ arg0 == arg1 }}");
    println!("    fn pixel_white() -> u8 {{ 255 }}");
    println!("    fn pixel_blend(mut arg0: u8, arg1: u8) -> () {{ arg0 = arg1 }}");
    println!("}}");
    println!("impl BaTrait_drawing_canvas_Canvas<u8> for TinyCanvas {{");
    println!("    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> u8 {{ BaTrait_image_GenericImageView.get_pixel(arg0, move x, move y) }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (arg0.width, arg0.height) }}");
    println!("    fn width(arg0: Self) -> u32 {{ arg0.width }}");
    println!("    fn height(arg0: Self) -> u32 {{ arg0.height }}");
    println!("    fn draw_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: u8) -> () {{ arg0.data[((y * arg0.width) + x).to_u64()] = pixel }}");
    println!("}}");

    println!("test \"batch86 draw hollow polygon\" {{");
    for (case, poly, color) in [
        (0usize, vec![(0.0f32, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)], 200u8),
        (1, vec![(0.5, 0.5), (4.0, 1.0), (2.0, 4.5)], 255),
        (2, vec![], 90),
    ] {
        let mut oracle = TinyCanvas { data: [0u8; 6], width: 3, height: 2 };
        let points: Vec<imageproc::point::Point<f32>> = poly.iter().map(|p| imageproc::point::Point::new(p.0, p.1)).collect();
        imageproc::drawing::draw_hollow_polygon_mut(&mut oracle, &points, imageproc::image::Luma([color]));
        println!("    let dhp{case}c = TinyCanvas {{ data: [0u8; 6], width: 3u32, height: 2u32 }}");
        let points_blood: Vec<String> = poly.iter().map(|p| format!("Point<f32> {{ x: {}, y: {} }}", f32_expr(p.0), f32_expr(p.1))).collect();
        println!("    let dhp{case}p: [Point<f32>; {}] = [{}]", poly.len(), points_blood.join(", "));
        println!("    draw_hollow_polygon_mut<u8, TinyCanvas>(mut dhp{case}c, dhp{case}p, {color}u8)");
        println!("    assert dhp{case}c.data == {:?}", oracle.data);
    }
    println!("}}");

    println!("test \"missing imageproc point conversions\" {{");
    for (case, (x, y)) in [(0u32, 1), (u32::MAX, 42), (32767, 13)].into_iter().enumerate() {
        println!("    let p_u32_{case} = Point<u32> {{ x: {x}u32, y: {y}u32 }}");
        println!("    let pf_u32_{case} = point__Point_T__to_f64<u32>(p_u32_{case})");
        println!("    assert pf_u32_{case}.x.to_bits() == {} && pf_u32_{case}.y.to_bits() == {}", (x as f64).to_bits(), (y as f64).to_bits());
        if x <= i32::MAX as u32 && y <= i32::MAX as u32 {
            println!("    let pi32_u32_{case} = point__Point_T__to_i32<u32>(p_u32_{case})");
            println!("    assert pi32_u32_{case}.x == {} && pi32_u32_{case}.y == {}", x as i32, y as i32);
        }
        if x <= i16::MAX as u32 && y <= i16::MAX as u32 {
            println!("    let pi16_u32_{case} = point__Point_T__to_i16<u32>(p_u32_{case})");
            println!("    assert pi16_u32_{case}.x == {}i16 && pi16_u32_{case}.y == {}i16", x as i16, y as i16);
        }
    }
    for (case, (x, y)) in [(-3i32, 4), (i32::MIN, -1), (32767, -32768)].into_iter().enumerate() {
        println!("    let p_i32_{case} = Point<i32> {{ x: {x}, y: {y} }}");
        println!("    let pf_i32_{case} = point__Point_T__to_f64<i32>(p_i32_{case})");
        println!("    assert pf_i32_{case}.x.to_bits() == {} && pf_i32_{case}.y.to_bits() == {}", (x as f64).to_bits(), (y as f64).to_bits());
        println!("    let pi32_i32_{case} = point__Point_T__to_i32<i32>(p_i32_{case})");
        println!("    assert pi32_i32_{case}.x == {x} && pi32_i32_{case}.y == {y}");
        if (i16::MIN as i32..=i16::MAX as i32).contains(&x) && (i16::MIN as i32..=i16::MAX as i32).contains(&y) {
            println!("    let pi16_i32_{case} = point__Point_T__to_i16<i32>(p_i32_{case})");
            println!("    assert pi16_i32_{case}.x == {}i16 && pi16_i32_{case}.y == {}i16", x as i16, y as i16);
        }
    }
    println!("}}");

    println!("test \"missing imageproc point distances\" {{");
    for (case, p, q) in [
        (0usize, (0u32, 0u32), (3u32, 4u32)),
        (1, (u32::MAX, 1), (0, 2)),
        (2, (17, 29), (23, 31)),
    ] {
        let op = point_distance_original::Point::new(p.0, p.1);
        let oq = point_distance_original::Point::new(q.0, q.1);
        println!("    let dp{case} = Point<u32> {{ x: {}u32, y: {}u32 }}", p.0, p.1);
        println!("    let dq{case} = Point<u32> {{ x: {}u32, y: {}u32 }}", q.0, q.1);
        println!("    assert distance_sq<u32>(dp{case}, dq{case}).to_bits() == {}", point_distance_original::distance_sq(op, oq).to_bits());
        println!("    assert distance<u32>(dp{case}, dq{case}).to_bits() == {}", point_distance_original::distance(op, oq).to_bits());
    }
    for (case, p, q) in [
        (0usize, (-3i32, 4i32), (1i32, -2i32)),
        (1, (i32::MIN, 0), (0, i32::MAX)),
    ] {
        let op = point_distance_original::Point::new(p.0, p.1);
        let oq = point_distance_original::Point::new(q.0, q.1);
        println!("    let dip{case} = Point<i32> {{ x: {}, y: {} }}", p.0, p.1);
        println!("    let diq{case} = Point<i32> {{ x: {}, y: {} }}", q.0, q.1);
        println!("    assert distance_sq<i32>(dip{case}, diq{case}).to_bits() == {}", point_distance_original::distance_sq(op, oq).to_bits());
        println!("    assert distance<i32>(dip{case}, diq{case}).to_bits() == {}", point_distance_original::distance(op, oq).to_bits());
    }
    println!("}}");
    println!("test \"line distance and recursive polygon approximation\" {{");
    {
        use point_distance_original::{Line, Point};
        let line = Line::from_points(Point::new(1.0, 2.0), Point::new(4.0, 6.0));
        println!("    let line = point__Line_from_points(Point<f64> {{ x: 1.0, y: 2.0 }}, Point<f64> {{ x: 4.0, y: 6.0 }})");
        for (x, y) in [(1.0, 2.0), (-3.0, 9.0), (13.0, 0.0)] {
            let bits = line.distance_from_point(Point::new(x, y)).to_bits();
            println!("    assert point__Line_distance_from_point(line, Point<f64> {{ x: {x:?}, y: {y:?} }}).to_bits() == {bits}u64");
        }
    }
    for (case, (points, epsilon, closed)) in [
        (vec![(0, 0), (2, 2), (4, 0)], 2.0, false),
        (vec![(-1, 0), (0, 5), (1, 0), (2, 5), (3, 0)], 0.25, false),
        (vec![(0, 0), (1, 2), (2, 4), (3, 0)], 0.5, true),
        (vec![(0, 0), (1, 1), (0, 0)], 1.0, true),
    ].into_iter().enumerate() {
        let curve: Vec<_> = points.iter().map(|&(x, y)| imageproc::point::Point::new(x, y)).collect();
        let expected = imageproc::geometry::approximate_polygon_dp(&curve, epsilon, closed);
        let values = points.iter().map(|(x, y)| format!("Point<i32> {{ x: {x}, y: {y} }}"))
            .collect::<Vec<_>>().join(", ");
        println!("    let curve{case}: Vec<Point<i32>> = [{values}]");
        println!("    let result{case} = approximate_polygon_dp<i32>(curve{case}, {epsilon:?}f64, {closed})");
        println!("    assert result{case}.len() == {}", expected.len());
        for (i, p) in expected.iter().enumerate() {
            println!("    assert result{case}[{i}].x == {} && result{case}[{i}].y == {}", p.x, p.y);
        }
    }
    println!("}}");
    println!("test \"arc length and contour area\" {{");
    for (case, points) in [
        vec![],
        vec![(3u32, 4u32)],
        vec![(0, 0), (3, 4)],
        vec![(0, 0), (3, 4), (10, 1)],
        vec![(u32::MAX, 0), (1, u32::MAX), (7, 9), (7, 9), (2, 5)],
    ]
    .into_iter()
    .enumerate()
    {
        let arc: Vec<_> = points
            .iter()
            .map(|&(x, y)| imageproc::point::Point::new(x, y))
            .collect();
        let values = points
            .iter()
            .map(|(x, y)| format!("Point {{ x: {x}u32, y: {y}u32 }}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("    let arc{case}: Vec<Point<u32>> = [{values}]");
        println!(
            "    assert contour_area<u32>(arc{case}).to_bits() == {}u64",
            imageproc::geometry::contour_area(&arc).to_bits()
        );
        println!(
            "    assert oriented_contour_area<u32>(arc{case}).to_bits() == {}u64",
            imageproc::geometry::oriented_contour_area(&arc).to_bits()
        );
        for closed in [false, true] {
            println!(
                "    assert arc_length<u32>(arc{case}, {closed}).to_bits() == {}u64",
                imageproc::geometry::arc_length(&arc, closed).to_bits()
            );
        }
    }
    println!("}}");

    println!("test \"missing imageproc geometry predicates\" {{");
    let canvas = CanvasProbe { data: [0; 16] };
    let tiny = TinyCanvas { data: [0; 6], width: 2, height: 3 };
    for (x, y) in [(-1i32, 0), (0, 0), (3, 3), (4, 0), (0, 4), (2, 2)] {
        let expected_canvas = imageproc_missing_original::in_bounds((x, y), &canvas);
        let expected_tiny = imageproc_missing_original::in_bounds((x, y), &tiny);
        println!("    assert in_bounds<u8, CanvasProbe>(({x}, {y}), CanvasProbe {{ data: [0; 16] }}) == {expected_canvas}");
        println!("    assert in_bounds<u8, TinyCanvas>(({x}, {y}), TinyCanvas {{ data: [0; 6], width: 2, height: 3 }}) == {expected_tiny}");
    }
    for (x, y) in [(-2.5f32, 9.0), (0.0, 0.0), (1.25, 2.75), (99.0, -1.0)] {
        let expected_canvas = imageproc_missing_original::clamp_point((x, y), &canvas);
        let expected_tiny = imageproc_missing_original::clamp_point((x, y), &tiny);
        println!("    let cp0 = clamp_point<u8, CanvasProbe>(({}, {}), CanvasProbe {{ data: [0; 16] }})", f32_expr(x), f32_expr(y));
        println!("    assert cp0.0.to_bits() == {} && cp0.1.to_bits() == {}", expected_canvas.0.to_bits(), expected_canvas.1.to_bits());
        println!("    let cp1 = clamp_point<u8, TinyCanvas>(({}, {}), TinyCanvas {{ data: [0; 6], width: 2, height: 3 }})", f32_expr(x), f32_expr(y));
        println!("    assert cp1.0.to_bits() == {} && cp1.1.to_bits() == {}", expected_tiny.0.to_bits(), expected_tiny.1.to_bits());
    }
    for (w, h) in [(0u32, 3u32), (2, 0), (2, 3)] {
        let tiny_case = TinyCanvas { data: [0; 6], width: w, height: h };
        let expected = imageproc_missing_original::is_empty(&tiny_case);
        println!("    assert is_empty<u8, TinyCanvas>(TinyCanvas {{ data: [0; 6], width: {w}, height: {h} }}) == {expected}");
    }
    println!("    assert is_empty<u8, CanvasProbe>(CanvasProbe {{ data: [0; 16] }}) == {}", imageproc_missing_original::is_empty(&canvas));
    println!("}}");

    println!("test \"missing imageproc draw if in bounds\" {{");
    for (case, x, y, color) in [(0u32, -1i32, 0i32, 99u8), (1, 0, 0, 77), (2, 3, 3, 55), (3, 4, 0, 33), (4, 1, 2, 22)] {
        let initial = [0u8; 16];
        let mut oracle = CanvasProbe { data: initial };
        imageproc_missing_original::draw_if_in_bounds(&mut oracle, x, y, Luma([color]));
        println!("    let dc{case} = CanvasProbe {{ data: [0; 16] }}");
        println!("    draw_if_in_bounds<u8, CanvasProbe>(mut dc{case}, {x}, {y}, {color}u8)");
        println!("    assert dc{case}.data == {:?}", oracle.data);
    }
    for (case, x, y, color) in [(0u32, -1i32, 0i32, 99u8), (1, 0, 0, 77), (2, 1, 2, 55), (3, 2, 0, 33)] {
        let mut oracle = TinyCanvas { data: [0; 6], width: 2, height: 3 };
        imageproc_missing_original::draw_if_in_bounds(&mut oracle, x, y, Luma([color]));
        println!("    let dt{case} = TinyCanvas {{ data: [0; 6], width: 2, height: 3 }}");
        println!("    draw_if_in_bounds<u8, TinyCanvas>(mut dt{case}, {x}, {y}, {color}u8)");
        println!("    assert dt{case}.data == {:?}", oracle.data);
    }
    println!("}}");

    #[derive(Clone, Copy)]
    struct MissingSource {
        data: [f64; 8],
        len: usize,
    }
    impl distance_original::Source for MissingSource {
        fn get(&self, idx: usize) -> f64 { self.data[idx] }
        fn len(&self) -> usize { self.len }
    }
    #[derive(Clone, Copy)]
    struct MissingSink {
        data: [f64; 8],
        len: usize,
    }
    impl distance_original::Sink for MissingSink {
        fn put(&mut self, idx: usize, value: f64) { self.data[idx] = value; }
        fn len(&self) -> usize { self.len }
    }
    #[derive(Clone, Copy)]
    struct WideSink {
        data: [f64; 8],
        len: usize,
    }
    impl distance_original::Sink for WideSink {
        fn put(&mut self, idx: usize, value: f64) { self.data[idx * 2] = value; }
        fn len(&self) -> usize { self.len }
    }

    println!("@derive(Copy)");
    println!("pub struct MissingSource {{ data: [f64; 8], len: u64 }}");
    println!("impl BaTrait_distance_transform_Source for MissingSource {{");
    println!("    fn get(arg0: Self, move arg1: u64) -> f64 {{ arg0.data[arg1] }}");
    println!("    fn len(arg0: Self) -> u64 {{ arg0.len }}");
    println!("}}");
    for (name, stride) in [("MissingSink", 1usize), ("WideSink", 2)] {
        println!("@derive(Copy)");
        println!("pub struct {name} {{ data: [f64; 8], len: u64 }}");
        println!("impl BaTrait_distance_transform_Sink for {name} {{");
        println!("    fn len(arg0: Self) -> u64 {{ arg0.len }}");
        println!("    fn put(mut arg0: Self, move arg1: u64, move arg2: f64) -> () {{ arg0.data[arg1 * {stride}] = arg2 }}");
        println!("}}");
    }

    println!("test \"missing imageproc distance intersection\" {{");
    for (case, values, p, q) in [
        (0usize, vec![1.0, 4.0, 9.0, 16.0], 0usize, 2usize),
        (1, vec![f64::INFINITY, 0.0, 2.5, -1.0], 1, 3),
    ] {
        let expected = distance_original::intersection(values.as_slice(), p, q);
        println!("    assert intersection<[f64]>([{}], {p}, {q}).to_bits() == {}", blood_vec_f64(&values), expected.to_bits());
        let mut padded = [0.0; 8];
        padded[..values.len()].copy_from_slice(&values);
        let source = MissingSource { data: padded, len: values.len() };
        let expected_custom = distance_original::intersection(&source, p, q);
        println!("    assert intersection<MissingSource>(MissingSource {{ data: [{}], len: {} }}, {p}, {q}).to_bits() == {}", blood_vec_f64(&padded), values.len(), expected_custom.to_bits());
    }
    println!("}}");

    println!("test \"missing imageproc distance transform one dimensional\" {{");
    for (case, values) in [
        (0usize, vec![0.0, 0.0, 0.0]),
        (1, vec![7.0, 5.0, 3.0, 1.0]),
        (2, vec![f64::INFINITY, 0.0, f64::INFINITY, 2.0]),
        (3, vec![]),
    ] {
        for sink_kind in ["MissingSink", "WideSink"] {
            let oracle_data = if sink_kind == "MissingSink" {
                let mut oracle_sink = MissingSink { data: [0.0; 8], len: values.len() };
                let mut envelope = distance_original::LowerEnvelope::new(values.len());
                distance_original::distance_transform_1d_mut(&values, &mut oracle_sink, &mut envelope);
                oracle_sink.data
            } else {
                let mut oracle_sink = WideSink { data: [0.0; 8], len: values.len() };
                let mut envelope = distance_original::LowerEnvelope::new(values.len());
                distance_original::distance_transform_1d_mut(&values, &mut oracle_sink, &mut envelope);
                oracle_sink.data
            };
            println!("    let ds{case}_{sink_kind} = {sink_kind} {{ data: [0.0; 8], len: {} }}", values.len());
            println!("    let env{case}_{sink_kind} = distance_transform__LowerEnvelope_new({})", values.len());
            println!("    distance_transform_1d_mut<[f64], {sink_kind}>([{}], mut ds{case}_{sink_kind}, mut env{case}_{sink_kind})", blood_vec_f64(&values));
            for (i, expected) in oracle_data.iter().enumerate() {
                println!("    assert ds{case}_{sink_kind}.data[{i}].to_bits() == {}", expected.to_bits());
            }
        }
    }
    println!("}}");

    println!("test \"stdmethods hogspec from_options\" {{");
    use crate::typed_floats::original::{HogSpec as OsHogSpec, HogOptions as OsHogOptions};
    let hog_cases: Vec<(u32, u32, (usize, bool, usize, usize, usize))> = vec![
        (8, 8, (8, true, 2, 2, 1)),
        (16, 8, (8, false, 4, 2, 2)),
        (12, 12, (9, true, 3, 3, 1)),
        (8, 8, (8, true, 3, 2, 1)),
        (8, 7, (8, true, 2, 2, 1)),
        (6, 9, (8, true, 2, 2, 1)),
        (16, 16, (8, true, 2, 4, 3)),
    ];
    for (case, (width, height, (orientations, signed, cell_side, block_side, block_stride))) in hog_cases.iter().enumerate() {
        let options = OsHogOptions { orientations: *orientations, signed: *signed, cell_side: *cell_side, block_side: *block_side, block_stride: *block_stride };
        let golden = OsHogSpec::from_options(*width, *height, options);
        println!("    let ho{case} = hog__HogOptions_new({orientations}, {signed}, {cell_side}, {block_side}, {block_stride})");
        match golden {
            Ok(spec) => {
                println!("    assert match (try hog__HogSpec_from_options({width}u32, {height}u32, ho{case})) {{ .Ok(s) => s.cells_wide == {} && s.cells_high == {} && s.blocks_wide == {} && s.blocks_high == {}, .Err(_) => false }}", spec.cells_wide, spec.cells_high, spec.blocks_wide, spec.blocks_high);
            }
            Err(text) => {
                println!("    assert match (try hog__HogSpec_from_options({width}u32, {height}u32, ho{case})) {{ .Ok(_) => false, .Err(e) => e.value == {text:?} }}");
            }
        }
    }
    println!("}}");

    println!("test \"stdmethods hogspec checked dimensions\" {{");
    let cell_cases: Vec<(usize, usize, (usize, bool, usize, usize, usize))> = vec![
        (8, 8, (8, true, 2, 2, 1)),
        (8, 7, (8, true, 2, 2, 1)),
        (7, 9, (8, true, 2, 2, 1)),
        (6, 9, (8, false, 3, 2, 1)),
    ];
    for (case, (width, height, (orientations, signed, cell_side, block_side, block_stride))) in cell_cases.iter().enumerate() {
        let options = OsHogOptions { orientations: *orientations, signed: *signed, cell_side: *cell_side, block_side: *block_side, block_stride: *block_stride };
        let golden = OsHogSpec::checked_cell_dimensions(*width, *height, options);
        println!("    let co{case} = hog__HogOptions_new({orientations}, {signed}, {cell_side}, {block_side}, {block_stride})");
        match golden {
            Ok((w, h)) => {
                println!("    assert match (try hog__HogSpec_checked_cell_dimensions({width}, {height}, co{case})) {{ .Ok(t) => t.0 == {w} && t.1 == {h}, .Err(_) => false }}");
            }
            Err(text) => {
                println!("    assert match (try hog__HogSpec_checked_cell_dimensions({width}, {height}, co{case})) {{ .Ok(_) => false, .Err(e) => e.value == {text:?} }}");
            }
        }
    }
    let block_cases: Vec<(usize, usize, (usize, bool, usize, usize, usize))> = vec![
        (4, 4, (8, true, 2, 2, 1)),
        (4, 4, (8, true, 2, 2, 2)),
        (5, 3, (8, true, 2, 3, 2)),
        (6, 6, (8, true, 2, 4, 2)),
    ];
    for (case, (cells_wide, cells_high, (orientations, signed, cell_side, block_side, block_stride))) in block_cases.iter().enumerate() {
        let options = OsHogOptions { orientations: *orientations, signed: *signed, cell_side: *cell_side, block_side: *block_side, block_stride: *block_stride };
        let golden = OsHogSpec::checked_block_dimensions(*cells_wide, *cells_high, options);
        println!("    let bo{case} = hog__HogOptions_new({orientations}, {signed}, {cell_side}, {block_side}, {block_stride})");
        match golden {
            Ok((w, h)) => {
                println!("    assert match (try hog__HogSpec_checked_block_dimensions({cells_wide}, {cells_high}, bo{case})) {{ .Ok(t) => t.0 == {w} && t.1 == {h}, .Err(_) => false }}");
            }
            Err(text) => {
                println!("    assert match (try hog__HogSpec_checked_block_dimensions({cells_wide}, {cells_high}, bo{case})) {{ .Ok(_) => false, .Err(e) => e.value == {text:?} }}");
            }
        }
    }
    for (case, errors) in [
        vec!["one error".to_string()],
        vec!["first".to_string(), "second".to_string()],
        vec!["a".to_string(), "b".to_string(), "c".to_string()],
    ]
    .into_iter()
    .enumerate()
    {
        let golden = OsHogSpec::invalid_options_message(&errors);
        let eb: Vec<String> = errors.iter().map(|e| format!("{e:?}")).collect();
        println!("    assert hog__HogSpec_invalid_options_message([{}]) == {:?}", eb.join(", "), golden);
    }
    println!("}}");
}



mod copied_itertools_trait_ops {
    use std::marker::PhantomData;

    pub trait DedupPredicate<T> {
        // TODO replace by Fn(&T, &T)->bool once Rust supports it
        fn dedup_pair(&mut self, a: &T, b: &T) -> bool;
    }

    pub trait CoalescePredicate<Item, T> {
        fn coalesce_pair(&mut self, t: T, item: Item) -> Result<T, (T, T)>;
    }

    #[derive(Clone)]
    pub struct DedupPred2CoalescePred<DP>(pub DP);

    impl<DP, T> CoalescePredicate<T, T> for DedupPred2CoalescePred<DP>
    where
        DP: DedupPredicate<T>,
    {
        fn coalesce_pair(&mut self, t: T, item: T) -> Result<T, (T, T)> {
            if self.0.dedup_pair(&t, &item) {
                Ok(t)
            } else {
                Err((t, item))
            }
        }
    }

    #[derive(Clone, Debug)]
    pub struct DedupEq;

    impl<T: PartialEq> DedupPredicate<T> for DedupEq {
        fn dedup_pair(&mut self, a: &T, b: &T) -> bool {
            a == b
        }
    }

    #[derive(Clone, Debug)]
    pub struct DedupPredWithCount2CoalescePred<DP>(pub DP);

    impl<DP, T> CoalescePredicate<T, (usize, T)> for DedupPredWithCount2CoalescePred<DP>
    where
        DP: DedupPredicate<T>,
    {
        fn coalesce_pair(
            &mut self,
            (c, t): (usize, T),
            item: T,
        ) -> Result<(usize, T), ((usize, T), (usize, T))> {
            if self.0.dedup_pair(&t, &item) {
                Ok((c + 1, t))
            } else {
                Err(((c, t), (1, item)))
            }
        }
    }

    pub trait MapSpecialCaseFn<T> {
        type Out;
        fn call(&mut self, t: T) -> Self::Out;
    }

    pub struct MapSpecialCaseFnInto<U>(pub PhantomData<U>);

    impl<T: Into<U>, U> MapSpecialCaseFn<T> for MapSpecialCaseFnInto<U> {
        type Out = U;
        fn call(&mut self, t: T) -> Self::Out {
            t.into()
        }
    }

    pub fn coalesce<T: PartialEq>(t: T, item: T) -> Result<T, (T, T)> {
        DedupPred2CoalescePred(DedupEq).coalesce_pair(t, item)
    }

    pub fn coalesce_count<T: PartialEq>(
        count: usize,
        t: T,
        item: T,
    ) -> Result<(usize, T), ((usize, T), (usize, T))> {
        DedupPredWithCount2CoalescePred(DedupEq).coalesce_pair((count, t), item)
    }

    pub fn map_into<T: Into<U>, U>(t: T) -> U {
        MapSpecialCaseFnInto::<U>(PhantomData).call(t)
    }
}

fn print_color_conversion_tests() {
    println!("impl BaTrait_color_FromPrimitive<u16> for u8 {{");
    println!("    fn from_primitive_Component(move arg0: u16) -> u8 {{ ((arg0.to_u32() + 128u32) / 257u32).to_u8() }}");
    println!("}}");
    println!("impl BaTrait_color_FromPrimitive<u8> for u16 {{");
    println!("    fn from_primitive_Component(move arg0: u8) -> u16 {{ let x: u64 = arg0.to_u64()"); 
    println!("        (((x << 8u64) | x)).to_u16() }}");
    println!("}}");

    let conversions: &[(&str, &str, &str, &str)] = &[
        ("Luma", "", "Luma", ""),
        ("Luma", "_2", "LumaA", ""),
        ("LumaA", "", "LumaA", ""),
        ("LumaA", "_4", "Luma", ""),
        ("Rgb", "", "Rgb", ""),
        ("Rgb", "_2", "Rgba", ""),
        ("Rgb", "_3", "LumaA", ""),
        ("Rgb", "_4", "Luma", ""),
        ("Rgba", "", "Rgba", ""),
        ("Rgba", "_2", "Rgb", ""),
        ("Rgba", "_3", "LumaA", ""),
        ("Rgba", "_4", "Luma", ""),
    ];
    for (target, suffix, source, _) in conversions {
        if target != source {
            continue;
        }
        for (s, t) in [("u8", "u16"), ("u16", "u8")] {
            println!("impl BaTrait_color_FromColor<{source}<{s}>> for {target}<{t}> {{");
            println!("    fn from_color_Other(mut arg0: Self, arg1: {source}<{s}>) -> () {{");
            println!("        color__{target}_T__from_color{suffix}<{s}, {t}>(mut arg0, arg1)");
            println!("    }}");
            println!("}}");
        }
    }

    println!("test \"missing image generic color conversions\" {{");
    macro_rules! conversion_case {
        ($case:expr, $target:ident, $tt:ty, $tb:literal, $suffix:literal, $source:ident, $st:ty, $sb:literal, $input:expr, $do_into:expr) => {{
            let input = image::$source::<$st>($input);
            let expected: image::$target<$tt> = copied_color_conversions::into_color(&input);
            let input_values = format!("{:?}", input.0);
            println!(
                "    let fcin{} = {}<{}> {{ field0: {} }}",
                $case, stringify!($source), $sb, input_values
            );
            println!(
                "    let fc{} = {}<{}> {{ field0: [0; {}] }}",
                $case, stringify!($target), $tb, expected.0.len()
            );
            println!(
                "    color__{}_T__from_color{}<{}, {}>(mut fc{}, fcin{})",
                stringify!($target), $suffix, $sb, $tb, $case, $case
            );
            for (index, value) in expected.0.iter().enumerate() {
                println!("    assert fc{}.field0[{}] == {}{}", $case, index, value, $tb);
            }
            if $do_into {
                println!(
                    "    let icin{} = {}<{}> {{ field0: {} }}",
                    $case, stringify!($source), $sb, input_values
                );
                println!(
                    "    let ic{} = S_into_color<{}, {}<{}>, {}<{}>>(icin{})",
                    $case,
                    $tb,
                    stringify!($target),
                    $tb,
                    stringify!($source),
                    $sb,
                    $case
                );
                for (index, value) in expected.0.iter().enumerate() {
                    println!("    assert ic{}.field0[{}] == {}{}", $case, index, value, $tb);
                }
            }
        }};
    }
    conversion_case!(0, Luma, u16, "u16", "", Luma, u8, "u8", [17], true);
    conversion_case!(1, Luma, u8, "u8", "_2", LumaA, u16, "u16", [4112, 8224], false);
    conversion_case!(2, LumaA, u16, "u16", "", LumaA, u8, "u8", [17, 29], true);
    conversion_case!(3, LumaA, u8, "u8", "_4", Luma, u16, "u16", [4112], false);
    conversion_case!(4, Rgb, u16, "u16", "", Rgb, u8, "u8", [17, 29, 41], true);
    conversion_case!(5, Rgb, u8, "u8", "_2", Rgba, u16, "u16", [4112, 8224, 12336, 16448], false);
    conversion_case!(6, Rgb, u16, "u16", "_3", LumaA, u8, "u8", [17, 29], false);
    conversion_case!(7, Rgb, u8, "u8", "_4", Luma, u16, "u16", [4112], false);
    conversion_case!(8, Rgba, u16, "u16", "", Rgba, u8, "u8", [17, 29, 41, 53], true);
    conversion_case!(9, Rgba, u8, "u8", "_2", Rgb, u16, "u16", [4112, 8224, 12336], false);
    conversion_case!(10, Rgba, u16, "u16", "_3", LumaA, u8, "u8", [17, 29], false);
    conversion_case!(11, Rgba, u8, "u8", "_4", Luma, u16, "u16", [4112], false);
    println!("}}");

    // Reflexive conversions through the generic `to_*` bodies. The witness
    // for `T: FromPrimitive<T>` is the handwritten identity impl below,
    // matching the crate's reflexive blanket implementation.
    println!("impl BaTrait_color_FromPrimitive<u32> for u32 {{");
    println!("    fn from_primitive_Component(move arg0: u32) -> u32 {{ arg0 }}");
    println!("}}");
    println!("test \"missing image reflexive color conversions\" {{");
    use image::Pixel;
    macro_rules! emit_reflexive {
        ($case:expr, $source:ident, $target:ident, $method:ident, $input:expr, $ty:ty, $tb:literal) => {{
            let input = image::$source::<$ty>($input);
            let expected: image::$target<$ty> = input.$method();
            let input_values = format!("{:?}", input.0);
            println!(
                "    let rc{} = color__{}_T__{}<{}>({}<{}> {{ field0: {} }});",
                $case,
                stringify!($source),
                stringify!($method),
                $tb,
                stringify!($source),
                $tb,
                input_values
            );
            for (index, value) in expected.0.iter().enumerate() {
                println!("    assert rc{}.field0[{}] == {}{}", $case, index, value, $tb);
            }
        }};
    }
    emit_reflexive!(0, Luma, Rgb, to_rgb, [29], u32, "u32");
    emit_reflexive!(1, Luma, Rgba, to_rgba, [29], u32, "u32");
    emit_reflexive!(2, Luma, Luma, to_luma, [29], u32, "u32");
    emit_reflexive!(3, Luma, LumaA, to_luma_alpha, [29], u32, "u32");
    emit_reflexive!(4, LumaA, Rgb, to_rgb, [29, 41], u32, "u32");
    emit_reflexive!(5, LumaA, Rgba, to_rgba, [29, 41], u32, "u32");
    emit_reflexive!(6, LumaA, Luma, to_luma, [29, 41], u32, "u32");
    emit_reflexive!(7, LumaA, LumaA, to_luma_alpha, [29, 41], u32, "u32");
    emit_reflexive!(8, Rgb, Rgb, to_rgb, [29, 41, 53], u32, "u32");
    emit_reflexive!(9, Rgb, Rgba, to_rgba, [29, 41, 53], u32, "u32");
    emit_reflexive!(10, Rgba, Rgb, to_rgb, [29, 41, 53, 67], u32, "u32");
    emit_reflexive!(11, Rgba, Rgba, to_rgba, [29, 41, 53, 67], u32, "u32");
    println!("}}");
}

pub fn image() {
    print_color_conversion_tests();
    println!("impl BaTrait_num_traits_ToPrimitive for u8 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
    println!("}}");
    println!("impl BaTrait_num_traits_ToPrimitive for u16 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
    println!("}}");
    println!("impl BaTrait_num_traits_ToPrimitive for u32 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
    println!("}}");
    println!("impl BaTrait_num_traits_ToPrimitive for i32 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
    println!("}}");
    println!("impl BaTrait_num_traits_ToPrimitive for f64 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
    println!("}}");
    println!("impl BaTrait_num_traits_ToPrimitive for f32 {{");
    println!("    fn to_f32(arg0: Self) -> Option<f32> {{ Option<f32>.Some(arg0) }}");
    println!("}}");
    for (ty, max, min, max_i32) in [
        ("u8", "255u8", "0u8", 255i32),
        ("u16", "65535u16", "0u16", 65535i32),
        ("u32", "4294967295u32", "0u32", 2147483647i32),
        ("u64", "18446744073709551615u64", "0u64", 2147483647i32),
    ] {
        println!("impl BaTrait_num_traits_Bounded for {ty} {{");
        println!("    fn max_value() -> {ty} {{ {max} }}");
        println!("    fn min_value() -> {ty} {{ {min} }}");
        println!("}}");
        println!("impl BaTrait_num_traits_NumCast for {ty} {{");
        println!("    fn baNumCastSelf(arg0: Self) -> Option<Self> {{ .Some(arg0) }}");
        for (name, from, to) in [("FromF32", "f32", ty), ("ToF32", ty, "f32"), ("ToI32", ty, "i32")] {
            println!("    fn baNumCast{name}(arg0: {from}) -> Option<{to}> {{ BaTrait_traits_Primitive.baNumCast{name}<{ty}>(arg0) }}");
        }
        let limit = max.split_once('u').unwrap().0.parse::<u128>().unwrap() + 1;
        println!("    fn baNumCastFromF64(arg0: f64) -> Option<{ty}> {{ if arg0 > -1.0f64 && arg0 < {limit}.0f64 {{ Option<{ty}>.Some(arg0.to_{ty}()) }} else {{ Option<{ty}>.None }} }}");
        println!("    fn baNumCastFromI32(arg0: i32) -> Option<{ty}> {{ if arg0 < 0 || arg0 > {max_i32} {{ Option<{ty}>.None }} else {{ Option<{ty}>.Some(arg0.to_{ty}()) }} }}");
        println!("}}");
        if ty != "u8" && ty != "u16" {
            println!("impl BaTrait_num_traits_Zero for {ty} {{ fn is_zero(arg0: {ty}) -> bool {{ arg0 == 0{ty} }}");
            println!("    fn zero() -> {ty} {{ 0{ty} }}");
            println!("}}");
        }
    }
    for ty in ["f32", "f64"] {
        println!("impl BaTrait_num_traits_NumCast for {ty} {{");
        println!("    fn baNumCastSelf(arg0: Self) -> Option<Self> {{ .Some(arg0) }}");
        for (name, from, to) in [("FromF32", "f32", ty), ("ToF32", ty, "f32"), ("ToI32", ty, "i32")] {
            println!("    fn baNumCast{name}(arg0: {from}) -> Option<{to}> {{ BaTrait_traits_Primitive.baNumCast{name}<{ty}>(arg0) }}");
        }
        if ty == "f64" {
            println!("    fn baNumCastFromF64(arg0: f64) -> Option<f64> {{ Option<f64>.Some(arg0) }}");
        } else {
            println!("    fn baNumCastFromF64(arg0: f64) -> Option<f32> {{ Option<f32>.Some(arg0.to_f32()) }}");
        }
        println!("    fn baNumCastFromI32(arg0: i32) -> Option<{ty}> {{ Option<{ty}>.Some(arg0.to_{ty}()) }}");
        println!("}}");
        println!("impl BaTrait_num_traits_Zero for {ty} {{ fn is_zero(arg0: {ty}) -> bool {{ arg0 == 0.0{ty} }}");
        println!("    fn zero() -> {ty} {{ 0.0{ty} }}");
        println!("}}");
    }
    for (pixel, subpixel, count, has_alpha, max, zero) in [
        ("Luma<u8>", "u8", 1, false, "255u8", "0u8"),
        ("LumaA<u8>", "u8", 2, true, "255u8", "0u8"),
        ("Rgb<u8>", "u8", 3, false, "255u8", "0u8"),
        ("Rgba<u8>", "u8", 4, true, "255u8", "0u8"),
        ("Luma<u16>", "u16", 1, false, "65535u16", "0u16"),
        ("LumaA<u16>", "u16", 2, true, "65535u16", "0u16"),
        ("Rgb<u16>", "u16", 3, false, "65535u16", "0u16"),
        ("Rgba<u16>", "u16", 4, true, "65535u16", "0u16"),
    ] {
        let name = pixel.split_once('<').unwrap().0;
        println!("impl BaTrait_traits_Pixel<{subpixel}> for {pixel} {{");
        println!("    fn channels(p: Self) -> [{subpixel}] {{ p.field0[..] }}");
        println!("    fn apply(mut p: Self, f: ({subpixel}) -> {subpixel}) {{ color__{name}_T__apply<{subpixel}>(mut p, f) }}");
        println!("    fn apply2(mut p: Self, b: Self, f: ({subpixel}, {subpixel}) -> {subpixel}) {{ color__{name}_T__apply2<{subpixel}>(mut p, b, f) }}");
        println!("    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move {subpixel}, move {subpixel}) -> {subpixel}) -> Self {{ let out: Self = p.clone(); color__{name}_T__apply2<{subpixel}>(mut out, b, {{ (x: {subpixel}, y: {subpixel}) -> {subpixel} => f(x, y) }}); out }}");
        println!("    fn apply_with_alpha(mut p: Self, f: ({subpixel}) -> {subpixel}, g: ({subpixel}) -> {subpixel}) {{ color__{name}_T__apply_with_alpha<{subpixel}>(mut p, f, g) }}");
        println!("    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: ({subpixel}) -> {subpixel}, g: (move {subpixel}) -> {subpixel}) {{ color__{name}_T__apply_with_alpha<{subpixel}>(mut p, f, {{ (x: {subpixel}) -> {subpixel} => g(move x) }}) }}");
        crate::typed_traits::print_pixel_methods(pixel, subpixel);
        println!("    fn CHANNEL_COUNT() -> u8 {{ {count}u8 }}");
        println!("    fn HAS_ALPHA() -> bool {{ {has_alpha} }}");
        println!("    fn from_slice(data: [{subpixel}]) -> Self {{ color__{name}_T__from_slice<{subpixel}>(data) }}");
        println!("    fn broadcast(move arg0: {subpixel}) -> Self {{ {pixel} {{ field0: [arg0; {count}] }} }}");
        println!("    fn subpixel_DEFAULT_MAX_VALUE() -> {subpixel} {{ {max} }}");
        println!("    fn subpixel_zero() -> {subpixel} {{ {zero} }}");
        println!("    fn to_luma_alpha(arg0: Self) -> LumaA<{subpixel}> {{ assert false }}");
        println!("}}");
    }
    {
        use image::{GenericImageView, ImageBuffer, Rgba};
        let bytes = vec![1u8, 2, 3, 4, 21, 22, 23, 24, 99];
        let image = ImageBuffer::<Rgba<u8>, _>::from_raw(2, 1, bytes.clone()).unwrap();
        let buffer = "images__buffer__ImageBuffer_P__Container_";
        let params = "<u8, Rgba<u8>, Vec<u8>>";
        println!("test \"generic pixel reads with trailing storage\" {{");
        println!("    match {buffer}_from_raw{params}(2, 1, {bytes:?}) {{");
        println!("        .Some(img) => {{");
        println!("            assert {buffer}_subpixels{params}(img).len() == {}u64", image.subpixels().len());
        for x in 0..2 {
            let pixel = image.get_pixel(x, 0).0;
            let view = GenericImageView::get_pixel(&image, x, 0).0;
            let indexed = image[(x, 0)].0;
            println!("            assert {buffer}_get_pixel{params}(img, {x}, 0).field0 == {pixel:?}");
            println!("            assert {buffer}_get_pixel_2{params}(img, {x}, 0).field0 == {view:?}");
            println!("            assert {buffer}_index{params}(img, ({x}, 0)).field0 == {indexed:?}");
        }
        let dynamic = image::DynamicImage::ImageRgba8(image);
        let pixel = dynamic.get_pixel(1, 0).0;
        println!("            let dynimg = DynamicImage.ImageRgba8 {{ field0: move img }}");
        println!("            assert images__dynimage__DynamicImage_get_pixel(dynimg, 1, 0).field0 == {pixel:?}");
        println!("        }}, .None => assert false,");
        println!("    }}");
        println!("}}");
    }
    {
        use image::Pixel;
        let p = image::Rgba([1u8, 5, 19, 255]);
        let mapped = p.map(|v| 255 - v);
        let alpha = p.map_with_alpha(|v| v + 1, |v| v - 2);
        let preserved = p.map_without_alpha(|v| 255 - v);
        let paired = p.map2(&alpha, |a, b| a ^ b);
        println!("test \"generic pixel callback defaults\" {{");
        println!("    let p = Rgba<u8> {{ field0: {:?} }}", p.0);
        println!("    assert map<u8, Rgba<u8>>(move p, {{ (v: u8) -> u8 => 255u8 - v }}).field0 == {:?}", mapped.0);
        println!("    let a = map_with_alpha<u8, Rgba<u8>>(move p, {{ (v: u8) -> u8 => v + 1 }}, {{ (v: u8) -> u8 => v - 2 }})");
        println!("    assert a.field0 == {:?}", alpha.0);
        println!("    assert map_without_alpha<u8, Rgba<u8>>(p, {{ (v: u8) -> u8 => 255u8 - v }}).field0 == {:?}", preserved.0);
        println!("    assert map2<u8, Rgba<u8>>(move p, a, {{ (x: u8, y: u8) -> u8 => x ^ y }}).field0 == {:?}", paired.0);
        let mut pixel = p;
        let mut calls = 0;
        pixel.apply_without_alpha(|v| {
            calls += 1;
            v + calls
        });
        println!("    let pixel = Rgba<u8> {{ field0: {:?} }}", p.0);
        println!("    let calls: u8 = 0");
        println!("    apply_without_alpha<u8, Rgba<u8>>(mut pixel, {{ (v: u8) -> u8 => {{ calls += 1; v + calls }} }})");
        println!("    assert pixel.field0 == {:?} && calls == {calls}", pixel.0);
        println!("}}");
    }
    println!("impl BaTrait_std_ops_Deref<[u16]> for [u16] {{ fn deref(data: Self) -> [u16] {{ data }} }}");

    println!("test \"missing image invert colors\" {{");
    macro_rules! invert_case {
        ($case:expr, $color:ident, $ty:ty, $blood:literal, $larger:literal, $blur:literal, $suffix:literal, $max:expr, $values:expr) => {{
            let input = image::$color::<$ty>($values);
            let mut oracle = input;
            invert_original::Invert::invert(&mut oracle);
            let arr = blood_debug(&$values);
            println!("    let inv{} = {}<{}> {{ field0: {} }}", $case, stringify!($color), $blood, arr);
            println!("    color__{}_T__invert_2<{}>(mut inv{})", stringify!($color), $blood, $case);
            for channel in 0..oracle.0.len() {
                println!("    assert inv{}.field0[{}] == {}{}", $case, channel, oracle.0[channel], $suffix);
            }
            println!("    let ing{} = {}<{}> {{ field0: {} }}", $case, stringify!($color), $blood, arr);
            println!("    color__{}_T__invert<{}>(mut ing{})", stringify!($color), $blood, $case);
            for channel in 0..oracle.0.len() {
                println!("    assert ing{}.field0[{}] == {}{}", $case, channel, oracle.0[channel], $suffix);
            }
        }};
    }
    invert_case!(0, Luma, u8, "u8", "u32", "u32", "u8", u8::MAX, [0u8]);
    invert_case!(1, Luma, u8, "u8", "u32", "u32", "u8", u8::MAX, [255u8]);
    invert_case!(2, LumaA, u8, "u8", "u32", "u32", "u8", u8::MAX, [0u8, 77]);
    invert_case!(3, Rgb, u8, "u8", "u32", "u32", "u8", u8::MAX, [0, 128, 255]);
    invert_case!(4, Rgba, u8, "u8", "u32", "u32", "u8", u8::MAX, [0, 128, 255, 66]);
    invert_case!(5, Luma, u16, "u16", "u32", "f32", "u16", u16::MAX, [0u16]);
    invert_case!(6, LumaA, u16, "u16", "u32", "f32", "u16", u16::MAX, [65535, 77]);
    invert_case!(7, Rgb, u16, "u16", "u32", "f32", "u16", u16::MAX, [0, 32768, 65535]);
    invert_case!(8, Rgba, u16, "u16", "u32", "f32", "u16", u16::MAX, [0, 32768, 65535, 66]);
    println!("}}");

    println!("test \"missing image broadcast colors\" {{");
    macro_rules! broadcast_case {
        ($case:expr, $color:ident, $ty:ty, $blood:literal, $suffix:literal, $value:expr) => {{
            let oracle = <image::$color<$ty> as image::Pixel>::broadcast($value);
            println!("    let br{} = color__{}_T__broadcast<{}>({}{})", $case, stringify!($color), $blood, $value, $suffix);
            for channel in 0..oracle.0.len() {
                println!("    assert br{}.field0[{}] == {}{}", $case, channel, oracle.0[channel], $suffix);
            }
        }};
    }
    broadcast_case!(0, Luma, u8, "u8", "u8", 77u8);
    broadcast_case!(1, LumaA, u8, "u8", "u8", 78u8);
    broadcast_case!(2, Rgb, u8, "u8", "u8", 79u8);
    broadcast_case!(3, Rgba, u8, "u8", "u8", 80u8);
    broadcast_case!(4, Luma, u16, "u16", "u16", 300u16);
    broadcast_case!(5, LumaA, u16, "u16", "u16", 301u16);
    broadcast_case!(6, Rgb, u16, "u16", "u16", 302u16);
    broadcast_case!(7, Rgba, u16, "u16", "u16", 303u16);
    println!("}}");

    for (ty, max) in [("u8", "255u32"), ("u16", "65535u32")] {
        println!("impl BaTrait_traits_Enlargeable<u32> for {ty} {{");
        println!("    fn larger_add_assign(mut a: u32, move b: u32) -> () {{ a += b }}");
        println!("    fn larger_to_f32(a: u32) -> Option<f32> {{ Option<f32>.Some(a.to_f32()) }}");
        println!("    fn clamp_from(move arg0: u32) -> {ty} {{ if arg0 > {max} {{ {max}.to_{ty}() }} else {{ arg0.to_{ty}() }} }}");
        println!("    fn larger_add(move arg0: u32, move arg1: u32) -> u32 {{ arg0 + arg1 }}");
        println!("    fn larger_div(move arg0: u32, move arg1: u32) -> u32 {{ arg0 / arg1 }}");
        println!("    fn larger_from_Self(move arg0: {ty}) -> Option<u32> {{ Option<u32>.Some(arg0.to_u32()) }}");
        println!("    fn larger_from_Self_Larger(move arg0: u32) -> Option<{ty}> {{ if arg0 <= {max} {{ Option<{ty}>.Some(arg0.to_{ty}()) }} else {{ Option<{ty}>.None }} }}");
        println!("    fn larger_from_i32(move n: i32) -> Option<u32> {{ BaTrait_num_traits_NumCast.baNumCastFromI32<u32>(n) }}");
        println!("    fn larger_from_u64(move n: u64) -> Option<u32> {{ if n <= 4294967295u64 {{ .Some(n.to_u32()) }} else {{ .None }} }}");
        println!("    fn larger_from_u32(move arg0: u32) -> Option<u32> {{ Option<u32>.Some(arg0) }}");
        println!("    fn larger_gt(arg0: u32, arg1: u32) -> bool {{ arg0 > arg1 }}");
        println!("    fn larger_lt(arg0: u32, arg1: u32) -> bool {{ arg0 < arg1 }}");
        println!("    fn larger_mul(move arg0: u32, move arg1: u32) -> u32 {{ arg0 * arg1 }}");
        println!("    fn larger_zero() -> u32 {{ 0u32 }}");
        println!("    fn to_larger(move arg0: {ty}) -> u32 {{ arg0.to_u32() }}");
        println!("}}");
    }
    println!("impl BaTrait_traits_Enlargeable<u64> for u32 {{");
    println!("    fn larger_add_assign(mut a: u64, move b: u64) -> () {{ a += b }}");
    println!("    fn larger_to_f32(a: u64) -> Option<f32> {{ Option<f32>.Some(a.to_f32()) }}");
    println!("    fn clamp_from(move arg0: u64) -> u32 {{ if arg0 > 4294967295u64 {{ 4294967295u32 }} else {{ arg0.to_u32() }} }}");
    println!("    fn larger_add(move arg0: u64, move arg1: u64) -> u64 {{ arg0 + arg1 }}");
    println!("    fn larger_div(move arg0: u64, move arg1: u64) -> u64 {{ arg0 / arg1 }}");
    println!("    fn larger_from_Self(move arg0: u32) -> Option<u64> {{ Option<u64>.Some(arg0.to_u64()) }}");
    println!("    fn larger_from_Self_Larger(move arg0: u64) -> Option<u32> {{ if arg0 <= 4294967295u64 {{ Option<u32>.Some(arg0.to_u32()) }} else {{ Option<u32>.None }} }}");
    println!(
        "    fn larger_from_u32(move arg0: u32) -> Option<u64> {{ Option<u64>.Some(arg0.to_u64()) }}"
    );
    println!("    fn larger_from_i32(move n: i32) -> Option<u64> {{ BaTrait_num_traits_NumCast.baNumCastFromI32<u64>(n) }}");
    println!("    fn larger_from_u64(move n: u64) -> Option<u64> {{ .Some(n) }}");
    println!("    fn larger_gt(arg0: u64, arg1: u64) -> bool {{ arg0 > arg1 }}");
    println!("    fn larger_lt(arg0: u64, arg1: u64) -> bool {{ arg0 < arg1 }}");
    println!("    fn larger_mul(move arg0: u64, move arg1: u64) -> u64 {{ arg0 * arg1 }}");
    println!("    fn larger_zero() -> u64 {{ 0u64 }}");
    println!("    fn to_larger(move arg0: u32) -> u64 {{ arg0.to_u64() }}");
    println!("}}");

    println!("test \"missing image enlargeable defaults\" {{");
    for ty in ["u8", "u16", "u32", "u64", "f32", "f64"] {
        let n = if ty.starts_with('f') { "7.5" } else { "7" };
        println!("    assert BaTrait_num_traits_NumCast.baNumCastSelf<{ty}>({n}{ty}) is .Some(v) && v == {n}{ty}");
    }
    for (small, large) in [("u8", "u32"), ("u16", "u32"), ("u32", "u64")] {
        let ops = "BaTrait_traits_Enlargeable";
        println!("    assert {ops}.larger_from_i32<{small}>(move -1i32).is_none()");
        println!("    assert {ops}.larger_from_i32<{small}>(move 17i32) is .Some(v) && v == 17{large}");
        println!("    assert {ops}.larger_from_u64<{small}>(move 4294967295u64) is .Some(v) && v == 4294967295{large}");
        println!("    assert {ops}.larger_from_u64<{small}>(move 4294967296u64).is_none() == {}", large == "u32");
    }
    for n in [0u32, 17, 255, 256, u32::MAX] {
        println!("    assert clamp_from<u32, u8>(move {n}u32) == {}u8", <u8 as CopiedEnlargeable>::clamp_from(n));
    }
    for n in [0u32, 300, 65535, 65536, u32::MAX] {
        println!("    assert clamp_from<u32, u16>(move {n}u32) == {}u16", <u16 as CopiedEnlargeable>::clamp_from(n));
    }
    for n in [0u64, 300, u32::MAX as u64, u32::MAX as u64 + 1, u64::MAX] {
        println!("    assert clamp_from<u64, u32>(move {n}u64) == {}u32", <u32 as CopiedEnlargeable>::clamp_from(n));
    }
    for x in [0u16, 17, u16::MAX] {
        println!("    assert to_larger<u32, u16>(move {x}u16) == {}u32", <u16 as CopiedEnlargeable>::to_larger(x));
    }
    for x in [0u32, 17, u32::MAX] {
        println!("    assert to_larger<u64, u32>(move {x}u32) == {}u64", <u32 as CopiedEnlargeable>::to_larger(x));
    }
    for x in [0u16, 17, u16::MAX] {
        println!("    assert imageops__sample__ThumbnailSum_S__sample_val<u32, u16>(move {x}u16) == {}u32", <u32 as num::NumCast>::from(x).unwrap());
    }
    println!("}}");

    println!("test \"missing image is integer\" {{");
    fn integer_probe<T: num::NumCast + num::Zero>() -> bool {
        <T as num::NumCast>::from(0.5).unwrap().is_zero()
    }
    println!("    assert is_integer<u8>() == {}", integer_probe::<u8>());
    println!("    assert is_integer<u32>() == {}", integer_probe::<u32>());
    println!("    assert is_integer<f32>() == {}", integer_probe::<f32>());
    println!("    assert is_integer<f64>() == {}", integer_probe::<f64>());
    println!("}}");

    println!("test \"missing image thumbnail zeroed\" {{");
    let z8 = crate::missing_image_thumbnail::thumbnail_original::ThumbnailSum::<u8>::zeroed();
    println!("    let z8 = imageops__sample__ThumbnailSum_S__zeroed<u32, u8>()");
    for channel in 0..4 {
        println!("    assert z8.field0[{channel}] == {}u32", z8.0[channel]);
    }
    let z16 = crate::missing_image_thumbnail::thumbnail_original::ThumbnailSum::<u16>::zeroed();
    println!("    let z16 = imageops__sample__ThumbnailSum_S__zeroed<u32, u16>()");
    for channel in 0..4 {
        println!("    assert z16.field0[{channel}] == {}u32", z16.0[channel]);
    }
    println!("}}");

    println!("test \"missing image rgb to luma generic\" {{");
    for (r, g, b) in [
        (0u16, 0, 0),
        (65535, 65535, 65535),
        (1000, 2000, 3000),
        (65535, 0, 1),
    ] {
        println!(
            "    assert rgb_to_luma<u32, u16>(move {r}u16, move {g}u16, move {b}u16) == {}u16",
            rgb_to_luma_u16_oracle(r, g, b)
        );
    }
    for (r, g, b) in [
        (0u32, 0, 0),
        (u32::MAX, u32::MAX, u32::MAX),
        (1000, 2000, 3000),
        (u32::MAX, 0, 1),
    ] {
        let expected = rgb_to_luma_u32_oracle(r, g, b);
        println!(
            "    assert rgb_to_luma<u64, u32>(move {r}u32, move {g}u32, move {b}u32) == {expected}u32"
        );
    }
    println!("}}");

    println!("@derive(Copy)\npub struct DefaultAlphaNoPixel {{ field0: [u8; 2] }}");
    println!("@derive(Copy)\npub struct DefaultAlphaYesPixel {{ field0: [u8; 2] }}");
    println!("impl BaTrait_traits_Pixel<u8> for DefaultAlphaNoPixel {{");
    println!("    fn channels(p: Self) -> [u8] {{ p.field0[..] }}");
    println!("    fn apply(mut p: Self, f: (u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = f(p.field0[1]) }}");
    println!("    fn apply2(mut p: Self, b: Self, f: (u8, u8) -> u8) {{ p.field0[0] = f(p.field0[0], b.field0[0]); p.field0[1] = f(p.field0[1], b.field0[1]) }}");
    println!("    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {{ let out: Self = p.clone(); out.field0[0] = f(p.field0[0], b.field0[0]); out.field0[1] = f(p.field0[1], b.field0[1]); out }}");
    println!("    fn apply_with_alpha(mut p: Self, f: (u8) -> u8, g: (u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = f(p.field0[1]) }}");
    println!("    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: (u8) -> u8, g: (move u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = f(p.field0[1]) }}");
    crate::typed_traits::print_pixel_methods("DefaultAlphaNoPixel", "u8");
    println!("    fn CHANNEL_COUNT() -> u8 {{ 2 }}");
    println!("    fn HAS_ALPHA() -> bool {{ false }}");
    println!("    fn from_slice(data: [u8]) -> Self {{ assert false }}");
    println!("    fn broadcast(move arg0: u8) -> Self {{ DefaultAlphaNoPixel {{ field0: [arg0; 2] }} }}");
    println!("    fn subpixel_DEFAULT_MAX_VALUE() -> u8 {{ 255u8 }}");
    println!("    fn subpixel_zero() -> u8 {{ 0u8 }}");
    println!("    fn to_luma_alpha(arg0: Self) -> LumaA<u8> {{ assert false }}");
    println!("}}");
    println!("impl BaTrait_traits_Pixel<u8> for DefaultAlphaYesPixel {{");
    println!("    fn channels(p: Self) -> [u8] {{ p.field0[..] }}");
    println!("    fn apply(mut p: Self, f: (u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = f(p.field0[1]) }}");
    println!("    fn apply2(mut p: Self, b: Self, f: (u8, u8) -> u8) {{ p.field0[0] = f(p.field0[0], b.field0[0]); p.field0[1] = f(p.field0[1], b.field0[1]) }}");
    println!("    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {{ let out: Self = p.clone(); out.field0[0] = f(p.field0[0], b.field0[0]); out.field0[1] = f(p.field0[1], b.field0[1]); out }}");
    println!("    fn apply_with_alpha(mut p: Self, f: (u8) -> u8, g: (u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = g(p.field0[1]) }}");
    println!("    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: (u8) -> u8, g: (move u8) -> u8) {{ p.field0[0] = f(p.field0[0]); p.field0[1] = g(move p.field0[1]) }}");
    crate::typed_traits::print_pixel_methods("DefaultAlphaYesPixel", "u8");
    println!("    fn CHANNEL_COUNT() -> u8 {{ 2 }}");
    println!("    fn HAS_ALPHA() -> bool {{ true }}");
    println!("    fn from_slice(data: [u8]) -> Self {{ assert false }}");
    println!("    fn broadcast(move arg0: u8) -> Self {{ DefaultAlphaYesPixel {{ field0: [arg0; 2] }} }}");
    println!("    fn subpixel_DEFAULT_MAX_VALUE() -> u8 {{ 255u8 }}");
    println!("    fn subpixel_zero() -> u8 {{ 0u8 }}");
    println!("    fn to_luma_alpha(arg0: Self) -> LumaA<u8> {{ LumaA<u8> {{ field0: [arg0.field0[0], arg0.field0[1]] }} }}");
    println!("}}");
    println!("test \"missing image default pixel alpha\" {{");
    for (case, values) in [(0, [0u8, 0]), (1, [10, 20]), (2, [255, 255])] {
        let no = DefaultAlphaNoPixel(values);
        let yes = DefaultAlphaYesPixel(values);
        println!(
            "    let no{case} = DefaultAlphaNoPixel {{ field0: {:?} }}",
            values
        );
        println!(
            "    assert alpha<u8, DefaultAlphaNoPixel>(no{case}) == {}u8",
            <DefaultAlphaNoPixel as image::Pixel>::alpha(&no)
        );
        println!(
            "    let yes{case} = DefaultAlphaYesPixel {{ field0: {:?} }}",
            values
        );
        println!(
            "    assert alpha<u8, DefaultAlphaYesPixel>(yes{case}) == {}u8",
            <DefaultAlphaYesPixel as image::Pixel>::alpha(&yes)
        );
    }
    println!("}}");

    println!("test \"missing image hdr run marker\" {{");
    for (case, c, e) in [
        (0, [1u8, 1, 1], 0u8),
        (1, [1, 1, 1], 17),
        (2, [1, 1, 1], 255),
        (3, [1, 1, 0], 17),
        (4, [0, 1, 1], 17),
        (5, [1, 2, 1], 17),
    ] {
        let expected = rl_marker_oracle(Rgbe8PixelOracle { c, e });
        println!("    let pix{case} = Rgbe8Pixel {{ c: {:?}, e: {e}u8 }}", c);
        match expected {
            Some(value) => println!("    assert match rl_marker(pix{case}) {{ .Some(v) => v == {value}, .None => false }}"),
            None => println!("    assert match rl_marker(pix{case}) {{ .Some(_) => false, .None => true }}"),
        }
    }
    println!("}}");

    // AArch64 with NEON compiles the variant that calls MulAdd.
    if cfg!(target_arch = "aarch64") {
        for ty in ["u32", "i32"] {
            println!("impl BaTrait_num_traits_MulAdd<{ty}> for {ty} {{ fn mul_add(move arg0: {ty}, move arg1: {ty}, move arg2: {ty}) -> {ty} {{ (arg0 * arg1) + arg2 }} }}");
        }
    }
    println!("test \"missing image numeric kernels\" {{");
    for (case, value) in [(0, 0u8), (1, 255), (2, 128)] {
        println!("    assert f32_from_primitive<u8>({value}u8).to_bits() == {}", (value as f32).to_bits());
    }
    for value in [0u16, 65535, 32768] {
        println!("    assert f32_from_primitive<u16>({value}u16).to_bits() == {}", (value as f32).to_bits());
    }
    for value in [-3i32, 0, i32::MAX] {
        println!("    assert f32_from_primitive<i32>({value}).to_bits() == {}", (value as f32).to_bits());
    }
    for value in [-0.0f64, 1.5, f64::MAX] {
        println!("    assert f32_from_primitive<f64>({}).to_bits() == {}", f64_expr(value), (value as f32).to_bits());
    }
    for (acc, a, b) in [(0u32, 3u32, 4u32), (u32::MAX - 20, 2, 10), (7, 0, u32::MAX)] {
        println!("    assert multiply_accumulate({acc}u32, {a}u32, {b}u32) == {}u32", acc.wrapping_add(a.wrapping_mul(b)));
    }
    for (acc, a, b) in [(-3i32, 3, -4), (9, -2, 5)] {
        println!("    assert multiply_accumulate({acc}i32, {a}i32, {b}i32) == {}", acc + a * b);
    }
    for (a, min, max) in [(0u32, 1, 9), (5, 1, 9), (20, 1, 9)] {
        println!("    assert clamp<u32>({a}u32, {min}u32, {max}u32) == {}u32", a.clamp(min, max));
    }
    for (a, min, max) in [(-5i32, -1, 9), (5, -1, 9), (20, -1, 9)] {
        println!("    assert clamp<i32>({a}, {min}, {max}) == {}", a.clamp(min, max));
    }
    for (a, min, max) in [(f64::NAN, -1.0, 9.0), (-5.0, -1.0, 9.0), (20.0, -1.0, 9.0)] {
        let expected = if a < min { min } else if a > max { max } else { a };
        println!("    assert clamp<f64>({}, {}, {}).to_bits() == {}", f64_expr(a), f64_expr(min), f64_expr(max), expected.to_bits());
    }
    println!("}}");

    println!("test \"missing image buffer layout functions\" {{");
    for (pixel, subpixel, container, channels, suffix) in [
        ("Luma<u8>", "u8", "[u8]", 1usize, "u8"),
        ("Rgb<u8>", "u8", "[u8]", 3, "u8"),
        ("Luma<u16>", "u16", "[u16]", 1, "u16"),
        ("Rgb<u16>", "u16", "[u16]", 3, "u16"),
    ] {
        let target = if subpixel == "u8" { "[u8]" } else { "[u16]" };
        for (case, width, height) in [(0u32, 0u32, 0u32), (1, 2, 3), (2, u32::MAX, 2), (3, 46341, 46341)] {
            let expected = (channels as u64).checked_mul(width as u64).and_then(|x| x.checked_mul(height as u64));
            let call = format!("images__buffer__ImageBuffer_P__Container__image_buffer_len<{subpixel}, {pixel}, {container}>({width}u32, {height}u32)");
            match expected {
                Some(value) => println!("    assert match {call} {{ .Some(v) => v == {value}, .None => false }}"),
                None => println!("    assert match {call} {{ .Some(_) => false, .None => true }}"),
            }
            for len in [0u64, expected.unwrap_or(0).saturating_sub(1), expected.unwrap_or(0), u64::MAX] {
                let fits = expected.is_some_and(|minimum| minimum <= len);
                println!(
                    "    assert images__buffer__ImageBuffer_P__Container__check_image_fits<{subpixel}, {pixel}, {container}>({width}u32, {height}u32, {len}) == {fits}"
                );
            }
        }
    }
    let srgb = "CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }";
    for (case, pixel, subpixel, container, channels, width, height, x, y, data) in [
        (0, "Luma<u8>", "u8", "[u8]", 1u64, 4u32, 3u32, 2u32, 1u32, "[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]"),
        (1, "Rgb<u8>", "u8", "[u8]", 3, 2, 2, 1, 1, "[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]"),
        (2, "Luma<u16>", "u16", "[u16]", 1, 4, 3, 2, 1, "[1u16, 2u16, 3u16, 4u16, 5u16, 6u16, 7u16, 8u16, 9u16, 10u16, 11u16, 12u16]"),
    ] {
        let target = container;
        let min_index = ((y as u64 * width as u64) + x as u64) * channels;
        println!("    let buf{case} = ImageBuffer<{pixel}, {container}> {{ width: {width}u32, height: {height}u32, color: {srgb}, data: {data}, _phantom: () }}");
        println!("    let pi{case} = images__buffer__ImageBuffer_P__Container__pixel_indices_unchecked<{subpixel}, {pixel}, {container}>(buf{case}, {x}u32, {y}u32)");
        println!("    assert pi{case}.0 == {min_index} && pi{case}.1 == {}", min_index + channels);
        println!("    let sl{case} = images__buffer__ImageBuffer_P__Container__sample_layout<{subpixel}, {pixel}, {container}>(buf{case})");
        let width_stride = channels;
        let height_stride = width as u64 * width_stride;
        println!("    assert sl{case}.channels == {channels}u8 && sl{case}.channel_stride == 1 && sl{case}.width_stride == {width_stride} && sl{case}.height_stride == {height_stride} && sl{case}.width == {width}u32 && sl{case}.height == {height}u32");
    }
    println!("}}");

    println!("test \"missing image buffer clone flat indices\" {{");
    let data8 = (1u8..=12).collect::<Vec<_>>();
    let oracle8 = image::ImageBuffer::<image::Luma<u8>, Vec<u8>>::from_raw(4, 3, data8.clone()).unwrap();
    let cloned8 = oracle8.clone();
    println!("    let cb0: ImageBuffer<Luma<u8>, [u8; 12]> = ImageBuffer<Luma<u8>, [u8; 12]> {{ width: 4u32, height: 3u32, color: {srgb}, data: {:?}, _phantom: () }}", data8);
    println!("    let cl0 = images__buffer__ImageBuffer_P__Container__clone<Luma<u8>, [u8; 12]>(cb0)");
    println!("    assert cl0.width == {}u32 && cl0.height == {}u32 && cl0.data == {:?}", cloned8.width(), cloned8.height(), cloned8.as_raw());
    let flat8 = oracle8.into_flat_samples();
    println!("    let fb0 = ImageBuffer<Luma<u8>, [u8]> {{ width: 4u32, height: 3u32, color: {srgb}, data: {:?}, _phantom: () }}", data8);
    println!("    let fs0 = images__buffer__ImageBuffer_P__Container__into_flat_samples<u8, Luma<u8>, [u8]>(fb0)");
    println!("    assert fs0.samples == {:?}", flat8.samples);
    println!("    assert fs0.layout.channels == {}u8 && fs0.layout.channel_stride == {} && fs0.layout.width_stride == {} && fs0.layout.height_stride == {} && fs0.layout.width == {}u32 && fs0.layout.height == {}u32", flat8.layout.channels, flat8.layout.channel_stride, flat8.layout.width_stride, flat8.layout.height_stride, flat8.layout.width, flat8.layout.height);
    println!("    assert match fs0.color_hint {{ .Some(_) => false, .None => true }}");

    #[derive(Clone, Copy)]
    struct IndexProbe<P: image::Pixel> {
        width: u32,
        height: u32,
        pixel: std::marker::PhantomData<P>,
    }
    impl<P: image::Pixel> IndexProbe<P> {
        fn pixel_indices(&self, x: u32, y: u32) -> Option<std::ops::Range<usize>> {
            if x >= self.width || y >= self.height {
                return None;
            }
            Some(self.pixel_indices_unchecked(x, y))
        }
        fn pixel_indices_unchecked(&self, x: u32, y: u32) -> std::ops::Range<usize> {
            let no_channels = <P as image::Pixel>::CHANNEL_COUNT as usize;
            let min_index = (y as usize * self.width as usize + x as usize) * no_channels;
            min_index..min_index + no_channels
        }
    }
    for (case, width, height, x, y) in [(0usize, 4u32, 3u32, 2u32, 1u32), (1, 4, 3, 4, 1), (2, 4, 3, 0, 3)] {
        let probe = IndexProbe::<image::Luma<u8>> { width, height, pixel: std::marker::PhantomData };
        let expected = probe.pixel_indices(x, y);
        println!("    let ib{case} = ImageBuffer<Luma<u8>, [u8]> {{ width: {width}u32, height: {height}u32, color: {srgb}, data: {:?}, _phantom: () }}", data8);
        match expected {
            Some(range) => println!("    assert match images__buffer__ImageBuffer_P__Container__pixel_indices<u8, Luma<u8>, [u8]>(ib{case}, {x}u32, {y}u32) {{ .Some(v) => v.0 == {} && v.1 == {}, .None => false }}", range.start, range.end),
            None => println!("    assert match images__buffer__ImageBuffer_P__Container__pixel_indices<u8, Luma<u8>, [u8]>(ib{case}, {x}u32, {y}u32) {{ .Some(_) => false, .None => true }}"),
        }
    }
    println!("}}");

    println!("test \"stdmethods limits reserve free usize\" {{");
    for (case, (initial_max, ops)) in [
        (None, vec![(100u64, true), (50, false), (u64::MAX, true)]),
        (Some(1000u64), vec![(400, true), (600, true), (1, true)]),
        (Some(1000u64), vec![(1001, true)]),
        (Some(1000u64), vec![(1000, true), (0, true), (1, true)]),
        (Some(500u64), vec![(200, true), (100, false), (250, true), (50, false), (51, true)]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut oracle = image::Limits::no_limits();
        oracle.max_alloc = initial_max;
        let init_b = match initial_max {
            Some(v) => format!("Option<u64>.Some({v})"),
            None => "Option<u64>.None".to_string(),
        };
        println!("    let lm{case}: Limits = Limits {{ max_image_width: Option<u32>.None, max_image_height: Option<u32>.None, max_alloc: {init_b} }}");
        let mut opcount = 0usize;
        for (amount, is_reserve) in ops {
            let outcome = if is_reserve {
                oracle.reserve_usize(amount as usize).map_err(|_| ())
            } else {
                oracle.free_usize(amount as usize);
                Ok(())
            };
            let blood_call = if is_reserve {
                format!("io__limits__Limits_reserve_usize(mut lm{case}, {amount})")
            } else {
                format!("io__limits__Limits_free_usize(mut lm{case}, {amount})")
            };
            if is_reserve {
                match outcome {
                    Ok(()) => {
                        println!("    let lo{case}_{opcount} = try {blood_call}");
                        println!("    assert lo{case}_{opcount}.is_ok()");
                    }
                    Err(()) => {
                        println!("    assert match (try {blood_call}) {{ .Ok(_) => false, .Err(_) => true }}");
                    }
                }
            } else {
                println!("    {blood_call}");
            }
            opcount += 1;
        }
        match oracle.max_alloc {
            Some(v) => println!("    assert match lm{case}.max_alloc {{ .Some(v) => v == {v}, .None => false }}"),
            None => println!("    assert lm{case}.max_alloc.is_none()"),
        }
    }
    println!("}}");

    println!("test \"stdmethods gif inner dimensions\" {{");
    for (width, height) in [(100u32, 100u32), (65535, 65535), (65536, 100), (u32::MAX, 1), (0, 0), (1, 65536)] {
        let golden = gif_inner_original::inner_dimensions(width, height);
        match golden {
            Some((w, h)) => {
                println!("    assert match inner_dimensions({width}u32, {height}u32) {{ .Some(t) => t.0 == {w}u16 && t.1 == {h}u16, .None => false }}");
            }
            None => {
                println!("    assert inner_dimensions({width}u32, {height}u32).is_none()");
            }
        }
    }
    println!("}}");

    println!("test \"stdmethods cicp create output\" {{");
    for (case, (type_name, fill, pixels, layout, layout_b)) in [
        ("u8", 0u8 as u64, 4usize, cicp_original::LayoutWithColor::Rgb, ".Rgb"),
        ("u8", 0, 0, cicp_original::LayoutWithColor::Rgba, ".Rgba"),
        ("u8", 0, 7, cicp_original::LayoutWithColor::Luma, ".Luma"),
        ("u8", 0, 3, cicp_original::LayoutWithColor::LumaAlpha, ".LumaAlpha"),
        ("u16", 0, 5, cicp_original::LayoutWithColor::Rgb, ".Rgb"),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = fill;
        let mut oracle_u8: Vec<u8> = vec![99; 2];
        let mut oracle_u16: Vec<u16> = vec![99; 2];
        let channels = match layout {
            cicp_original::LayoutWithColor::Rgb => 3,
            cicp_original::LayoutWithColor::Rgba => 4,
            cicp_original::LayoutWithColor::Luma => 1,
            cicp_original::LayoutWithColor::LumaAlpha => 2,
        };
        let expected_len = pixels * channels;
        if type_name == "u8" {
            cicp_original::CicpRgbCopy::create_output(&mut oracle_u8, pixels, layout);
            println!("    let co{case}: Vec<u8> = [99u8, 99u8]");
            println!("    metadata__cicp__CicpRgb_create_output<u8>(mut co{case}, {pixels}, LayoutWithColor{layout_b})");
        } else {
            cicp_original::CicpRgbCopy::create_output(&mut oracle_u16, pixels, layout);
            println!("    let co{case}: Vec<u16> = [99u16, 99u16]");
            println!("    metadata__cicp__CicpRgb_create_output<u16>(mut co{case}, {pixels}, LayoutWithColor{layout_b})");
        }
        println!("    assert co{case}.len() == {}u64", if type_name == "u8" { oracle_u8.len() } else { oracle_u16.len() } );
        let (vals, is8) = if type_name == "u8" {
            (oracle_u8.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>(), true)
        } else {
            (oracle_u16.iter().map(|v| format!("{v}u16")).collect::<Vec<_>>(), false)
        };
        let _ = is8;
        for (i, v) in vals.iter().enumerate().take(12) {
            println!("    assert co{case}[{i}] == {v}");
        }
        let _ = expected_len;
    }
    println!("}}");

    println!("test \"stdmethods pixels size hint\" {{");
    {
        use image::GenericImageView;
        #[derive(Clone, Copy)]
        struct SizeView { w: u32, h: u32 }
        impl image::GenericImageView for SizeView {
            type Pixel = image::Rgba<u8>;
            fn dimensions(&self) -> (u32, u32) { (self.w, self.h) }
            fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel { image::Rgba([x as u8, y as u8, 0, 255]) }
        }
        for (case, (w, h, consume)) in [(2u32, 2u32, 0usize), (2, 2, 1), (2, 2, 4), (0, 4, 0), (3, 1, 2), (1, 1, 1)]
            .into_iter().enumerate()
        {
            let view = SizeView { w, h };
            let mut oracle = view.pixels();
            for _ in 0..consume { oracle.next(); }
            let (low, high) = oracle.size_hint();
            println!("    let shv{case} = TestView {{ w: {w}, h: {h} }}");
            println!("    let shi{case} = pixels<Rgba<u8>, TestView>(shv{case})");
            for step in 0..consume {
                println!("    let shn{case}_{step} = images__generic_image__Pixels_____I__next<Rgba<u8>, TestView>(mut shi{case})");
            }
            println!("    let shr{case} = images__generic_image__Pixels_____I__size_hint<TestView>(shi{case})");
            match high {
                Some(hi) => println!("    assert shr{case}.0 == {low} && match shr{case}.1 {{ .Some(v) => v == {hi}, .None => false }}"),
                None => println!("    assert shr{case}.0 == {low} && shr{case}.1.is_none()"),
            }
        }
    }
    println!("}}");
}

pub fn log() {
    use log::{Log, Metadata, Level};
    #[derive(Clone, Copy)]
    struct TargetLogger;
    impl Log for TargetLogger {
        fn enabled(&self, metadata: &Metadata) -> bool { metadata.target() == "core" }
        fn log(&self, record: &log::Record) {
            assert_eq!(record.target(), "café");
            assert_eq!(record.module_path(), Some("水"));
            assert_eq!(record.args().as_str(), Some("literal 🦀"));
            assert_eq!(record.args().to_string(), "literal 🦀");
        }
        fn flush(&self) {}
    }
    #[derive(Clone, Copy)]
    struct ErrorLogger;
    impl Log for ErrorLogger {
        fn enabled(&self, metadata: &Metadata) -> bool { metadata.level() == Level::Error }
        fn log(&self, record: &log::Record) {
            assert_eq!(record.level(), Level::Error);
            assert_eq!(record.line(), Some(433));
            assert_eq!(record.args().as_str(), Some(""));
            assert_eq!(record.args().to_string(), "");
        }
        fn flush(&self) {}
    }
    println!("@derive(Copy)");
    println!("pub struct TargetLogger {{  }}");
    println!("impl BaTrait_Log for TargetLogger {{");
    println!("    fn enabled(arg0: Self, arg1: Metadata) -> bool {{ arg1.target == \"core\" }}");
    println!("    fn log(arg0: Self, record: Record) -> () {{");
    println!("        assert Record__a__target(record) == \"café\"");
    println!("        assert Record__a__module_path(record) == Option<str>.Some(\"水\")");
    println!("        assert (Record__a__args(record).literal) == Option<str>.Some(\"literal 🦀\")");
    println!("        assert (Record__a__args(record).text) == \"literal 🦀\"");
    println!("    }}");
    println!("    fn flush(arg0: Self) -> () {{ () }}");
    println!("}}");
    println!("@derive(Copy)");
    println!("pub struct ErrorLogger {{  }}");
    println!("impl BaTrait_Log for ErrorLogger {{");
    println!("    fn enabled(arg0: Self, arg1: Metadata) -> bool {{ match arg1.level {{ .Error => true, _ => false }} }}");
    println!("    fn log(arg0: Self, record: Record) -> () {{");
    println!("        assert match Record__a__level(record) {{ .Error => true, _ => false }}");
    println!("        assert Record__a__line(record) == Option<u32>.Some(433u32)");
    println!("        assert (Record__a__args(record).literal) == Option<str>.Some(\"\")");
    println!("        assert (Record__a__args(record).text) == \"\"");
    println!("    }}");
    println!("    fn flush(arg0: Self) -> () {{ () }}");
    println!("}}");
    println!("test \"missing log reference forwarding\" {{");
    for (case, level, target) in [
        (0, Level::Error, "core"),
        (1, Level::Warn, "other"),
        (2, Level::Info, "core"),
        (3, Level::Debug, ""),
        (4, Level::Trace, "core"),
    ] {
        let metadata = Metadata::builder().level(level).target(target).build();
        let custom = TargetLogger;
        let error = ErrorLogger;
        let custom_expected = <&TargetLogger as Log>::enabled(&&custom, &metadata);
        let error_expected = <&ErrorLogger as Log>::enabled(&&error, &metadata);
        let target_enabled = log::__private_api::enabled(custom, level, target);
        let error_enabled = log::__private_api::enabled(error, level, target);
        println!("    assert enabled<TargetLogger>(TargetLogger {{}}, Level.{level:?}, \"{target}\") == {target_enabled}");
        println!("    assert enabled<ErrorLogger>(ErrorLogger {{}}, Level.{level:?}, \"{target}\") == {error_enabled}");
        println!("    let meta{case} = Metadata {{ level: Level.{level:?}, target: \"{target}\" }}");
        println!("    assert _T_enabled<TargetLogger>(TargetLogger {{  }}, meta{case}) == {custom_expected}");
        println!("    assert _T_enabled<ErrorLogger>(ErrorLogger {{  }}, meta{case}) == {error_expected}");
    }
    println!("    _T_flush<TargetLogger>(TargetLogger {{  }})");
    println!("    _T_flush<ErrorLogger>(ErrorLogger {{  }})");
    println!("}}");

    let mut builder = log::Record::builder();
    let first = builder
        .level(Level::Info)
        .target("café")
        .module_path(Some("水"))
        .args(format_args!("literal 🦀"))
        .build();
    let second = builder
        .level(Level::Error)
        .target("core")
        .line(Some(433))
        .args(format_args!(""))
        .build();
    <&TargetLogger as Log>::log(&&TargetLogger, &first);
    <&ErrorLogger as Log>::log(&&ErrorLogger, &second);
    println!("test \"reference log dispatch preserves earlier record snapshots\" {{");
    println!("    let b = Record__a__builder()");
    println!("    let info = RecordBuilder__a__level(mut b, Level.Info)");
    println!("    let name = RecordBuilder__a__target(mut b, \"café\")");
    println!("    let path = RecordBuilder__a__module_path(mut b, Option<str>.Some(\"水\"))");
    println!("    let args = RecordBuilder__a__args(mut b, BaFmtArguments {{ text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") }})");
    println!("    let first = RecordBuilder__a__build(b)");
    println!("    let error = RecordBuilder__a__level(mut b, Level.Error)");
    println!("    let core_target = RecordBuilder__a__target(mut b, \"core\")");
    println!("    let line = RecordBuilder__a__line(mut b, Option<u32>.Some(433u32))");
    println!("    let empty_args = RecordBuilder__a__args(mut b, BaFmtArguments {{ text: \"\", literal: Option<str>.Some(\"\") }})");
    println!("    let second = RecordBuilder__a__build(b)");
    println!("    _T_log<TargetLogger>(TargetLogger {{}}, first)");
    println!("    _T_log<ErrorLogger>(ErrorLogger {{}}, second)");
    println!("    assert Record__a__target(first) == {:?}", first.target());
    println!("    assert Record__a__target(second) == {:?}", second.target());
    println!("    assert (Record__a__args(first).literal) == Option<str>.Some({:?})", first.args().as_str().unwrap());
    println!("    assert (Record__a__args(first).text) == {:?}", first.args().to_string());
    println!("    assert (Record__a__args(second).literal) == Option<str>.Some({:?})", second.args().as_str().unwrap());
    println!("    assert (Record__a__args(second).text) == {:?}", second.args().to_string());
    println!("}}");

    thread_local! {
        static EXPECTED_TUPLE_FILE: std::cell::Cell<Option<&'static str>> = std::cell::Cell::new(None);
        static EXPECTED_TUPLE_LINE: std::cell::Cell<Option<u32>> = std::cell::Cell::new(None);
    }
    struct TupleLogger;
    impl Log for TupleLogger {
        fn enabled(&self, _metadata: &Metadata) -> bool { true }
        fn log(&self, record: &log::Record) {
            assert_eq!(record.level(), Level::Info);
            assert_eq!(record.target(), "café");
            assert_eq!(record.module_path(), Some("水"));
            assert_eq!(record.args().as_str(), Some("literal 🦀"));
            assert_eq!(record.args().to_string(), "literal 🦀");
            assert_eq!(record.file(), EXPECTED_TUPLE_FILE.with(|value| value.get()));
            assert_eq!(record.line(), EXPECTED_TUPLE_LINE.with(|value| value.get()));
        }
        fn flush(&self) {}
    }
    let location = log::__private_api::loc();
    EXPECTED_TUPLE_FILE.with(|value| value.set(Some(location.file())));
    EXPECTED_TUPLE_LINE.with(|value| value.set(Some(location.line())));
    let mut tuple = ("wrong", "wrong", location);
    tuple.0 = "café";
    tuple.1 = "水";
    let mut log_effects = 0u32;
    log::__private_api::log(
        { log_effects = log_effects * 10 + 1; TupleLogger },
        { log_effects = log_effects * 10 + 2; format_args!("literal 🦀") },
        Level::Info,
        &{ log_effects = log_effects * 10 + 3; tuple },
        { log_effects = log_effects * 10 + 4; () },
    );
    assert_eq!(log_effects, 1234);

    println!("@derive(Copy)");
    println!("pub struct TupleLogger {{  }}");
    println!("impl BaTrait_Log for TupleLogger {{");
    println!("    fn enabled(arg0: Self, arg1: Metadata) -> bool {{ true }}");
    println!("    fn log(arg0: Self, record: Record) -> () {{");
    println!("        assert match Record__a__level(record) {{ .Info => true, _ => false }}");
    println!("        assert Record__a__target(record) == \"café\"");
    println!("        assert Record__a__module_path(record) == Option<str>.Some(\"水\")");
    println!("        assert Record__a__file(record) == Option<str>.Some({:?})", location.file());
    println!("        assert Record__a__line(record) == Option<u32>.Some({}u32)", location.line());
    println!("        assert (Record__a__args(record).literal) == Option<str>.Some(\"literal 🦀\")");
    println!("        assert (Record__a__args(record).text) == \"literal 🦀\"");
    println!("    }}");
    println!("    fn flush(arg0: Self) -> () {{ () }}");
    println!("}}");
    println!("test \"private log tuple mutation literal args and ordered effects\" {{");
    println!(
        "    let tuple = (\"wrong\", \"wrong\", BaLocation {{ file: {:?}, line: {}u32, column: {}u32 }})",
        location.file(),
        location.line(),
        location.column(),
    );
    for line in [
        "    tuple.0 = \"café\"",
        "    tuple.1 = \"水\"",
        "    let effects = 0u32",
        "    log<(), TupleLogger>(",
        "        { effects = effects * 10u32 + 1u32; TupleLogger {} },",
        "        { effects = effects * 10u32 + 2u32; BaFmtArguments { text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") } },",
        "        Level.Info,",
        "        { effects = effects * 10u32 + 3u32; tuple },",
        "        { effects = effects * 10u32 + 4u32; () }",
        "    )",
        "    assert effects == 1234u32",
        "    let msg = BaFmtArguments { text: \"literal 🦀\", literal: Option<str>.Some(\"literal 🦀\") }",
        "    log_impl<TupleLogger>(TupleLogger {}, msg, Level.Info, tuple, Option<[(str, str)]>.None)",
    ] {
        println!("{line}");
    }
    println!("}}");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MiniJsonCode {
    EofWhileParsingList,
    EofWhileParsingObject,
    EofWhileParsingValue,
    ExpectedColon,
    ExpectedSomeIdent,
    InvalidNumber,
    NumberOutOfRange,
    TrailingComma,
    TrailingCharacters,
}

#[derive(Clone, Copy, Debug)]
struct MiniJsonError {
    code: MiniJsonCode,
    line: usize,
    column: usize,
}

static POW10: [f64; 309] = [
    1e000, 1e001, 1e002, 1e003, 1e004, 1e005, 1e006, 1e007, 1e008, 1e009, //
    1e010, 1e011, 1e012, 1e013, 1e014, 1e015, 1e016, 1e017, 1e018, 1e019, //
    1e020, 1e021, 1e022, 1e023, 1e024, 1e025, 1e026, 1e027, 1e028, 1e029, //
    1e030, 1e031, 1e032, 1e033, 1e034, 1e035, 1e036, 1e037, 1e038, 1e039, //
    1e040, 1e041, 1e042, 1e043, 1e044, 1e045, 1e046, 1e047, 1e048, 1e049, //
    1e050, 1e051, 1e052, 1e053, 1e054, 1e055, 1e056, 1e057, 1e058, 1e059, //
    1e060, 1e061, 1e062, 1e063, 1e064, 1e065, 1e066, 1e067, 1e068, 1e069, //
    1e070, 1e071, 1e072, 1e073, 1e074, 1e075, 1e076, 1e077, 1e078, 1e079, //
    1e080, 1e081, 1e082, 1e083, 1e084, 1e085, 1e086, 1e087, 1e088, 1e089, //
    1e090, 1e091, 1e092, 1e093, 1e094, 1e095, 1e096, 1e097, 1e098, 1e099, //
    1e100, 1e101, 1e102, 1e103, 1e104, 1e105, 1e106, 1e107, 1e108, 1e109, //
    1e110, 1e111, 1e112, 1e113, 1e114, 1e115, 1e116, 1e117, 1e118, 1e119, //
    1e120, 1e121, 1e122, 1e123, 1e124, 1e125, 1e126, 1e127, 1e128, 1e129, //
    1e130, 1e131, 1e132, 1e133, 1e134, 1e135, 1e136, 1e137, 1e138, 1e139, //
    1e140, 1e141, 1e142, 1e143, 1e144, 1e145, 1e146, 1e147, 1e148, 1e149, //
    1e150, 1e151, 1e152, 1e153, 1e154, 1e155, 1e156, 1e157, 1e158, 1e159, //
    1e160, 1e161, 1e162, 1e163, 1e164, 1e165, 1e166, 1e167, 1e168, 1e169, //
    1e170, 1e171, 1e172, 1e173, 1e174, 1e175, 1e176, 1e177, 1e178, 1e179, //
    1e180, 1e181, 1e182, 1e183, 1e184, 1e185, 1e186, 1e187, 1e188, 1e189, //
    1e190, 1e191, 1e192, 1e193, 1e194, 1e195, 1e196, 1e197, 1e198, 1e199, //
    1e200, 1e201, 1e202, 1e203, 1e204, 1e205, 1e206, 1e207, 1e208, 1e209, //
    1e210, 1e211, 1e212, 1e213, 1e214, 1e215, 1e216, 1e217, 1e218, 1e219, //
    1e220, 1e221, 1e222, 1e223, 1e224, 1e225, 1e226, 1e227, 1e228, 1e229, //
    1e230, 1e231, 1e232, 1e233, 1e234, 1e235, 1e236, 1e237, 1e238, 1e239, //
    1e240, 1e241, 1e242, 1e243, 1e244, 1e245, 1e246, 1e247, 1e248, 1e249, //
    1e250, 1e251, 1e252, 1e253, 1e254, 1e255, 1e256, 1e257, 1e258, 1e259, //
    1e260, 1e261, 1e262, 1e263, 1e264, 1e265, 1e266, 1e267, 1e268, 1e269, //
    1e270, 1e271, 1e272, 1e273, 1e274, 1e275, 1e276, 1e277, 1e278, 1e279, //
    1e280, 1e281, 1e282, 1e283, 1e284, 1e285, 1e286, 1e287, 1e288, 1e289, //
    1e290, 1e291, 1e292, 1e293, 1e294, 1e295, 1e296, 1e297, 1e298, 1e299, //
    1e300, 1e301, 1e302, 1e303, 1e304, 1e305, 1e306, 1e307, 1e308,
];

macro_rules! mini_overflow {
    ($a:ident * 10 + $b:ident, $c:expr) => {
        match $c {
            c => $a >= c / 10 && ($a > c / 10 || $b > c % 10),
        }
    };
}

#[derive(Clone, Copy, Debug)]
enum MiniNumber {
    F64(f64),
    U64(u64),
    I64(i64),
}

struct MiniJson<R> {
    read: R,
}

impl<'de, R: serde_json::de::Read<'de>> MiniJson<R> {
    fn error(&self, code: MiniJsonCode) -> MiniJsonError {
        let position = self.read.position();
        MiniJsonError { code, line: position.line, column: position.column }
    }

    fn peek_error(&self, code: MiniJsonCode) -> MiniJsonError {
        let position = self.read.peek_position();
        MiniJsonError { code, line: position.line, column: position.column }
    }

    fn peek_or_null(&mut self) -> Result<u8, MiniJsonError> {
        Ok(self.read.peek().unwrap().unwrap_or(b'\0'))
    }

    fn next_char_or_null(&mut self) -> Result<u8, MiniJsonError> {
        Ok(self.read.next().unwrap().unwrap_or(b'\0'))
    }

    fn parse_whitespace(&mut self) -> Result<Option<u8>, MiniJsonError> {
        loop {
            match self.read.peek().unwrap() {
                Some(b' ' | b'\n' | b'\t' | b'\r') => self.read.discard(),
                other => return Ok(other),
            }
        }
    }

    fn parse_ident(&mut self, ident: &[u8]) -> Result<(), MiniJsonError> {
        for expected in ident {
            match self.read.next().unwrap() {
                None => return Err(self.error(MiniJsonCode::EofWhileParsingValue)),
                Some(next) if next != *expected => return Err(self.error(MiniJsonCode::ExpectedSomeIdent)),
                Some(_) => (),
            }
        }
        Ok(())
    }

    fn parse_object_colon(&mut self) -> Result<(), MiniJsonError> {
        match self.parse_whitespace()? {
            Some(b':') => {
                self.read.discard();
                Ok(())
            }
            Some(_) => Err(self.peek_error(MiniJsonCode::ExpectedColon)),
            None => Err(self.peek_error(MiniJsonCode::EofWhileParsingObject)),
        }
    }

    fn end_seq(&mut self) -> Result<(), MiniJsonError> {
        match self.parse_whitespace()? {
            Some(b']') => {
                self.read.discard();
                Ok(())
            }
            Some(b',') => {
                self.read.discard();
                match self.parse_whitespace() {
                    Ok(Some(b']')) => Err(self.peek_error(MiniJsonCode::TrailingComma)),
                    _ => Err(self.peek_error(MiniJsonCode::TrailingCharacters)),
                }
            }
            Some(_) => Err(self.peek_error(MiniJsonCode::TrailingCharacters)),
            None => Err(self.peek_error(MiniJsonCode::EofWhileParsingList)),
        }
    }

    fn end_map(&mut self) -> Result<(), MiniJsonError> {
        match self.parse_whitespace()? {
            Some(b'}') => {
                self.read.discard();
                Ok(())
            }
            Some(b',') => Err(self.peek_error(MiniJsonCode::TrailingComma)),
            Some(_) => Err(self.peek_error(MiniJsonCode::TrailingCharacters)),
            None => Err(self.peek_error(MiniJsonCode::EofWhileParsingObject)),
        }
    }

    fn parse_any_number(&mut self, positive: bool) -> Result<MiniNumber, MiniJsonError> {
        self.parse_integer(positive)
    }

    fn parse_integer(&mut self, positive: bool) -> Result<MiniNumber, MiniJsonError> {
        let next = match self.read.next().unwrap() {
            Some(b) => b,
            None => {
                return Err(self.error(MiniJsonCode::EofWhileParsingValue));
            }
        };

        match next {
            b'0' => {
                // There can be only one leading '0'.
                match self.peek_or_null()? {
                    b'0'..=b'9' => Err(self.peek_error(MiniJsonCode::InvalidNumber)),
                    _ => self.parse_number(positive, 0),
                }
            }
            c @ b'1'..=b'9' => {
                let mut significand = (c - b'0') as u64;

                loop {
                    match self.peek_or_null()? {
                        c @ b'0'..=b'9' => {
                            let digit = (c - b'0') as u64;

                            // We need to be careful with overflow. If we can,
                            // try to keep the number as a `u64` until we grow
                            // too large. At that point, switch to parsing the
                            // value as a `f64`.
                            if mini_overflow!(significand * 10 + digit, u64::MAX) {
                                return Ok(MiniNumber::F64(self.parse_long_integer(positive, significand)?));
                            }

                            self.read.discard();
                            significand = significand * 10 + digit;
                        }
                        _ => {
                            return self.parse_number(positive, significand);
                        }
                    }
                }
            }
            _ => Err(self.error(MiniJsonCode::InvalidNumber)),
        }
    }

    fn parse_number(&mut self, positive: bool, significand: u64) -> Result<MiniNumber, MiniJsonError> {
        Ok(match self.peek_or_null()? {
            b'.' => MiniNumber::F64(self.parse_decimal(positive, significand, 0)?),
            b'e' | b'E' => MiniNumber::F64(self.parse_exponent(positive, significand, 0)?),
            _ => {
                if positive {
                    MiniNumber::U64(significand)
                } else {
                    let neg = (significand as i64).wrapping_neg();

                    // Convert into a float if we underflow, or on `-0`.
                    if neg >= 0 {
                        MiniNumber::F64(-(significand as f64))
                    } else {
                        MiniNumber::I64(neg)
                    }
                }
            }
        })
    }

    fn parse_decimal(
        &mut self,
        positive: bool,
        mut significand: u64,
        exponent_before_decimal_point: i32,
    ) -> Result<f64, MiniJsonError> {
        self.read.discard();

        let mut exponent_after_decimal_point = 0;
        while let c @ b'0'..=b'9' = self.peek_or_null()? {
            let digit = (c - b'0') as u64;

            if mini_overflow!(significand * 10 + digit, u64::MAX) {
                let exponent = exponent_before_decimal_point + exponent_after_decimal_point;
                return self.parse_decimal_overflow(positive, significand, exponent);
            }

            self.read.discard();
            significand = significand * 10 + digit;
            exponent_after_decimal_point -= 1;
        }

        // Error if there is not at least one digit after the decimal point.
        if exponent_after_decimal_point == 0 {
            match self.read.peek().unwrap() {
                Some(_) => return Err(self.peek_error(MiniJsonCode::InvalidNumber)),
                None => return Err(self.peek_error(MiniJsonCode::EofWhileParsingValue)),
            }
        }

        let exponent = exponent_before_decimal_point + exponent_after_decimal_point;
        match self.peek_or_null()? {
            b'e' | b'E' => self.parse_exponent(positive, significand, exponent),
            _ => self.f64_from_parts(positive, significand, exponent),
        }
    }

    fn parse_exponent(
        &mut self,
        positive: bool,
        significand: u64,
        starting_exp: i32,
    ) -> Result<f64, MiniJsonError> {
        self.read.discard();

        let positive_exp = match self.peek_or_null()? {
            b'+' => {
                self.read.discard();
                true
            }
            b'-' => {
                self.read.discard();
                false
            }
            _ => true,
        };

        let next = match self.read.next().unwrap() {
            Some(b) => b,
            None => {
                return Err(self.error(MiniJsonCode::EofWhileParsingValue));
            }
        };

        // Make sure a digit follows the exponent place.
        let mut exp = match next {
            c @ b'0'..=b'9' => (c - b'0') as i32,
            _ => {
                return Err(self.error(MiniJsonCode::InvalidNumber));
            }
        };

        while let c @ b'0'..=b'9' = self.peek_or_null()? {
            self.read.discard();
            let digit = (c - b'0') as i32;

            if mini_overflow!(exp * 10 + digit, i32::MAX) {
                let zero_significand = significand == 0;
                return self.parse_exponent_overflow(positive, zero_significand, positive_exp);
            }

            exp = exp * 10 + digit;
        }

        let final_exp = if positive_exp {
            starting_exp.saturating_add(exp)
        } else {
            starting_exp.saturating_sub(exp)
        };

        self.f64_from_parts(positive, significand, final_exp)
    }

    fn parse_long_integer(&mut self, positive: bool, significand: u64) -> Result<f64, MiniJsonError> {
        let mut exponent = 0;
        loop {
            match self.peek_or_null()? {
                b'0'..=b'9' => {
                    self.read.discard();
                    // This could overflow... if your integer is gigabytes long.
                    // Ignore that possibility.
                    exponent += 1;
                }
                b'.' => {
                    return self.parse_decimal(positive, significand, exponent);
                }
                b'e' | b'E' => {
                    return self.parse_exponent(positive, significand, exponent);
                }
                _ => {
                    return self.f64_from_parts(positive, significand, exponent);
                }
            }
        }
    }

    fn parse_decimal_overflow(
        &mut self,
        positive: bool,
        significand: u64,
        exponent: i32,
    ) -> Result<f64, MiniJsonError> {
        // The next multiply/add would overflow, so just ignore all further
        // digits.
        while let b'0'..=b'9' = self.peek_or_null()? {
            self.read.discard();
        }

        match self.peek_or_null()? {
            b'e' | b'E' => self.parse_exponent(positive, significand, exponent),
            _ => self.f64_from_parts(positive, significand, exponent),
        }
    }

    fn scan_integer128(&mut self, buf: &mut String) -> Result<(), MiniJsonError> {
        match self.next_char_or_null()? {
            b'0' => {
                buf.push('0');
                // There can be only one leading '0'.
                match self.peek_or_null()? {
                    b'0'..=b'9' => Err(self.peek_error(MiniJsonCode::InvalidNumber)),
                    _ => Ok(()),
                }
            }
            c @ b'1'..=b'9' => {
                buf.push(c as char);
                while let c @ b'0'..=b'9' = self.peek_or_null()? {
                    self.read.discard();
                    buf.push(c as char);
                }
                Ok(())
            }
            _ => Err(self.error(MiniJsonCode::InvalidNumber)),
        }
    }

    fn parse_exponent_overflow(
        &mut self,
        positive: bool,
        zero_significand: bool,
        positive_exp: bool,
    ) -> Result<f64, MiniJsonError> {
        // Error instead of +/- infinity.
        if !zero_significand && positive_exp {
            return Err(self.error(MiniJsonCode::NumberOutOfRange));
        }

        while let b'0'..=b'9' = self.peek_or_null()? {
            self.read.discard();
        }
        Ok(if positive { 0.0 } else { -0.0 })
    }

    fn f64_from_parts(
        &mut self,
        positive: bool,
        significand: u64,
        mut exponent: i32,
    ) -> Result<f64, MiniJsonError> {
        let mut f = significand as f64;
        loop {
            match POW10.get(exponent.wrapping_abs() as usize) {
                Some(&pow) => {
                    if exponent >= 0 {
                        f *= pow;
                        if f.is_infinite() {
                            return Err(self.error(MiniJsonCode::NumberOutOfRange));
                        }
                    } else {
                        f /= pow;
                    }
                    break;
                }
                None => {
                    if f == 0.0 {
                        break;
                    }
                    if exponent >= 0 {
                        return Err(self.error(MiniJsonCode::NumberOutOfRange));
                    }
                    f /= 1e308;
                    exponent += 308;
                }
            }
        }
        Ok(if positive { f } else { -f })
    }

    fn ignore_integer(&mut self) -> Result<(), MiniJsonError> {
        match self.next_char_or_null()? {
            b'0' => {
                // There can be only one leading '0'.
                if let b'0'..=b'9' = self.peek_or_null()? {
                    return Err(self.peek_error(MiniJsonCode::InvalidNumber));
                }
            }
            b'1'..=b'9' => {
                while let b'0'..=b'9' = self.peek_or_null()? {
                    self.read.discard();
                }
            }
            _ => {
                return Err(self.error(MiniJsonCode::InvalidNumber));
            }
        }

        match self.peek_or_null()? {
            b'.' => self.ignore_decimal(),
            b'e' | b'E' => self.ignore_exponent(),
            _ => Ok(()),
        }
    }

    fn ignore_decimal(&mut self) -> Result<(), MiniJsonError> {
        self.read.discard();

        let mut at_least_one_digit = false;
        while let b'0'..=b'9' = self.peek_or_null()? {
            self.read.discard();
            at_least_one_digit = true;
        }

        if !at_least_one_digit {
            return Err(self.peek_error(MiniJsonCode::InvalidNumber));
        }

        match self.peek_or_null()? {
            b'e' | b'E' => self.ignore_exponent(),
            _ => Ok(()),
        }
    }

    fn ignore_exponent(&mut self) -> Result<(), MiniJsonError> {
        self.read.discard();

        match self.peek_or_null()? {
            b'+' | b'-' => self.read.discard(),
            _ => {}
        }

        // Make sure a digit follows the exponent place.
        match self.next_char_or_null()? {
            b'0'..=b'9' => {}
            _ => {
                return Err(self.error(MiniJsonCode::InvalidNumber));
            }
        }

        while let b'0'..=b'9' = self.peek_or_null()? {
            self.read.discard();
        }

        Ok(())
    }
}

fn json_map_key_dispatch() {
    use serde_core::de::{Deserialize, Deserializer, Visitor};
    use serde_json::de::{Read, SliceRead};
    use std::collections::BTreeMap;

    #[derive(Eq, PartialEq, Ord, PartialOrd)]
    struct Key(u64);
    struct KeyVisitor;
    impl<'de> Visitor<'de> for KeyVisitor {
        type Value = Key;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON map key")
        }
        fn visit_borrowed_str<E>(self, s: &'de str) -> Result<Key, E> {
            Ok(Key(1000 + s.len() as u64))
        }
        fn visit_str<E>(self, s: &str) -> Result<Key, E> {
            Ok(Key(1500 + s.len() as u64))
        }
    }
    impl<'de> Deserialize<'de> for Key {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(KeyVisitor)
        }
    }

    // The pinned MapKey forwards all twelve methods to deserialize_any.
    for (case, key) in [r#""水""#, r#""a\nb""#, r#""""#].into_iter().enumerate() {
        let object = format!("{{{key}:null}}");
        let map: BTreeMap<Key, ()> = serde_json::from_str(&object).unwrap();
        let expected = map.keys().next().unwrap().0;
        let mut reader = SliceRead::new(key.as_bytes());
        reader.discard();
        let mut scratch = Vec::new();
        let decoded = reader.parse_str(&mut scratch).unwrap().to_string();
        let variant = if scratch.is_empty() { "Borrowed" } else { "Copied" };
        let end = reader.byte_offset();
        println!("test \"map key visitor {case}\" {{");
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let expr = |index| if kind == "MissingSliceRead" {
                json_slice_expr(key.as_bytes(), index)
            } else {
                json_str_expr(key.as_bytes(), index)
            };
            let var = format!("read_{kind}");
            println!("    let {var} = {}", expr(1));
            println!("    let buf_{kind}: Vec<u8> = []");
            println!("    assert match (try _mut_R_parse_str<{kind}>(mut {var}, mut buf_{kind})) {{ .Ok(s) => match s {{ .{variant} {{ field0: t }} => t == {decoded:?}, _ => false }}, .Err(_) => false }}");
            println!("    assert {} == {end}", json_index_expr(kind, &var));
            for method in ["any", "char", "str", "string", "unit", "unit_struct", "seq",
                           "tuple", "tuple_struct", "map", "struct", "identifier", "ignored_any"] {
                let extra = match method {
                    "unit_struct" => "\"K\", ",
                    "tuple" => "1, ",
                    "tuple_struct" => "\"K\", 1, ",
                    "struct" => "\"K\", [\"field\"], ",
                    _ => "",
                };
                let var = format!("key_{kind}_{method}");
                println!("    let {var} = Deserializer<{kind}> {{ read: {}, scratch: [42u8], remaining_depth: 128u8 }}", expr(0));
                println!("    assert match (try de__MapKey__a__R__deserialize_{method}<{kind}, u64, CowProbeVisitor>(mut {var}, {extra}move CowProbeVisitor {{}})) {{ .Ok(n) => n == {expected}, .Err(_) => false }}");
                println!("    assert {} == {end}", json_index_expr(kind, &format!("{var}.read")));
                println!("    assert {var}.scratch.len() == {}", scratch.len());
            }
        }
        println!("}}");
    }
}

pub fn json() {
    println!("{}", r#"@derive(Copy)
pub struct MissingSliceRead { data: [u8; 64], len: u64, index: u64 }
@derive(Copy)
pub struct MissingStrRead { delegate: MissingSliceRead }
fn json_position(data: [u8; 64], len: u64, index: u64) -> Position {
    let upto = if index < len { index } else { len }
    let start: u64 = 0
    let i: u64 = 0
    while i < upto {
        if data[i] == 10 {
            start = i + 1
        }
        i = i + 1
    }
    let line: u64 = 1
    let j: u64 = 0
    while j < start {
        if data[j] == 10 {
            line = line + 1
        }
        j = j + 1
    }
    Position { line: line, column: upto - start }
}
fn json_error_line(e: BaError0) -> u64 { e.value.err.line }
fn json_error_column(e: BaError0) -> u64 { e.value.err.column }
fn json_err_is_eof_string(e: BaError0) -> bool {
    match e.value.err.code { .EofWhileParsingString => true, _ => false }
}
fn json_err_is_invalid_escape(e: BaError0) -> bool {
    match e.value.err.code { .InvalidEscape => true, _ => false }
}
fn json_err_is_control(e: BaError0) -> bool {
    match e.value.err.code { .ControlCharacterWhileParsingString => true, _ => false }
}
fn json_plain_error_is(e: Error, code: u8, line: u64, column: u64) -> bool {
    let line_ok = e.err.line == line
    let column_ok = e.err.column == column
    let code_ok = if code == 0 {
        match e.err.code { .EofWhileParsingString => true, _ => false }
    } else {
        match e.err.code { .InvalidEscape => true, _ => false }
    }
    line_ok && column_ok && code_ok
}
fn json_result_error(position: Position, code: u8) -> Error {
    if code == 0 {
        error__Error_syntax(ErrorCode.EofWhileParsingString, position.line, position.column)
    } else if code == 1 {
        error__Error_syntax(ErrorCode.InvalidEscape, position.line, position.column)
    } else {
        error__Error_syntax(ErrorCode.ControlCharacterWhileParsingString, position.line, position.column)
    }
}
fn json_hex_value(ch: u8) -> u16 {
    if ch >= 48 && ch <= 57 { (ch - 48).to_u16() }
    else if ch >= 65 && ch <= 70 { ((ch - 65) + 10).to_u16() }
    else if ch >= 97 && ch <= 102 { ((ch - 97) + 10).to_u16() }
    else { 65535u16 }
}
fn json_slice_decode_hex(mut arg0: MissingSliceRead) -> std.Result<u16, Error> {
    if (arg0.index + 4) <= arg0.len {
        let a = arg0.data[arg0.index]
        let b = arg0.data[arg0.index + 1]
        let c = arg0.data[arg0.index + 2]
        let d = arg0.data[arg0.index + 3]
        arg0.index = arg0.index + 4
        let av = json_hex_value(a)
        let bv = json_hex_value(b)
        let cv = json_hex_value(c)
        let dv = json_hex_value(d)
        if av == 65535u16 || bv == 65535u16 || cv == 65535u16 || dv == 65535u16 {
            std.Result<u16, Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 1))
        } else {
            std.Result<u16, Error>.Ok((((av * 16) + bv) * 256) + ((cv * 16) + dv))
        }
    } else {
        arg0.index = arg0.len
        std.Result<u16, Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 0))
    }
}
fn json_slice_ignore_escape(mut arg0: MissingSliceRead) -> std.Result<(), Error> {
    if arg0.index >= arg0.len {
        return std.Result<(), Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 0))
    }
    let ch = arg0.data[arg0.index]
    arg0.index = arg0.index + 1
    if ch == 34 || ch == 92 || ch == 47 || ch == 98 || ch == 102 || ch == 110 || ch == 114 || ch == 116 {
        std.Result<(), Error>.Ok(())
    } else if ch == 117 {
        match json_slice_decode_hex(mut arg0) {
            .Ok(_) => std.Result<(), Error>.Ok(()),
            .Err(e) => std.Result<(), Error>.Err(e),
        }
    } else {
        std.Result<(), Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 1))
    }
}
fn json_slice_ignore_str(mut arg0: MissingSliceRead) -> std.Result<(), Error> {
    while true {
        while arg0.index < arg0.len {
            let ch = arg0.data[arg0.index]
            if ch == 34 {
                arg0.index = arg0.index + 1
                return std.Result<(), Error>.Ok(())
            }
            if ch == 92 {
                arg0.index = arg0.index + 1
                match json_slice_ignore_escape(mut arg0) {
                    .Ok(_) => (),
                    .Err(e) => return std.Result<(), Error>.Err(e),
                }
            } else if ch < 32 {
                return std.Result<(), Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 2))
            } else {
                arg0.index = arg0.index + 1
            }
        }
        return std.Result<(), Error>.Err(json_result_error(json_position(arg0.data, arg0.len, arg0.index), 0))
    }
    std.Result<(), Error>.Ok(())
}
// Reader fixture for plain UTF-8 keys and newline escapes. The translated
// generic calls this method after consuming the opening quote.
fn json_slice_parse_str(mut reader: MissingSliceRead, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> {
    let start = reader.index
    match json_slice_ignore_str(mut reader) {
        .Err(e) => return std.Result<Reference<str>, Error>.Err(e),
        .Ok(_) => (),
    }
    let end = reader.index - 1
    let at = start
    while at < end && reader.data[at] != 92 { at += 1 }
    if at == end && scratch.len() == 0 {
        match (try std.text.from_utf8_slice(reader.data[start..end])) {
            .Ok(s) => return std.Result<Reference<str>, Error>.Ok(Reference<str>.Borrowed { field0: s.clone() }),
            .Err(_) => return std.Result<Reference<str>, Error>.Err(error__Error_syntax(ErrorCode.InvalidUnicodeCodePoint, 1, reader.index)),
        }
    }
    at = start
    while at < end {
        if reader.data[at] == 92 {
            at += 1
            assert reader.data[at] == 110
            scratch.push(10)
        } else {
            scratch.push(reader.data[at])
        }
        at += 1
    }
    match (try std.text.from_utf8_slice(scratch[..])) {
        .Ok(s) => std.Result<Reference<str>, Error>.Ok(Reference<str>.Copied { field0: s.clone() }),
        .Err(_) => std.Result<Reference<str>, Error>.Err(error__Error_syntax(ErrorCode.InvalidUnicodeCodePoint, 1, reader.index)),
    }
}
impl BaTrait_read_Read for MissingSliceRead {
    fn should_early_return_if_failed() -> bool { false }
    fn parse_str_raw(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> { assert false }
    fn byte_offset(arg0: Self) -> u64 { arg0.index }
    fn decode_hex_escape(mut arg0: Self) -> std.Result<u16, Error> { json_slice_decode_hex(mut arg0) }
    fn discard(mut arg0: Self) -> () { arg0.index = arg0.index + 1 }
    fn ignore_str(mut arg0: Self) -> std.Result<(), Error> { json_slice_ignore_str(mut arg0) }
    fn parse_str(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<str>, Error> { json_slice_parse_str(mut arg0, mut arg1) }
    fn next(mut arg0: Self) -> std.Result<Option<u8>, Error> { if arg0.index < arg0.len {
            let ch = arg0.data[arg0.index]
            arg0.index = arg0.index + 1
            std.Result<Option<u8>, Error>.Ok(Option<u8>.Some(ch))
        } else {
            std.Result<Option<u8>, Error>.Ok(Option<u8>.None)
        } }
    fn peek(mut arg0: Self) -> std.Result<Option<u8>, Error> { if arg0.index < arg0.len {
            std.Result<Option<u8>, Error>.Ok(Option<u8>.Some(arg0.data[arg0.index]))
        } else {
            std.Result<Option<u8>, Error>.Ok(Option<u8>.None)
        } }
    fn peek_position(arg0: Self) -> Position {
        let index: u64 = if (arg0.index + 1) < arg0.len { arg0.index + 1 } else { arg0.len }
        json_position(arg0.data, arg0.len, index)
    }
    fn position(arg0: Self) -> Position { json_position(arg0.data, arg0.len, arg0.index) }
    fn set_failed(mut arg0: Self, mut arg1: bool) -> () {
        arg0.len = arg0.index
    }
}
impl BaTrait_read_Read for MissingStrRead {
    fn should_early_return_if_failed() -> bool { false }
    fn parse_str_raw(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> { assert false }
    fn byte_offset(arg0: Self) -> u64 { arg0.delegate.index }
    fn decode_hex_escape(mut arg0: Self) -> std.Result<u16, Error> {
        let result = json_slice_decode_hex(mut arg0.delegate)
        match result {
            .Ok(v) => std.Result<u16, Error>.Ok(v),
            .Err(e) => std.Result<u16, Error>.Err(e),
        }
    }
    fn discard(mut arg0: Self) -> () { arg0.delegate.index = arg0.delegate.index + 1 }
    fn ignore_str(mut arg0: Self) -> std.Result<(), Error> { json_slice_ignore_str(mut arg0.delegate) }
    fn parse_str(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<str>, Error> { json_slice_parse_str(mut arg0.delegate, mut arg1) }
    fn next(mut arg0: Self) -> std.Result<Option<u8>, Error> { BaTrait_read_Read.next(mut arg0.delegate) }
    fn peek(mut arg0: Self) -> std.Result<Option<u8>, Error> { BaTrait_read_Read.peek(mut arg0.delegate) }
    fn peek_position(arg0: Self) -> Position {
        let index: u64 = if (arg0.delegate.index + 1) < arg0.delegate.len { arg0.delegate.index + 1 } else { arg0.delegate.len }
        json_position(arg0.delegate.data, arg0.delegate.len, index)
    }
    fn position(arg0: Self) -> Position { json_position(arg0.delegate.data, arg0.delegate.len, arg0.delegate.index) }
    fn set_failed(mut arg0: Self, mut arg1: bool) -> () {
        arg0.delegate.len = arg0.delegate.index
    }
}

impl BaTrait_read_private_Sealed for MissingSliceRead {

}
impl BaTrait_read_private_Sealed for MissingStrRead {

}
"#);

    use serde_json::de::{Read as JsonRead, SliceRead, StrRead};
    fn slice_at(bytes: &'static [u8], index: usize) -> SliceRead<'static> {
        let mut reader = SliceRead::new(bytes);
        for _ in 0..index { let _ = reader.next().unwrap(); }
        reader
    }
    fn str_at(bytes: &'static [u8], index: usize) -> StrRead<'static> {
        let mut reader = StrRead::new(std::str::from_utf8(bytes).unwrap());
        for _ in 0..index { let _ = reader.next().unwrap(); }
        reader
    }

    json_map_key_dispatch();
    println!("test \"missing json read cursor\" {{");
    for (case, bytes, index) in [
        (0usize, b"".as_slice(), 0usize),
        (1, b"a\nbc".as_slice(), 0),
        (2, b"a\nbc".as_slice(), 1),
        (3, b"a\nbc".as_slice(), 2),
        (4, b"a\nbc".as_slice(), 4),
        (5, "水a".as_bytes(), 3),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let (position, peek_position, offset) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                (oracle.position(), oracle.peek_position(), oracle.byte_offset())
            } else {
                let mut oracle = str_at(bytes, index);
                (oracle.position(), oracle.peek_position(), oracle.byte_offset())
            };
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            println!("    let pos_{kind}_{case} = {expr}");
            println!("    let pp_{kind}_{case} = _mut_R_peek_position<{kind}>(pos_{kind}_{case})");
            println!("    assert pp_{kind}_{case}.line == {} && pp_{kind}_{case}.column == {}", peek_position.line, peek_position.column);
            println!("    let p_{kind}_{case} = _mut_R_position<{kind}>(pos_{kind}_{case})");
            println!("    assert p_{kind}_{case}.line == {} && p_{kind}_{case}.column == {}", position.line, position.column);
            println!("    assert _mut_R_byte_offset<{kind}>(pos_{kind}_{case}) == {offset}");
        }
    }
    for (case, bytes, index) in [
        (0usize, b"".as_slice(), 0usize),
        (1, b"xy".as_slice(), 0),
        (2, b"xy".as_slice(), 1),
        (3, b"x\ny".as_slice(), 2),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            let index_expr = json_index_expr(kind, &format!("nr_{kind}_{case}"));
            let (next_value, next_index, peek_value, peek_index) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let next_value = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = slice_at(bytes, index);
                let peek_value = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                (next_value, next_index, peek_value, peek_index)
            } else {
                let mut oracle = str_at(bytes, index);
                let next_value = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = str_at(bytes, index);
                let peek_value = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                (next_value, next_index, peek_value, peek_index)
            };
            println!("    let nr_{kind}_{case} = {expr}");
            match next_value {
                Some(value) => println!("    assert match (try _mut_R_next<{kind}>(mut nr_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try _mut_R_next<{kind}>(mut nr_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            println!("    assert {index_expr} == {next_index}");
            println!("    let pr_{kind}_{case} = {expr}");
            match peek_value {
                Some(value) => println!("    assert match (try _mut_R_peek<{kind}>(mut pr_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try _mut_R_peek<{kind}>(mut pr_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            let index_expr = json_index_expr(kind, &format!("pr_{kind}_{case}"));
            println!("    assert {index_expr} == {peek_index}");
            let discard_index = index + 1;
            println!("    let dr_{kind}_{case} = {expr}");
            println!("    _mut_R_discard<{kind}>(mut dr_{kind}_{case})");
            let index_expr = json_index_expr(kind, &format!("dr_{kind}_{case}"));
            println!("    assert {index_expr} == {discard_index}");
        }
    }
    println!("}}");


    println!("test \"missing json hex escape\" {{");
    for (case, bytes, index) in [
        (0usize, b"".as_slice(), 0usize),
        (1, b"0041".as_slice(), 0),
        (2, b"fF09".as_slice(), 0),
        (3, b"d800".as_slice(), 0),
        (4, b"zzzz".as_slice(), 0),
        (5, b"000z".as_slice(), 0),
        (6, b"abc".as_slice(), 0),
        (7, b"\n0041".as_slice(), 1),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let (result, end_index) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let result = oracle.decode_hex_escape();
                (result, oracle.byte_offset())
            } else {
                let mut oracle = str_at(bytes, index);
                let result = oracle.decode_hex_escape();
                (result, oracle.byte_offset())
            };
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            println!("    let hx_{kind}_{case} = {expr}");
            match result {
                Ok(value) => println!("    assert match (try _mut_R_decode_hex_escape<{kind}>(mut hx_{kind}_{case})) {{ .Ok(v) => v == {value}, .Err(_) => false }}"),
                Err(error) => {
                    let assertion = json_error_assert(&format!("_mut_R_decode_hex_escape<{kind}>(mut hx_{kind}_{case})"), json_variant_prefix(&error.to_string()), error.line(), error.column());
                    println!("    assert {assertion}");
                }
            }
            let index_expr = json_index_expr(kind, &format!("hx_{kind}_{case}"));
            println!("    assert {index_expr} == {end_index}");
        }
    }
    println!("}}");

    println!("test \"missing json ignore strings\" {{");
    for (case, bytes, index) in [
        (0usize, b"abc\"".as_slice(), 0usize),
        (1, b"a\\n\"".as_slice(), 0),
        (2, b"a\\u0041\"".as_slice(), 0),
        (3, b"".as_slice(), 0),
        (4, b"abc".as_slice(), 0),
        (5, &[1u8, 34][..], 0),
        (6, b"\\x\"".as_slice(), 0),
        (7, b"\\u00".as_slice(), 0),
        (8, b"\nabc\"".as_slice(), 0),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let (result, end_index) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let result = oracle.ignore_str();
                (result, oracle.byte_offset())
            } else {
                let mut oracle = str_at(bytes, index);
                let result = oracle.ignore_str();
                (result, oracle.byte_offset())
            };
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            println!("    let ig_{kind}_{case} = {expr}");
            match result {
                Ok(()) => println!("    assert match (try _mut_R_ignore_str<{kind}>(mut ig_{kind}_{case})) {{ .Ok(_) => true, .Err(_) => false }}"),
                Err(error) => {
                    let assertion = json_error_assert(&format!("_mut_R_ignore_str<{kind}>(mut ig_{kind}_{case})"), json_variant_prefix(&error.to_string()), error.line(), error.column());
                    println!("    assert {assertion}");
                }
            }
            let index_expr = json_index_expr(kind, &format!("ig_{kind}_{case}"));
            println!("    assert {index_expr} == {end_index}");
        }
    }
    println!("}}");

    println!("test \"missing json private read helpers\" {{");
    for (case, bytes, index) in [
        (0usize, b"".as_slice(), 0usize),
        (1, b"a\nbc".as_slice(), 0),
        (2, b"a\nbc".as_slice(), 2),
        (3, b"xy".as_slice(), 2),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            let (next_result, next_index, peek_result, peek_index, position) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let next_result = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = slice_at(bytes, index);
                let peek_result = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                let position = oracle.position();
                (next_result, next_index, peek_result, peek_index, position)
            } else {
                let mut oracle = str_at(bytes, index);
                let next_result = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = str_at(bytes, index);
                let peek_result = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                let position = oracle.position();
                (next_result, next_index, peek_result, peek_index, position)
            };
            println!("    let ne_{kind}_{case} = {expr}");
            match next_result {
                Some(value) => println!("    assert match (try next_or_eof<{kind}>(mut ne_{kind}_{case})) {{ .Ok(v) => v == {value}, .Err(_) => false }}"),
                None => {
                    let assertion = json_error_assert(&format!("next_or_eof<{kind}>(mut ne_{kind}_{case})"), "eof_string", position.line, position.column);
                    println!("    assert {assertion}");
                }
            }
            let index_expr = json_index_expr(kind, &format!("ne_{kind}_{case}"));
            println!("    assert {index_expr} == {next_index}");
            println!("    let pe_{kind}_{case} = {expr}");
            match peek_result {
                Some(value) => println!("    assert match (try peek_or_eof<{kind}>(mut pe_{kind}_{case})) {{ .Ok(v) => v == {value}, .Err(_) => false }}"),
                None => {
                    let assertion = json_error_assert(&format!("peek_or_eof<{kind}>(mut pe_{kind}_{case})"), "eof_string", position.line, position.column);
                    println!("    assert {assertion}");
                }
            }
            let index_expr = json_index_expr(kind, &format!("pe_{kind}_{case}"));
            println!("    assert {index_expr} == {peek_index}");
            println!("    let er_{kind}_{case} = {expr}");
            let assertion = json_error_assert(&format!("error<{kind}, u8>(er_{kind}_{case}, move ErrorCode.InvalidEscape)"), "invalid_escape", position.line, position.column);
            println!("    assert {assertion}");
        }
    }
    for (case, bytes) in [
        (0usize, b"n".as_slice()),
        (1, b"u0041".as_slice()),
        (2, b"x".as_slice()),
        (3, b"".as_slice()),
        (4, b"u00".as_slice()),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let (valid, end_index, error_parts) = if bytes.is_empty() {
                (false, 0usize, Some(("eof_string", 1usize, 0usize)))
            } else {
                match bytes[0] {
                    34 | 92 | 47 | 98 | 102 | 110 | 114 | 116 => (true, 1, None),
                    117 => {
                        let mut oracle = slice_at(bytes, 1);
                        match oracle.decode_hex_escape() {
                            Ok(_) => (true, oracle.byte_offset(), None),
                            Err(error) => (false, oracle.byte_offset(), Some((json_variant_prefix(&error.to_string()), error.line(), error.column()))),
                        }
                    }
                    _ => {
                        let mut oracle = slice_at(bytes, 1);
                        let position = oracle.position();
                        (false, 1, Some(("invalid_escape", position.line, position.column)))
                    }
                }
            };
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, 0) } else { json_str_expr(bytes, 0) };
            println!("    let ie_{kind}_{case} = {expr}");
            if valid {
                println!("    assert match (try ignore_escape<{kind}>(mut ie_{kind}_{case})) {{ .Ok(_) => true, .Err(_) => false }}");
            } else if let Some((variant, line, column)) = error_parts {
                let assertion = json_error_assert(&format!("ignore_escape<{kind}>(mut ie_{kind}_{case})"), variant, line, column);
                println!("    assert {assertion}");
            }
            let index_expr = json_index_expr(kind, &format!("ie_{kind}_{case}"));
            println!("    assert {index_expr} == {end_index}");
        }
    }
    println!("}}");


    println!("test \"missing json deserializer read forwarding\" {{");
    for (case, bytes, index) in [
        (0usize, b"".as_slice(), 0usize),
        (1, b"x\ny".as_slice(), 0),
        (2, b"x\ny".as_slice(), 2),
        (3, b"x\ny".as_slice(), 3),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let read_expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            let des_expr = format!("Deserializer<{kind}> {{ read: {read_expr}, scratch: [], remaining_depth: 128 }}");
            let (next_value, next_index, peek_value, peek_index, position, peek_position) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let next_value = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = slice_at(bytes, index);
                let peek_value = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                let position = oracle.position();
                let peek_position = oracle.peek_position();
                (next_value, next_index, peek_value, peek_index, position, peek_position)
            } else {
                let mut oracle = str_at(bytes, index);
                let next_value = oracle.next().unwrap();
                let next_index = oracle.byte_offset();
                let mut oracle = str_at(bytes, index);
                let peek_value = oracle.peek().unwrap();
                let peek_index = oracle.byte_offset();
                let position = oracle.position();
                let peek_position = oracle.peek_position();
                (next_value, next_index, peek_value, peek_index, position, peek_position)
            };
            println!("    let dn_{kind}_{case} = {des_expr}");
            match next_value {
                Some(value) => println!("    assert match (try de__Deserializer_R__next_char<{kind}>(mut dn_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try de__Deserializer_R__next_char<{kind}>(mut dn_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            let index_expr = json_index_expr(kind, &format!("dn_{kind}_{case}.read"));
            println!("    assert {index_expr} == {next_index}");
            println!("    let dp_{kind}_{case} = {des_expr}");
            match peek_value {
                Some(value) => println!("    assert match (try de__Deserializer_R__peek<{kind}>(mut dp_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try de__Deserializer_R__peek<{kind}>(mut dp_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            let index_expr = json_index_expr(kind, &format!("dp_{kind}_{case}.read"));
            println!("    assert {index_expr} == {peek_index}");
            println!("    let de_{kind}_{case} = {des_expr}");
            println!("    de__Deserializer_R__eat_char<{kind}>(mut de_{kind}_{case})");
            let index_expr = json_index_expr(kind, &format!("de_{kind}_{case}.read"));
            println!("    assert {index_expr} == {}", index + 1);
            println!("    let derr_{kind}_{case} = de__Deserializer_R__error<{kind}>({des_expr}, move ErrorCode.InvalidEscape)");
            println!("    assert json_plain_error_is(derr_{kind}_{case}, 1, {}, {})", position.line, position.column);
            println!("    let dpe_{kind}_{case} = de__Deserializer_R__peek_error<{kind}>({des_expr}, move ErrorCode.EofWhileParsingString)");
            println!("    assert json_plain_error_is(dpe_{kind}_{case}, 0, {}, {})", peek_position.line, peek_position.column);
        }
    }
    println!("}}");

    println!("test \"missing json set failed\" {{");
    for (case, bytes, index) in [
        (0usize, b"ab\ncdef".as_slice(), 2usize),
        (1, b"abc".as_slice(), 0),
        (2, b"abc".as_slice(), 3),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let (failed_expected, after_peek, end_index) = if kind == "MissingSliceRead" {
                let mut oracle = slice_at(bytes, index);
                let mut failed = false;
                oracle.set_failed(&mut failed);
                let after_peek = oracle.peek().unwrap();
                (failed, after_peek, oracle.byte_offset())
            } else {
                let mut oracle = str_at(bytes, index);
                let mut failed = false;
                oracle.set_failed(&mut failed);
                let after_peek = oracle.peek().unwrap();
                (failed, after_peek, oracle.byte_offset())
            };
            let expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
            println!("    let sf_{kind}_{case} = {expr}");
            println!("    let failed_{kind}_{case} = false");
            println!("    _mut_R_set_failed<{kind}>(mut sf_{kind}_{case}, mut failed_{kind}_{case})");
            println!("    assert failed_{kind}_{case} == {failed_expected}");
            match after_peek {
                Some(value) => println!("    assert match (try _mut_R_peek<{kind}>(mut sf_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try _mut_R_peek<{kind}>(mut sf_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            let index_expr = json_index_expr(kind, &format!("sf_{kind}_{case}"));
            println!("    assert {index_expr} == {end_index}");
        }
    }
    println!("}}");

    fn json_des_expr(kind: &str, bytes: &[u8], index: usize) -> String {
        let read_expr = if kind == "MissingSliceRead" { json_slice_expr(bytes, index) } else { json_str_expr(bytes, index) };
        format!("Deserializer<{kind}> {{ read: {read_expr}, scratch: [], remaining_depth: 128u8 }}")
    }
    fn json_des_index(kind: &str, var: &str) -> String {
        json_index_expr(kind, &format!("{var}.read"))
    }
    fn json_code_name(code: MiniJsonCode) -> &'static str {
        match code {
            MiniJsonCode::EofWhileParsingList => "EofWhileParsingList",
            MiniJsonCode::EofWhileParsingObject => "EofWhileParsingObject",
            MiniJsonCode::EofWhileParsingValue => "EofWhileParsingValue",
            MiniJsonCode::ExpectedColon => "ExpectedColon",
            MiniJsonCode::ExpectedSomeIdent => "ExpectedSomeIdent",
            MiniJsonCode::InvalidNumber => "InvalidNumber",
            MiniJsonCode::NumberOutOfRange => "NumberOutOfRange",
            MiniJsonCode::TrailingComma => "TrailingComma",
            MiniJsonCode::TrailingCharacters => "TrailingCharacters",
        }
    }
    fn print_json_unit_assert(call: &str, result: Result<(), MiniJsonError>) {
        match result {
            Ok(()) => println!("    assert match (try {call}) {{ .Ok(_) => true, .Err(_) => false }}"),
            Err(error) => println!(
                "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => json_error_line(e) == {} && json_error_column(e) == {} && match e.value.err.code {{ .{} => true, _ => false }} }}",
                error.line,
                error.column,
                json_code_name(error.code)
            ),
        }
    }
    macro_rules! mini_call {
        ($kind:expr, $bytes:expr, $index:expr, $method:ident($($args:expr),*)) => {{
            if $kind == "MissingSliceRead" {
                let mut oracle = MiniJson { read: slice_at($bytes, $index) };
                let result = oracle.$method($($args),*);
                (result, oracle.read.byte_offset())
            } else {
                let mut oracle = MiniJson { read: str_at($bytes, $index) };
                let result = oracle.$method($($args),*);
                (result, oracle.read.byte_offset())
            }
        }};
    }

    println!("test \"missing json deserializer null bytes\" {{");
    for (case, bytes) in [(0usize, b"".as_slice()), (1, b"xy".as_slice()), (2, b"x\ny".as_slice())] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let des = json_des_expr(kind, bytes, 0);
            let (peeked, peek_index) = mini_call!(kind, bytes, 0, peek_or_null());
            println!("    let pn_{kind}_{case} = {des}");
            println!("    assert match (try de__Deserializer_R__peek_or_null<{kind}>(mut pn_{kind}_{case})) {{ .Ok(v) => v == {}, .Err(_) => false }}", peeked.unwrap());
            println!("    assert {} == {peek_index}", json_des_index(kind, &format!("pn_{kind}_{case}")));
            let (next, next_index) = mini_call!(kind, bytes, 0, next_char_or_null());
            println!("    let nn_{kind}_{case} = {des}");
            println!("    assert match (try de__Deserializer_R__next_char_or_null<{kind}>(mut nn_{kind}_{case})) {{ .Ok(v) => v == {}, .Err(_) => false }}", next.unwrap());
            println!("    assert {} == {next_index}", json_des_index(kind, &format!("nn_{kind}_{case}")));
        }
    }
    println!("}}");

    println!("test \"missing json deserializer whitespace\" {{");
    for (case, bytes) in [(0usize, b"".as_slice()), (1, b"x".as_slice()), (2, b" \n\tx".as_slice()), (3, b" \n\t".as_slice())] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let des = json_des_expr(kind, bytes, 0);
            let (whitespace, end_index) = mini_call!(kind, bytes, 0, parse_whitespace());
            println!("    let ws_{kind}_{case} = {des}");
            match whitespace.unwrap() {
                Some(value) => println!("    assert match (try de__Deserializer_R__parse_whitespace<{kind}>(mut ws_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.Some({value}), .Err(_) => false }}"),
                None => println!("    assert match (try de__Deserializer_R__parse_whitespace<{kind}>(mut ws_{kind}_{case})) {{ .Ok(v) => v == Option<u8>.None, .Err(_) => false }}"),
            }
            println!("    assert {} == {end_index}", json_des_index(kind, &format!("ws_{kind}_{case}")));
        }
    }
    println!("}}");

    println!("test \"missing json deserializer unit parsers\" {{");
    for (case, bytes, method) in [
        (0usize, b"ullx".as_slice(), "ident_ok"),
        (1, b"ux".as_slice(), "ident_wrong"),
        (2, b"".as_slice(), "ident_eof"),
        (3, b":".as_slice(), "colon"),
        (4, b" \n:".as_slice(), "colon"),
        (5, b"x".as_slice(), "colon"),
        (6, b"".as_slice(), "colon"),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let des = json_des_expr(kind, bytes, 0);
            let var = format!("up_{kind}_{case}");
            println!("    let {var} = {des}");
            let (call, result, end_index) = if method.starts_with("ident") {
                let (result, end_index) = mini_call!(kind, bytes, 0, parse_ident(b"ull"));
                (format!("de__Deserializer_R__parse_ident<{kind}>(mut {var}, [117, 108, 108])"), result, end_index)
            } else {
                let (result, end_index) = mini_call!(kind, bytes, 0, parse_object_colon());
                (format!("de__Deserializer_R__parse_object_colon<{kind}>(mut {var})"), result, end_index)
            };
            print_json_unit_assert(&call, result);
            println!("    assert {} == {end_index}", json_des_index(kind, &var));
        }
    }
    println!("}}");

    for (case, text) in [
        "", "0", "00", "7", "123456789", "12x", "x", "-1", "0.", "0.5", "0.5e", "10.25E+7", "1.e4",
        "3e", "3e+", "3e-9", "3E12,", "0e0", "9.0.1", "4e5.6", "5e\n1", ".5", "e5", "/", ":", "1:", "1/",
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = text.as_bytes();
        println!("test \"missing json deserializer ignored number {case}\" {{");
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            for method in ["ignore_integer", "ignore_decimal", "ignore_exponent"] {
                // The last two discard the byte their caller has already peeked.
                if bytes.is_empty() && method != "ignore_integer" {
                    continue;
                }
                let var = format!("{method}_{kind}_{case}");
                println!("    let {var} = {}", json_des_expr(kind, bytes, 0));
                let (result, end_index) = match method {
                    "ignore_integer" => mini_call!(kind, bytes, 0, ignore_integer()),
                    "ignore_decimal" => mini_call!(kind, bytes, 0, ignore_decimal()),
                    _ => mini_call!(kind, bytes, 0, ignore_exponent()),
                };
                print_json_unit_assert(&format!("de__Deserializer_R__{method}<{kind}>(mut {var})"), result);
                println!("    assert {} == {end_index}", json_des_index(kind, &var));
            }
            let mut buffer = String::from("é-");
            let (result, end_index) = mini_call!(kind, bytes, 0, scan_integer128(&mut buffer));
            let var = format!("scan_{kind}_{case}");
            println!("    let {var} = {}", json_des_expr(kind, bytes, 0));
            println!("    let buf_{var}: str = \"é-\"");
            print_json_unit_assert(&format!("de__Deserializer_R__scan_integer128<{kind}>(mut {var}, mut buf_{var})"), result);
            println!("    assert buf_{var} == {buffer:?}");
            println!("    assert {} == {end_index}", json_des_index(kind, &var));
        }
        println!("}}");
    }

    fn print_json_float_assert(call: &str, result: Result<f64, MiniJsonError>) {
        match result {
            Ok(value) => println!("    assert match (try {call}) {{ .Ok(v) => v.to_bits() == {}u64, .Err(_) => false }}", value.to_bits()),
            Err(error) => println!(
                "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => json_error_line(e) == {} && json_error_column(e) == {} && match e.value.err.code {{ .{} => true, _ => false }} }}",
                error.line,
                error.column,
                json_code_name(error.code)
            ),
        }
    }
    for (case, bytes) in [b"".as_slice(), b"123x", b"x", b"\n9"].into_iter().enumerate() {
        println!("test \"missing json deserializer exponent overflow {case}\" {{");
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            for flags in 0u8..8 {
                let (positive, zero, positive_exp) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
                let var = format!("overflow_{kind}_{case}_{flags}");
                println!("    let {var} = {}", json_des_expr(kind, bytes, 0));
                let (result, end_index) = mini_call!(kind, bytes, 0, parse_exponent_overflow(positive, zero, positive_exp));
                print_json_float_assert(&format!("de__Deserializer_R__parse_exponent_overflow<{kind}>(mut {var}, {positive}, {zero}, {positive_exp})"), result);
                println!("    assert {} == {end_index}", json_des_index(kind, &var));
            }
        }
        println!("}}");
    }
    let kind = "MissingSliceRead";
    let mut case = 0;
    for significand in [0u64, 1, 3, 123456789, 9007199254740993, u64::MAX] {
        println!("test \"missing json deserializer float parts {significand}\" {{");
        for exponent in [0i32, 1, -1, 22, -22, 291, 308, 309, -308, -309, -324, -400, -700, i32::MAX, i32::MIN] {
            let positive = case % 2 == 0;
            let (result, _) = mini_call!(kind, b"1", 0, f64_from_parts(positive, significand, exponent));
            println!("    let parts_{case} = {}", json_des_expr(kind, b"1", 0));
            print_json_float_assert(&format!("de__Deserializer_R__f64_from_parts<{kind}>(mut parts_{case}, {positive}, {significand}u64, {exponent}i32)"), result);
            case += 1;
        }
        println!("}}");
    }

    let mut texts: Vec<String> = [
        "", "0", "00", "01", "x", "7", "42,", "0.", "0.x", "1.5", "1.50]", "1e", "1e+", "1ex", "1E5", "1e-5", "2.5e3", "0e999999999999",
        "0.0e-0", "1e400", "1e-400", "1e309", "1.7976931348623157e308", "4.9e-324", "2.2250738585072014e-308",
        "9223372036854775807", "9223372036854775808", "9223372036854775809", "18446744073709551615", "18446744073709551616",
        "184467440737095516159", "99999999999999999999.5e2", "99999999999999999999e-5", "0.12345678901234567890123", "0.12345678901234567890123e7",
        "1e2147483647", "1e2147483648", "1e-2147483648", "12.5e2147483647", "1.5\n", "100000000000000000000000000000000000000000000000000",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for _ in 0..200 {
        let mut text = String::new();
        for _ in 0..1 + next(22) {
            text.push((b'0' + next(10) as u8) as char);
        }
        if next(2) == 0 {
            text.push('.');
            for _ in 0..next(22) {
                text.push((b'0' + next(10) as u8) as char);
            }
        }
        if next(2) == 0 {
            text.push_str(["e", "E+", "e-"][next(3) as usize]);
            text.push_str(&next(340).to_string());
        }
        texts.push(text);
    }
    for (case, text) in texts.into_iter().enumerate() {
        let bytes = text.leak().as_bytes();
        println!("test \"missing json deserializer number {case}\" {{");
        for (kind, positive) in [("MissingSliceRead", true), ("MissingStrRead", false)] {
            let (value, end_index) = mini_call!(kind, bytes, 0, parse_any_number(positive));
            let label = format!("num_{case}_{positive}");
            let call = format!("de__Deserializer_R__parse_any_number<{kind}>(mut {label}, {positive})");
            println!("    let {label} = {}", json_des_expr(kind, bytes, 0));
            match value {
                Ok(value) => {
                    let (variant, test) = match value {
                        MiniNumber::F64(v) => ("F64", format!("v.to_bits() == {}u64", v.to_bits())),
                        MiniNumber::U64(v) => ("U64", format!("v == {v}u64")),
                        MiniNumber::I64(v) => ("I64", format!("v == {v}i64")),
                    };
                    println!("    assert match (try {call}) {{ .Ok(n) => match n {{ .{variant} {{ field0: v }} => {test}, _ => false }}, .Err(_) => false }}");
                }
                Err(error) => print_json_unit_assert(&call, Err(error)),
            }
            println!("    assert {} == {end_index}", json_des_index(kind, &label));
        }
        println!("}}");
    }

    println!("test \"missing json deserializer ends\" {{");
    for (case, bytes, method) in [
        (0usize, b"]".as_slice(), "seq"),
        (1, b",]".as_slice(), "seq"),
        (2, b",x".as_slice(), "seq"),
        (3, b"x".as_slice(), "seq"),
        (4, b"".as_slice(), "seq"),
        (5, b"}".as_slice(), "map"),
        (6, b",}".as_slice(), "map"),
        (7, b"x".as_slice(), "map"),
        (8, b"".as_slice(), "map"),
    ] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let des = json_des_expr(kind, bytes, 0);
            let var = format!("de_{kind}_{case}");
            println!("    let {var} = {des}");
            let (call, result, end_index) = if method == "seq" {
                let (result, end_index) = mini_call!(kind, bytes, 0, end_seq());
                (format!("de__Deserializer_R__end_seq<{kind}>(mut {var})"), result, end_index)
            } else {
                let (result, end_index) = mini_call!(kind, bytes, 0, end_map());
                (format!("de__Deserializer_R__end_map<{kind}>(mut {var})"), result, end_index)
            };
            print_json_unit_assert(&call, result);
            println!("    assert {} == {end_index}", json_des_index(kind, &var));
        }
    }
    println!("}}");

    println!("test \"missing json deserializer public end\" {{");
    for (case, bytes) in [(0usize, b"".as_slice()), (1, b" \n\t".as_slice()), (2, b" x".as_slice()), (3, b"\nx".as_slice())] {
        for kind in ["MissingSliceRead", "MissingStrRead"] {
            let des = json_des_expr(kind, bytes, 0);
            let var = format!("pe_{kind}_{case}");
            println!("    let {var} = {des}");
            let call = format!("de__Deserializer_R__end<{kind}>(mut {var})");
            let oracle_error = if kind == "MissingSliceRead" {
                let mut oracle = serde_json::Deserializer::new(slice_at(bytes, 0));
                oracle.end().err()
            } else {
                let mut oracle = serde_json::Deserializer::new(str_at(bytes, 0));
                oracle.end().err()
            };
            let (_, end_index) = mini_call!(kind, bytes, 0, parse_whitespace());
            match oracle_error {
                None => println!("    assert match (try {call}) {{ .Ok(_) => true, .Err(_) => false }}"),
                Some(error) if error.to_string().starts_with("trailing characters") => println!(
                    "    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => json_error_line(e) == {} && json_error_column(e) == {} && match e.value.err.code {{ .TrailingCharacters => true, _ => false }} }}",
                    error.line(),
                    error.column()
                ),
                Some(error) => panic!("unexpected end oracle error: {error}"),
            }
            println!("    assert {} == {end_index}", json_des_index(kind, &var));
        }
    }
    println!("}}");

    println!("test \"missing json fix position\" {{");
    let fresh = json_fix_original::Error::syntax(json_fix_original::ErrorCode::ExpectedSomeValue, 0, 0);
    let oracle_fixed = fresh.fix_position(|code| json_fix_original::Error::syntax(code, 9, 8));
    println!("    let fresh = error__Error_syntax(ErrorCode.ExpectedSomeValue, 0, 0)");
    println!("    let fixed = error__Error_fix_position(move fresh, {{ (move code: ErrorCode) -> Error => error__Error_syntax(move code, 9, 8) }})");
    println!("    assert fixed.err.line == {} && fixed.err.column == {}", oracle_fixed.line(), oracle_fixed.column());
    println!("    assert match fixed.err.code {{ .ExpectedSomeValue => true, _ => false }}");
    let positioned = json_fix_original::Error::syntax(json_fix_original::ErrorCode::TrailingCharacters, 2, 3);
    let oracle_kept = positioned.fix_position(|_| panic!("fix_position called a positioned error"));
    println!("    let positioned = error__Error_syntax(ErrorCode.TrailingCharacters, 2, 3)");
    println!("    let kept = error__Error_fix_position(move positioned, {{ (move code: ErrorCode) -> Error => {{ assert false }} }})");
    println!("    assert kept.err.line == {} && kept.err.column == {}", oracle_kept.line(), oracle_kept.column());
    println!("    assert match kept.err.code {{ .TrailingCharacters => true, _ => false }}");
    println!("}}");

    println!("impl BaTrait_serde_Deserialize for bool {{");
    println!("    fn deserialize_value__Value(move arg0: Value) -> std.Result<bool, Error> {{");
    println!("        match arg0 {{");
    println!("            .Bool {{ field0: b }} => std.Result<bool, Error>.Ok(b),");
    let bool_error = serde_json::from_value::<bool>(serde_json::Value::Null).unwrap_err();
    println!("            .Null => std.Result<bool, Error>.Err(error__Error_syntax(ErrorCode.Message {{ field0: {:?} }}, {}, {})),", bool_error.to_string(), bool_error.line(), bool_error.column());
    println!("            _ => std.Result<bool, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 0, 0))");
    println!("        }}");
    println!("    }}");
    println!("}}");
    println!("test \"missing json from value direct generic\" {{");
    println!("    assert match (try from_value<bool>(move Value.Bool {{ field0: true }})) {{ .Ok(v) => v, .Err(_) => false }}");
    println!("    assert match (try from_value<bool>(move Value.Bool {{ field0: false }})) {{ .Ok(v) => v == false, .Err(_) => false }}");
    println!("    assert match (try from_value<bool>(move Value.Null)) {{ .Ok(_) => false, .Err(e) => json_error_line(e) == {} && json_error_column(e) == {} && match e.value.err.code {{ .Message {{ field0: m }} => m == {:?}, _ => false }} }}", bool_error.line(), bool_error.column(), bool_error.to_string());
    println!("}}");


    // Real deserializer oracles for the wide integer paths. The Blood
    // visitor is intentionally explicit because Blood witnesses are
    // all-or-nothing; only the i128/u128 rows are exercised below.
    println!("{}", r###"fn wide_error() -> Error {
    error__Error_syntax(move ErrorCode.ExpectedSomeValue, 0, 0)
}

@derive(Copy)
pub struct WideProbe { }
impl BaTrait_serde_de_Visitor<(u64, u64)> for WideProbe {
    fn expecting(arg0: Self) -> str { "a wide integer" }
    fn visit_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<(u64, u64), Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a wide integer")) }
    fn visit_borrowed_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<(u64, u64), Error> { .Err(error__Error_custom___str("invalid type: byte array, expected a wide integer")) }
    fn visit_bool_error__Error(move arg0: Self, move arg1: bool) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_borrowed_str_error__Error(move arg0: Self, arg1: str) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_str_error__Error(move arg0: Self, arg1: str) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_enum_value__de__EnumDeserializer(move arg0: Self, move arg1: EnumDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_enum_value__de__EnumRefDeserializer____(move arg0: Self, move arg1: EnumRefDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_(arg0: Self, arg1: Ext_serde__de__value__CowStrDeserializer<Error>) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_enum_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_f64_error__Error(move arg0: Self, move arg1: f64) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_i128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<(u64, u64), Error> { .Ok(arg1) }
    fn visit_i64_error__Error(move arg0: Self, move arg1: i64) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_map_value__de__MapDeserializer(move arg0: Self, mut arg1: MapDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_map_value__de__MapRefDeserializer____(move arg0: Self, mut arg1: MapRefDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_seq_value__de__SeqDeserializer(move arg0: Self, mut arg1: SeqDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_seq_value__de__SeqRefDeserializer____(move arg0: Self, mut arg1: SeqRefDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_newtype_struct__value__Value(move arg0: Self, arg1: Value) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_newtype_struct_value__Value(move arg0: Self, move arg1: Value) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_newtype_struct_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_none_error__Error(move arg0: Self) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_some__value__Value(move arg0: Self, arg1: Value) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_some_value__Value(move arg0: Self, move arg1: Value) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_some_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_string_error__Error(move arg0: Self, move arg1: str) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_u128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<(u64, u64), Error> { .Ok(arg1) }
    fn visit_u64_error__Error(move arg0: Self, move arg1: u64) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
    fn visit_unit_error__Error(move arg0: Self) -> std.Result<(u64, u64), Error> { .Err(wide_error()) }
}
"###);

    struct WideProbe;
    impl<'de> serde_core::de::Visitor<'de> for WideProbe {
        type Value = (u64, u64);
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a wide integer")
        }
        fn visit_i128<E>(self, value: i128) -> Result<Self::Value, E>
        where
            E: serde_core::de::Error,
        {
            Ok((value as u64, (value >> 64) as u64))
        }
        fn visit_u128<E>(self, value: u128) -> Result<Self::Value, E>
        where
            E: serde_core::de::Error,
        {
            Ok((value as u64, (value >> 64) as u64))
        }
    }
    fn wide_oracle(text: &str, signed: bool) -> Result<(u64, u64), serde_json::Error> {
        let mut oracle = serde_json::Deserializer::from_str(text);
        if signed {
            serde_core::de::Deserializer::deserialize_i128(&mut oracle, WideProbe)
        } else {
            serde_core::de::Deserializer::deserialize_u128(&mut oracle, WideProbe)
        }
    }
    fn wide_error_variant(error: &serde_json::Error) -> &'static str {
        let message = error.to_string();
        if message.starts_with("number out of range") {
            "NumberOutOfRange"
        } else if message.starts_with("invalid number") {
            "InvalidNumber"
        } else {
            panic!("unexpected wide oracle error: {error}")
        }
    }

    println!("test \"missing json wide integer deserializers\" {{");
    let imin = i128::MIN.to_string();
    let imax = i128::MAX.to_string();
    let umax = u128::MAX.to_string();
    let uoverflow = "340282366920938463463374607431768211456".to_string();
    for (case, text, signed) in [
        (0usize, imin.as_str(), true),
        (1, imax.as_str(), true),
        (2, umax.as_str(), false),
        (3, "18446744073709551616", false),
        (4, "-1", true),
        (5, "-1", false),
        (6, uoverflow.as_str(), false),
        (7, "0001", false),
    ] {
        let expr = json_str_expr(text.as_bytes(), 0);
        let des = format!("Deserializer<MissingStrRead> {{ read: {expr}, scratch: [], remaining_depth: 128u8 }}");
        let method = if signed { "deserialize_i128" } else { "deserialize_u128" };
        println!("    let wd{case} = {des}");
        match wide_oracle(text, signed) {
            Ok((low, high)) => println!(
                "    assert match (try _mut_de__Deserializer_R__{method}<MissingStrRead, (u64, u64), WideProbe>(mut wd{case}, move WideProbe {{ }})) {{ .Ok(v) => v.0 == {low}u64 && v.1 == {high}u64, .Err(_) => false }}"
            ),
            Err(error) => println!(
                "    assert match (try _mut_de__Deserializer_R__{method}<MissingStrRead, (u64, u64), WideProbe>(mut wd{case}, move WideProbe {{ }})) {{ .Ok(_) => false, .Err(e) => e.value.err.line == {} && e.value.err.column == {} && match e.value.err.code {{ .{} => true, _ => false }} }}",
                error.line(),
                error.column(),
                wide_error_variant(&error)
            ),
        }
    }
    println!("}}");

    println!("test \"missing json wide private bodies direct\" {{");
    for (case, text, signed) in [(0usize, imin.as_str(), true), (1, umax.as_str(), false)] {
        let expr = json_str_expr(text.as_bytes(), 0);
        let des = format!("Deserializer<MissingStrRead> {{ read: {expr}, scratch: [], remaining_depth: 128u8 }}");
        let method = if signed { "do_deserialize_i128" } else { "do_deserialize_u128" };
        let (low, high) = wide_oracle(text, signed).unwrap();
        println!("    let wb{case} = {des}");
        println!(
            "    assert match (try de__Deserializer_R__{method}<MissingStrRead, (u64, u64), WideProbe>(mut wb{case}, move WideProbe {{ }})) {{ .Ok(v) => v.0 == {low}u64 && v.1 == {high}u64, .Err(_) => false }}"
        );
    }
    println!("}}");

    println!("test \"missing json wide parser and map keys\" {{");
    let u64max = u64::MAX.to_string();
    let number_oracle = u64max.parse::<serde_json::Number>().unwrap();
    let number_low = number_oracle.as_u64().unwrap();
    let expr = json_str_expr(u64max.as_bytes(), 0);
    println!("    let wp = Deserializer<MissingStrRead> {{ read: {expr}, scratch: [], remaining_depth: 128u8 }}");
    println!("    assert match (try de__Deserializer_R__parse_any_signed_number<MissingStrRead>(mut wp)) {{ .Ok(v) => match v {{ .U64 {{ field0: n }} => n == {number_low}u64, _ => false }}, .Err(_) => false }}");
    let qmin = format!("\"{}\"", imin);
    let qmax = format!("\"{}\"", umax);
    for (case, quoted, inner, signed) in [
        (0usize, qmin.as_str(), imin.as_str(), true),
        (1, qmax.as_str(), umax.as_str(), false),
    ] {
        let expr = json_str_expr(quoted.as_bytes(), 0);
        let method = if signed { "deserialize_i128" } else { "deserialize_u128" };
        let (low, high) = wide_oracle(inner, signed).unwrap();
        println!("    let wk{case} = Deserializer<MissingStrRead> {{ read: {expr}, scratch: [], remaining_depth: 128u8 }}");
        println!(
            "    assert match (try de__MapKey__a__R__{method}<MissingStrRead, (u64, u64), WideProbe>(mut wk{case}, move WideProbe {{ }})) {{ .Ok(v) => v.0 == {low}u64 && v.1 == {high}u64, .Err(_) => false }}"
        );
    }
    println!("}}");

    println!("test \"missing json reader constructors and fix position\" {{");
    println!("    let sf = de__Deserializer_read__SliceRead__a___from_slice([97, 10, 98])");
    println!("    assert sf.read.index == 0u64 && sf.read.baLen_slice == 3u64 && sf.read.baFull_slice[1] == 10u8 && sf.remaining_depth == 128u8");
    println!("    let st = de__Deserializer_read__StrRead__a___from_str(\"a\\nb\")");
    println!("    assert st.read.delegate.index == 0u64 && st.read.delegate.baLen_slice == 3u64 && st.remaining_depth == 128u8");
    let fix_text = "18446744073709551616";
    let expr = json_str_expr(fix_text.as_bytes(), 0);
    println!("    let fd = de__Deserializer_R__new<MissingStrRead>({expr})");
    println!("    let ff = error__Error_syntax(ErrorCode.ExpectedSomeValue, 0, 0)");
    println!("    let fixed = de__Deserializer_R__fix_position<MissingStrRead>(fd, move ff)");
    println!("    assert fixed.err.line == 1 && fixed.err.column == 0 && match fixed.err.code {{ .ExpectedSomeValue => true, _ => false }}");
    println!("}}");

    println!("test \"missing json pretty constructor direct\" {{");
    println!("    let pw: Vec<u8> = []");
    println!("    let ps = ser__Serializer_W__ser__PrettyFormatter__a___pretty<Vec<u8>>(move pw)");
    println!("    assert ps.writer.len() == 0u64 && ps.formatter.current_indent == 0u64 && ps.formatter.has_value == false && ps.formatter.indent.len() == 2u64 && ps.formatter.indent[0] == 32u8 && ps.formatter.indent[1] == 32u8");
    println!("}}");

}


fn blood_f64(v: f64) -> String {
    let s = format!("{v:?}");
    if s.contains('.') || !s.chars().any(|c| c == 'e' || c == 'E') {
        return s;
    }
    match s.find('e').or_else(|| s.find('E')) {
        Some(pos) => format!("{}.0{}", &s[..pos], &s[pos..]),
        None => s,
    }
}

pub fn rust_deque_sort_bodies() {
    use the_algorithms_rust::graph::{ford_fulkerson as ff_real, lee as lee_real};
        use the_algorithms_rust::math::trapezoidal_integral as ti_real;
    use the_algorithms_rust::string::generate_suffix_array_manber_myers as sa_real;

    // lee: the crate's own three cases cover reachable, unreachable and
    // source-equals-destination, plus the invalid-input -1 branches.
    println!("test \"stdmethods lee bfs deque\" {{");
    let mat_a: Vec<Vec<i32>> = vec![
        vec![1, 0, 1, 1, 1],
        vec![1, 0, 1, 0, 1],
        vec![1, 1, 1, 0, 1],
        vec![0, 0, 0, 0, 1],
        vec![1, 1, 1, 0, 1],
    ];
    for (case, (mat, source, dest)) in [
        (mat_a.clone(), (0usize, 0usize), (2usize, 1usize)),
        (mat_a.clone(), (0usize, 0usize), (3usize, 4usize)),
        (mat_a.clone(), (0usize, 0usize), (0usize, 0usize)),
        (vec![vec![0i32, 1], vec![1, 1]], (0usize, 0usize), (1usize, 1usize)),
    ]
    .into_iter()
    .enumerate()
    {
        let golden = lee_real(mat.clone(), source, dest);
        let rows: Vec<String> = mat
            .iter()
            .map(|row| format!("[{}]", row.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")))
            .collect();
        println!(
            "    assert lee([{}], ({}u64, {}u64), ({}u64, {}u64)) == {}i64",
            rows.join(", "),
            source.0,
            source.1,
            dest.0,
            dest.1,
            golden
        );
    }
    println!("}}");

    // ford_fulkerson: CLRS classic flow network plus the crate's small cases.
    println!("test \"stdmethods ford fulkerson\" {{");
    let clrs: Vec<Vec<usize>> = vec![
        vec![0, 16, 13, 0, 0, 0],
        vec![0, 0, 10, 12, 0, 0],
        vec![0, 4, 0, 0, 14, 0],
        vec![0, 0, 9, 0, 0, 20],
        vec![0, 0, 0, 7, 0, 4],
        vec![0, 0, 0, 0, 0, 0],
    ];
    for (case, (graph, source, sink)) in [
        (clrs.clone(), 0usize, 5usize),
        (
            vec![
                vec![0usize, 3, 0, 3, 0, 0],
                vec![0, 0, 4, 0, 0, 0],
                vec![0, 0, 0, 2, 8, 0],
                vec![0, 0, 1, 0, 0, 3],
                vec![0, 0, 0, 0, 0, 2],
                vec![0, 0, 0, 0, 0, 0],
            ],
            0usize,
            5usize,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let golden = ff_real(&graph, source, sink);
        let rows: Vec<String> = graph
            .iter()
            .map(|row| format!("[{}]", row.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")))
            .collect();
        println!("    let ff{case}: Vec<Vec<u64>> = [{}]", rows.join(", "));
        match golden {
            Ok(flow) => println!(
                "    assert ford_fulkerson(ff{case}, {source}u64, {sink}u64)? == {flow}u64"
            ),
            Err(_) => println!(
                "    assert match (try ford_fulkerson(ff{case}, {source}u64, {sink}u64)) {{ .Ok(_) => false, .Err(_) => true }}"
            ),
        }
    }
    println!("}}");

    // find_median / interquartile_range: odd/even lengths, duplicates,
    // negatives and the unordered NaN-adjacent inputs; the equality is exact
    // because the comparison chains are pure arithmetic on copies.
    println!("test \"stdmethods find median interquartile\" {{");
    for numbers in [
        vec![1.0f64, 2.0, 3.0, 4.0, 5.0],
        vec![4.0f64, 1.0, 3.0, 2.0],
        vec![2.0f64, 2.0, 2.0, 2.0],
        vec![-1.5f64, 0.0, 1.5, 1e308, -1e308],
        vec![7.0f64],
    ] {
        let lit = format!(
            "[{}]",
            numbers.iter().map(|v| blood_f64(*v)).collect::<Vec<_>>().join(", ")
        );
        let golden = iqr_original::find_median(&numbers).to_bits();
        println!("    assert find_median({lit}).to_bits() == {golden}u64");
        // A singleton has empty lower and upper halves. The Rust IQR
        // implementation panics on their medians and has no numeric result.
        if numbers.len() > 1 {
            let golden = iqr_original::interquartile_range(&numbers).to_bits();
            println!("    assert interquartile_range({lit}).to_bits() == {golden}u64");
        }
    }
    println!("}}");

    // trapezoidal_integral: pure float arithmetic; compare bit for bit on
    // several integrands and precision values.
    println!("test \"stdmethods trapezoidal integral\" {{");
    for (a, b, precision) in [(0.0f64, 1.0f64, 100u32), (0.0, 3.5, 1000), (-2.0, 2.0, 50)] {
        for (label, f) in [
            ("sq", (|x: f64| x * x) as fn(f64) -> f64),
            ("id", (|x: f64| x) as fn(f64) -> f64),
        ] {
            let golden = ti_real(a, b, f, precision);
            println!(
                "    assert trapezoidal_integral({a:?}f64, {b:?}f64, {{ (x: f64) -> f64 => {} }}, {precision}u32).to_bits() == {}u64",
                if label == "sq" { "x * x" } else { "x" },
                golden.to_bits()
            );
        }
    }
    println!("}}");

    // generate_suffix_array (manber-myers): repetitive, empty-ish and
    // reverse-sorted inputs.
    println!("test \"stdmethods suffix array\" {{");
    for input in ["banana", "abracadabra", "aaaa", "dcba"] {
        let golden = sa_real(input);
        println!(
            "    assert generate_suffix_array({input:?}) == [{}]",
            golden.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")
        );
    }
    println!("}}");

    // Queue chain: the crate's own test sequence drives enqueue/dequeue/
    // peek_front/peek_back/len/is_empty/drain/new/default through the public
    // API. `move value` is copied at the call, so ints are exact.
    println!("test \"stdmethods queue chain\" {{");
    println!("    let q: Queue<u64> = data_structures__queue__Queue_T__new()");
    println!("    assert data_structures__queue__Queue_T__is_empty(q)");
    println!("    data_structures__queue__Queue_T__enqueue(mut q, 8u64)");
    println!("    data_structures__queue__Queue_T__enqueue(mut q, 16u64)");
    println!("    assert !data_structures__queue__Queue_T__is_empty(q)");
    println!("    assert data_structures__queue__Queue_T__len(q) == 2u64");
    println!("    assert match data_structures__queue__Queue_T__peek_front(q) {{ .Some(v) => v == 8u64, .None => false }}");
    println!("    assert match data_structures__queue__Queue_T__peek_back(q) {{ .Some(v) => v == 16u64, .None => false }}");
    println!("    assert match data_structures__queue__Queue_T__dequeue(mut q) {{ .Some(v) => v == 8u64, .None => false }}");
    println!("    assert match data_structures__queue__Queue_T__dequeue(mut q) {{ .Some(v) => v == 16u64, .None => false }}");
    println!("    assert match data_structures__queue__Queue_T__dequeue(mut q) {{ .Some(_) => false, .None => true }}");
    println!("    data_structures__queue__Queue_T__enqueue(mut q, 1u64)");
    println!("    data_structures__queue__Queue_T__drain(mut q)");
    println!("    assert data_structures__queue__Queue_T__len(q) == 0u64");
    println!("    let qd: Queue<u64> = data_structures__queue__Queue_T__default()");
    println!("    assert data_structures__queue__Queue_T__is_empty(qd)");
    println!("}}");

    // Eulerian path solver: constructor plus degree initialization and the
    // start-node/has-path predicates. The methods are private in the crate,
    // so goldens come from the literal extraction in ep_original. Blood
    // sequencing mirrors Rust: new, initialize_degrees (mutates in place),
    // then the read-only predicates.
    println!("test \"stdmethods eulerian solver\" {{");
    for (case, adjacency) in [
        vec![
            vec![1usize, 2],
            vec![0, 2],
            vec![0, 1, 3],
            vec![2, 4],
            vec![3],
        ],
        vec![vec![1usize], vec![0, 2], vec![1, 3], vec![2]],
        vec![vec![1usize, 2, 3], vec![0], vec![0], vec![0]],
    ]
    .into_iter()
    .enumerate()
    {
        let rows: Vec<String> = adjacency
            .iter()
            .map(|row| format!("[{}]", row.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")))
            .collect();
        let lit = format!("[{}]", rows.join(", "));
        let mut solver = ep_original::EulerianPathSolver::new(adjacency.clone());
        solver.initialize_degrees();
        let has_path = solver.has_eulerian_path();
        let start_node = solver.get_start_node();
        println!("    let ep{case}: EulerianPathSolver = graph__eulerian_path__EulerianPathSolver_new({lit})");
        println!("    graph__eulerian_path__EulerianPathSolver_initialize_degrees(mut ep{case})");
        println!("    assert graph__eulerian_path__EulerianPathSolver_has_eulerian_path(ep{case}) == {has_path}");
        if has_path {
            println!("    assert graph__eulerian_path__EulerianPathSolver_get_start_node(ep{case}) == {start_node}u64");
        }
    }
    println!("}}");
}

type Partners = std::collections::HashMap<String, Option<String>>;

fn blood_partner(value: &Option<String>) -> String {
    match value {
        Some(name) => format!("Option<str>.Some({name:?})"),
        None => "Option<str>.None".into(),
    }
}

fn blood_partner_checks(map: &str, golden: &Partners) {
    let mut keys: Vec<_> = golden.keys().collect();
    keys.sort();
    println!("    assert {map}.len() == {}u64", golden.len());
    for key in keys {
        println!("    assert (try {map}.get({key:?})).ok() == Option<Option<str>>.Some({})", blood_partner(&golden[key]));
    }
}

/// Bodies that only `sort_by`, a deque or a private caller reaches.
pub fn rust_batch86_bodies() {
    use the_algorithms_rust::string::{
        duval_algorithm as duval_real, jaro_winkler_distance as jaro_real,
        shortest_palindrome as sp_real,
    };
    use the_algorithms_rust::conversions::binary_to_octal as b2o_real;
    use the_algorithms_rust::ciphers::{trifid_decrypt as td_real, trifid_encrypt as te_real};
    use the_algorithms_rust::backtracking::n_queens_solver as nq_real;

    // trifid encrypt/decrypt round-trip goldens on valid inputs plus the
    // error branches: alphabet without the padding character, duplicate
    // alphabet characters and a message character outside the alphabet.
    println!("test \"batch86 trifid encrypt decrypt\" {{");
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ.";
    let mut case = 0usize;
    for (message, period) in [("HELLOWORLD", 5usize), ("A", 1), ("ABCDEFGHIJKLMNOPQRSTUVWXYZ.", 3), ("THELAZYDOG", 4)] {
        for (op, blood_name) in [("enc", "trifid_encrypt"), ("dec", "trifid_decrypt")] {
            let golden = if op == "enc" { te_real(message, alphabet, period) } else { td_real(message, alphabet, period) };
            match golden {
                Ok(text) => {
                    println!("    assert match (try {blood_name}({message:?}, {alphabet:?}, {period})) {{ .Ok(v) => v == {text:?}, .Err(_) => false }}");
                }
                Err(_) => {
                    println!("    assert match (try {blood_name}({message:?}, {alphabet:?}, {period})) {{ .Ok(_) => false, .Err(_) => true }}");
                }
            }
            case += 1;
        }
    }
    for (message, alpha, period) in [
        ("HELLO", "ABC", 5usize),
        ("HELLO", "ABCDEFGHIJKLMNOPQRSTUVWXYZZ", 5),
        ("HELLo", "ABCDEFGHIJKLMNOPQRSTUVWXYZ.", 5),
    ] {
        for blood_name in ["trifid_encrypt", "trifid_decrypt"] {
            let golden = if blood_name == "trifid_encrypt" { te_real(message, alpha, period) } else { td_real(message, alpha, period) };
            match golden {
                Ok(text) => println!("    assert match (try {blood_name}({message:?}, {alpha:?}, {period})) {{ .Ok(v) => v == {text:?}, .Err(_) => false }}"),
                Err(_) => println!("    assert match (try {blood_name}({message:?}, {alpha:?}, {period})) {{ .Ok(_) => false, .Err(_) => true }}"),
            }
        }
    }
    println!("}}");
    let _ = case;

    // decrypt_part and encrypt_part literal copies: build the trigram map
    // exactly as trifid prepare does and compare parts directly.
    println!("test \"batch86 trifid parts\" {{");
    {
        use std::collections::HashMap;
        const TRIGRAMS: [&str; 27] = [
            "111", "112", "113", "121", "122", "123", "131", "132", "133", "211", "212", "213", "221",
            "222", "223", "231", "232", "233", "311", "312", "313", "321", "322", "323", "331", "332", "333",
        ];
        let mut reverse: HashMap<char, String> = HashMap::new();
        for (i, c) in alphabet.chars().enumerate() {
            reverse.insert(c, TRIGRAMS[i].to_string());
        }
        for part in ["HEL", "LOX", "ABC"] {
            let golden = batch86_trifid::decrypt_part(part, &reverse);
            println!("    let dp{case}m: Map<u32, str> = Map.new()");
            for c in alphabet.chars() {
                println!("    dp{case}m.insert({}, {:?})", c as u32, reverse[&c]);
            }
            println!("    let dp{case}r = decrypt_part({part:?}, dp{case}m)");
            println!("    assert dp{case}r == ({:?}, {:?}, {:?})", golden.0, golden.1, golden.2);
            case += 1;
        }
    }
    println!("}}");

    println!("test \"batch86 binary to octal\" {{");
    for input in ["", "0", "1", "101101", "11111111", "101010101010", "2", "10a1", " 101"] {
        match b2o_real(input) {
            Ok(text) => println!("    assert match (try binary_to_octal({input:?})) {{ .Ok(v) => v == {text:?}, .Err(_) => false }}"),
            Err(_) => println!("    assert match (try binary_to_octal({input:?})) {{ .Ok(_) => false, .Err(_) => true }}"),
        }
    }
    println!("}}");

    println!("test \"batch86 duval\" {{");
    for input in ["", "a", "abba", "abcabcab", "banana", "zzzyxzyx", "ababab"] {
        println!("    assert duval_algorithm({input:?}) == {:?}", duval_real(input));
        let chars: Vec<char> = input.chars().collect();
        println!("    assert factorize_duval({:?}) == {:?}", chars, batch86_duval::factorize_duval(&chars));
    }
    println!("}}");

    println!("test \"batch86 jaro winkler\" {{");
    for (a, b) in [("", ""), ("abc", "abc"), ("martha", "marhta"), ("dwayne", "duane"), ("abc", "xyz"), ("CRATE", "TRACE"), ("abcd", "abc")] {
        println!("    assert jaro_winkler_distance({a:?}, {b:?}).to_bits() == {}", jaro_real(a, b).to_bits());
        println!("    assert get_matched_characters({a:?}, {b:?}) == {:?}", batch86_jaro::get_matched_characters(a, b));
    }
    println!("}}");

    println!("test \"batch86 shortest palindrome\" {{");
    for input in ["", "a", "abcd", "aabba", "abacaba", "racecarx", "aaab"] {
        println!("    assert shortest_palindrome({input:?}) == {:?}", sp_real(input));
    }
    println!("}}");

    for n in [1usize, 4, 5] {
        println!("test \"batch86 nqueens n{n}\" {{");
        let golden = nq_real(n);
        println!("    assert n_queens_solver({n}) == {:?}", golden);
        let mut solver = batch86_nq::NQueensSolver::new(n);
        let copy_golden = solver.solve();
        println!("    let nq{n}s = backtracking__n_queens__NQueensSolver_new({n})");
        println!("    assert backtracking__n_queens__NQueensSolver_solve(mut nq{n}s) == {:?}", copy_golden);
        let mut helper_solver = batch86_nq::NQueensSolver::new(n);
        helper_solver.solve_helper(0);
        println!("    let nq{n}h = backtracking__n_queens__NQueensSolver_new({n})");
        println!("    backtracking__n_queens__NQueensSolver_solve_helper(mut nq{n}h, 0)");
        println!("    assert nq{n}h.solutions == {:?}", helper_solver.solutions);
        println!("}}");
    }
}

mod batch86_trifid {
    include!("batch86_trifid.rs");
}
mod batch86_jaro {
    include!("batch86_jaro.rs");
}
mod batch86_duval {
    include!("batch86_duval.rs");
}
mod batch86_nq {
    include!("batch86_nq.rs");
}

impl hash_table_original::Hashable for u32 {
    fn hash(&self) -> usize { *self as usize }
}

fn rust_collection_bodies() {
    let edges = [(0u32, 1u32), (0, 2), (0, 1), (1, 0), (1, 3), (2, 4), (3, 3)];
    let graph = dfs_original::Graph::new(
        (0..6).map(dfs_original::Vertex::from).collect(),
        edges.into_iter().map(dfs_original::Edge::from).collect(),
    );
    println!("test \"depth first search preserves traversal and neighbor order\" {{");
    let vertices = (0..6).map(|v| format!("Vertex {{ field0: {v}u32 }}")).collect::<Vec<_>>().join(", ");
    let links = edges.iter().map(|(a,b)| format!("Edge_2 {{ field0: {a}u32, field1: {b}u32 }}")).collect::<Vec<_>>().join(", ");
    println!("    let graph = graph__depth_first_search__Graph_new([{vertices}], [{links}])");
    for root in 0..6u32 {
        let start = dfs_original::Vertex::from(root);
        let vertex = format!("Vertex {{ field0: {root}u32 }}");
        let neighbors = start.neighbors(&graph);
        println!("    let ns{root} = graph__depth_first_search__Vertex_neighbors({vertex}, graph)");
        println!("    assert ns{root}.len() == {}u64", neighbors.len());
        for (i, neighbor) in neighbors.iter().enumerate() {
            println!("    assert ns{root}[{i}].field0 == {}u32", neighbor.value());
        }
        for goal in 0..6u32 {
            let call = format!("depth_first_search(graph, {vertex}, Vertex {{ field0: {goal}u32 }})");
            match dfs_original::depth_first_search(&graph, start, goal.into()) {
                Some(history) => {
                    let checks = history.iter().enumerate()
                        .map(|(i, v)| format!(" && h[{i}] == {v}u32"))
                        .collect::<String>();
                    println!("    assert match {call} {{ .Some(h) => h.len() == {}u64{checks}, .None => false }}", history.len());
                }
                None => println!("    assert {call} is .None"),
            }
        }
    }
    println!("}}");
    println!("test \"missing letters and pangram categories\" {{");
    for (i, text) in ["", "Aa! é", "abcdefghijklmnopqrstuvwxyz", "The quick brown fox jumps over the lazy dog", "ABCDefghijklmnopqrstuvwxyz", "abcabc"].into_iter().enumerate() {
        let status = the_algorithms_rust::string::is_pangram(text);
        let missing = lipogram_original::compute_missing(text);
        println!("    assert is_pangram({text:?}) is .{status:?}");
        println!("    let missing{i} = compute_missing({text:?})");
        println!("    assert missing{i}.len() == {}u64", missing.len());
        for letter in 'a'..='z' {
            println!("    assert missing{i}.contains({}u32) == {}", letter as u32, missing.contains(&letter));
        }
    }
    println!("}}");
}

pub fn rust_private_order_bodies() {
    rust_collection_bodies();
    use self::{point_order_original as order, stable_matching_original as stable};
    use std::collections::{HashMap, VecDeque};

    println!("test \"private point orders\" {{");
    let values = [-1.5f64, -0.0, 0.0, 2.0, 1e308];
    for a in values {
        for b in values {
            println!("    assert f64_cmp({}, {}) is .{:?}", blood_f64(a), blood_f64(b), order::f64_cmp(&a, &b));
            for c in values {
                let (p, q) = (order::Point { x: a, y: b }, order::Point { x: b, y: c });
                let args = format!(
                    "Point {{ x: {}, y: {} }}, Point {{ x: {}, y: {} }}",
                    blood_f64(a), blood_f64(b), blood_f64(b), blood_f64(c)
                );
                println!("    assert cmp_x({args}) is .{:?}", order::cmp_x(&p, &q));
                println!("    assert point_min({args}) is .{:?}", order::point_min(&&p, &&q));
            }
        }
    }
    println!("}}");

    println!("test \"private hash table constructors\" {{");
    for name in ["new", "default"] {
        struct Key;
        impl PartialEq for Key { fn eq(&self, _: &Self) -> bool { true } }
        impl hash_table_original::Hashable for Key { fn hash(&self) -> usize { 0 } }
        let golden: hash_table_original::HashTable<Key, i32> = if name == "new" {
            hash_table_original::HashTable::new()
        } else {
            Default::default()
        };
        println!("    let table_{name} = data_structures__hash_table__HashTable_K__V__{name}<i32, i32>()");
        println!("    assert table_{name}.elements.len() == {}u64 && table_{name}.count == {}u64", golden.elements.len(), golden.count);
        println!("    let filled_{name}: u64 = 0");
        println!("    for bucket in table_{name}.elements {{ filled_{name} = filled_{name} + bucket.len() }}");
        println!("    assert filled_{name} == {}u64", golden.elements.iter().map(|bucket| bucket.len()).sum::<usize>());
    }
    println!("}}");

    println!("impl BaTrait_data_structures_hash_table_Hashable for u32 {{ fn hash(k: Self) -> u64 {{ k.to_u64() }} }}");
    println!("test \"hash table search keeps the first matching entry in a collision chain\" {{");
    let mut table = hash_table_original::HashTable::new();
    println!("    let table = data_structures__hash_table__HashTable_K__V__new<u32, i32>()");
    for (k, v) in [(1u32, 3), (3001, 4), (1, 5), (6001, -2)] {
        table.insert(k, v);
        println!("    data_structures__hash_table__HashTable_K__V__insert<u32, i32>(mut table, {k}u32, {v}i32)");
    }
    println!("    assert table.count == {}u64", table.count);
    table.resize();
    println!("    data_structures__hash_table__HashTable_K__V__resize<u32, i32>(mut table)");
    println!("    assert table.elements.len() == {}u64", table.elements.len());
    for key in [1, 3001, 6001, 9001, 0] {
        let call = format!("data_structures__hash_table__HashTable_K__V__search<u32, i32>(table, {key}u32)");
        if let Some(value) = table.search(key) {
            println!("    assert match {call} {{ .Some(v) => v == {value}, .None => false }}");
        } else {
            println!("    assert {call} is .None");
        }
    }
    println!("}}");
    println!("test \"hash table grows at the load threshold and keeps duplicate order\" {{");
    let mut table = hash_table_original::HashTable::new();
    let threshold = table.elements.len() * 3 / 4;
    println!("    let table = data_structures__hash_table__HashTable_K__V__new<u32, i32>()");
    println!("    let i = 0u32");
    println!("    while i < {threshold}u32 {{");
    println!("        data_structures__hash_table__HashTable_K__V__insert<u32, i32>(mut table, i, i.to_i32())");
    println!("        i += 1u32");
    println!("    }}");
    for i in 0..threshold as u32 {
        table.insert(i, i as i32);
    }
    println!("    assert table.elements.len() == {}u64", table.elements.len());
    table.insert(1, -1);
    println!("    data_structures__hash_table__HashTable_K__V__insert<u32, i32>(mut table, 1u32, -1)");
    println!("    assert table.elements.len() == {}u64", table.elements.len());
    println!("    assert table.count == {}u64", table.count);
    for key in [0, 1, threshold as u32 - 1] {
        let value = table.search(key).unwrap();
        println!("    assert match data_structures__hash_table__HashTable_K__V__search<u32, i32>(table, {key}u32) {{ .Some(v) => v == {value}, .None => false }}");
    }
    println!("}}");
    println!("test \"private dinic bfs\" {{");
    let graphs: [(usize, usize, usize, &[(usize, usize, i32)]); 4] = [
        (1, 6, 6, &[(1, 2, 16), (1, 4, 13), (2, 3, 12), (3, 4, 9), (3, 6, 20), (4, 2, 4), (4, 5, 14), (5, 3, 7), (5, 6, 4)]),
        (0, 3, 3, &[(0, 1, 5), (1, 2, 0), (2, 3, 7)]),
        (0, 2, 2, &[(0, 1, 1), (1, 0, 1), (1, 2, 1)]),
        (0, 1, 1, &[]),
    ];
    for (i, (source, sink, count, edges)) in graphs.into_iter().enumerate() {
        let mut flow = dinic_original::DinicMaxFlow::<i32>::new(source, sink, count);
        for &(a, b, capacity) in edges { flow.add_edge(a, b, capacity); }
        // The caller marks the source before the search.
        flow.level[source] = 1;
        let list = |values: &[usize]| values.iter().map(|v| format!("{v}u64")).collect::<Vec<_>>().join(", ");
        println!(
            "    let flow{i} = DinicMaxFlow<i32> {{ level: [{}], last_edge: [{}], network_solved: false, source: {source}u64, sink: {sink}u64, num_edges: {}u64, num_vertices: {count}u64, adj: [{}], edges: [{}] }}",
            list(&flow.level), list(&flow.last_edge), flow.num_edges,
            flow.adj.iter().map(|row| format!("[{}]", list(row))).collect::<Vec<_>>().join(", "),
            flow.edges.iter().map(|e| format!("FlowEdge<i32> {{ sink: {}u64, capacity: {}i32, flow: {}i32 }}", e.sink, e.capacity, e.flow)).collect::<Vec<_>>().join(", ")
        );
        let golden = flow.bfs();
        println!("    assert graph__dinic_maxflow__DinicMaxFlow_T__bfs<i32>(mut flow{i}) == {golden}");
        println!("    assert flow{i}.level == [{}]", list(&flow.level));
    }
    println!("}}");

    let ranks = HashMap::from([("w".to_string(), HashMap::from([("a".to_string(), 0usize), ("b".to_string(), 1)]))]);
    let preferences = HashMap::from([("a".to_string(), vec!["w".to_string()]), ("b".to_string(), vec!["w".to_string()])]);
    println!("test \"private stable matching steps\" {{");
    for (i, (man, partner)) in [("a", None), ("a", Some("b")), ("b", Some("a"))].into_iter().enumerate() {
        for direct in [false, true] {
            let id = format!("{i}{}", if direct { "e" } else { "p" });
            let partner: Option<String> = partner.map(Into::into);
            let mut free: VecDeque<String> = VecDeque::from(["z".to_string()]);
            let mut current: Partners = HashMap::from([("w".to_string(), partner.clone())]);
            let mut engaged: Partners = HashMap::from([("a".to_string(), None)]);
            let mut next = HashMap::from([(man.to_string(), 0usize)]);
            println!("    let free{id}: Vec<str> = [\"z\"]");
            println!("    let current{id}: Map<str, Option<str>> = Map.new()");
            println!("    current{id}.insert(\"w\", {})", blood_partner(&partner));
            println!("    let engaged{id}: Map<str, Option<str>> = Map.new()");
            println!("    engaged{id}.insert(\"a\", Option<str>.None)");
            if direct {
                stable::engage_man(man, "w", &mut free, &mut current, &mut engaged, partner.clone());
                println!("    engage_man({man:?}, \"w\", mut free{id}, mut current{id}, mut engaged{id}, {})", blood_partner(&partner));
            } else {
                stable::process_proposal(man, &mut free, &mut current, &mut engaged, &mut next, &preferences, &ranks);
                println!("    let next{id}: Map<str, u64> = Map.new()");
                println!("    next{id}.insert({man:?}, 0u64)");
                println!("    let preferences{id}: Map<str, Vec<str>> = Map.new()");
                println!("    preferences{id}.insert(\"a\", [\"w\"])");
                println!("    preferences{id}.insert(\"b\", [\"w\"])");
                println!("    let rank{id}: Map<str, u64> = Map.new()");
                println!("    rank{id}.insert(\"a\", 0u64)");
                println!("    rank{id}.insert(\"b\", 1u64)");
                println!("    let ranks{id}: Map<str, Map<str, u64>> = Map.new()");
                println!("    ranks{id}.insert(\"w\", rank{id})");
                println!("    process_proposal({man:?}, mut free{id}, mut current{id}, mut engaged{id}, mut next{id}, preferences{id}, ranks{id})");
                println!("    assert (try next{id}.get({man:?})).ok() == Option<u64>.Some({}u64)", next[man]);
            }
            let names: Vec<_> = free.iter().map(|name| format!("{name:?}")).collect();
            println!("    assert free{id} == [{}]", names.join(", "));
            blood_partner_checks(&format!("current{id}"), &current);
            blood_partner_checks(&format!("engaged{id}"), &engaged);
        }
    }
    println!("}}");
}
