// Verbatim extractions for the f32 transcendental block:
// sinc/lanczos/lanczos3_kernel from image/src/imageops/sample.rs (private fns,
// visibility widened — not part of the compared body),
// gaussian_weight from imageproc/src/filter/bilateral.rs,
// Projection::rotate from imageproc/src/geometric_transformations.rs with a
// field-identical Projection/TransformationClass scaffold.

//  not part of the compared arithmetic)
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

pub fn sinc_probe(seed: u64) -> u64 {
    let x = (seed % 100) as f32 * 0.05;
    (lanczos3_kernel(x) * 1000.0 + sinc(x * 0.5) * 500.0) as u64
}

pub fn gaussian_probe(seed: u64) -> u64 {
    let xs = (seed % 20) as f32 * 0.3;
    (gaussian_weight(xs, 2.0 + (seed % 3) as f32) * 1000.0) as u64
}

pub fn rotate_probe(seed: u64) -> u64 {
    let theta = (seed % 100) as f32 * 0.063;
    let p = Projection::rotate(theta);
    let mut h = 0u64;
    for v in p.transform {
        h = h.wrapping_mul(31).wrapping_add(v.to_bits() as u64);
    }
    for v in p.inverse {
        h = h.wrapping_mul(31).wrapping_add(v.to_bits() as u64);
    }
    h
}

pub fn f32_effect_probe(seed: u64) -> u64 {
    let mut order = 0u64;
    // receiver and argument side effects: single evaluation, receiver first
    let r = { order = order * 10 + 1; (seed % 10) as f32 + 1.0 }
        .atan2({ order = order * 10 + 2; 2.0f32 });
    let (s, c) = { order += 1; 0.5f32 }.sin_cos();
    ((r + s + c) * 1000.0) as u64 + order
}

pub fn f32_literal_probe(seed: u64) -> u64 {
    // unsuffixed literals inferred as f32 from use
    let x: f32 = 0.75;
    let a = x.sin() + x.cos();
    let y: f32 = 2.0;
    let b = y.ln() + y.exp();
    ((a + b) * 100.0) as u64 + seed % 3
}
