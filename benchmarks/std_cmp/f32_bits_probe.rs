// The f32 bodies of f32_probe.rs compared on raw bits instead of rounded
// integers. The sign and payload of a NaN are not specified by Rust.
fn sinc(t: f32) -> f32 {
    let a = t * std::f32::consts::PI;

    if t == 0.0 {
        1.0
    } else {
        a.sin() / a
    }
}

fn lanczos(x: f32, t: f32) -> f32 {
    if x.abs() < t {
        sinc(x) * sinc(x / t)
    } else {
        0.0
    }
}

pub(crate) fn lanczos3_kernel(x: f32) -> f32 {
    lanczos(x, 3.0)
}

fn gaussian_weight(x_squared: f32, sigma_squared: f32) -> f32 {
    (-0.5 * x_squared / sigma_squared).exp()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransformationClass {
    Translation,
    Affine,
    Projection,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    pub transform: [f32; 9],
    pub inverse: [f32; 9],
    pub class: TransformationClass,
}

impl Projection {
    /// A clockwise rotation around the top-left corner of the image by theta radians.
    #[rustfmt::skip]
    pub fn rotate(theta: f32) -> Projection {
        let (s, c) = theta.sin_cos();
        Projection {
            transform: [
                  c,  -s, 0.0,
                  s,   c, 0.0,
                0.0, 0.0, 1.0
            ],
            inverse: [
                  c,   s, 0.0,
                 -s,   c, 0.0,
                0.0, 0.0, 1.0
            ],
            class: TransformationClass::Affine,
        }
    }
}

fn bits(x: f32) -> u32 {
    if x.is_nan() { 0x7fc00000 } else { x.to_bits() }
}

pub fn unary_bits(op: u8, raw: u32) -> u32 {
    let x = f32::from_bits(raw);
    bits(match op % 14 {
        0 => x.sin(),
        1 => x.cos(),
        2 => x.tan(),
        3 => x.asin(),
        4 => x.acos(),
        5 => x.atan(),
        6 => x.sinh(),
        7 => x.cosh(),
        8 => x.tanh(),
        9 => x.exp(),
        10 => x.exp2(),
        11 => x.ln(),
        12 => x.log2(),
        _ => x.log10(),
    })
}

pub fn atan2_bits(y: u32, x: u32) -> u32 {
    bits(f32::from_bits(y).atan2(f32::from_bits(x)))
}

pub fn sin_cos_bits(raw: u32) -> u64 {
    let (s, c) = f32::from_bits(raw).sin_cos();
    (bits(s) as u64) << 32 | bits(c) as u64
}

pub fn sinc_bits(raw: u32) -> u32 {
    bits(sinc(f32::from_bits(raw)))
}

pub fn lanczos_bits(n: i16, t: u8) -> u32 {
    bits(lanczos(n as f32 / 4096.0, t as f32 / 32.0))
}

pub fn lanczos3_bits(n: i16) -> u32 {
    bits(lanczos3_kernel(n as f32 / 8192.0))
}

pub fn gaussian_bits(x: u32, sigma: u32) -> u32 {
    bits(gaussian_weight(f32::from_bits(x), f32::from_bits(sigma)))
}

pub fn rotate_bits(raw: u32, index: u8) -> u64 {
    let p = Projection::rotate(f32::from_bits(raw));
    let i = (index % 9) as usize;
    (bits(p.transform[i]) as u64) << 32 | bits(p.inverse[i]) as u64
}
