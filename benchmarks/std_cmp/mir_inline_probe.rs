// Verbatim bodies unlocked by dependency-MIR inlining. Scaffolding is noted
// per type; only small constructors/traits needed to execute those bodies.

// ---- verbatim Rust/src/navigation/bearing.rs
use std::f64::consts::PI;

pub fn bearing(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let lat1 = lat1 * PI / 180.0;
    let lng1 = lng1 * PI / 180.0;

    let lat2 = lat2 * PI / 180.0;
    let lng2 = lng2 * PI / 180.0;

    let delta_longitude = lng2 - lng1;

    let y = delta_longitude.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * delta_longitude.cos();

    let mut brng = y.atan2(x);
    brng = brng.to_degrees();

    (brng + 360.0) % 360.0
}

// ---- verbatim Rust/src/conversions/rectangular_to_polar.rs
pub fn rectangular_to_polar(real: f64, imag: f64) -> (f64, f64) {
    let magnitude = (real.powi(2) + imag.powi(2)).sqrt();
    let angle = imag.atan2(real).to_degrees();

    (
        round_to_two_decimals(magnitude),
        round_to_two_decimals(angle),
    )
}

fn round_to_two_decimals(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

// ---- verbatim Rust/src/general/huffman_encoding.rs ordering implementation
use std::cmp::Ordering;
use std::f32;

pub struct HuffmanNode {
    pub left: Option<Box<HuffmanNode>>,
    pub right: Option<Box<HuffmanNode>>,
    pub symbol: Option<u8>,
    pub frequency: u64,
}

impl PartialEq for HuffmanNode {
    fn eq(&self, other: &Self) -> bool {
        self.frequency == other.frequency
    }
}

impl PartialOrd for HuffmanNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Eq for HuffmanNode {}

impl Ord for HuffmanNode {
    fn cmp(&self, other: &Self) -> Ordering {
        self.frequency.cmp(&other.frequency).reverse()
    }
}

// ---- verbatim imageproc/src/filter/mod.rs Gaussian bodies
fn gaussian_pdf(x: f32, sigma: f32) -> f32 {
    // Equation derived from <https://en.wikipedia.org/wiki/Gaussian_function>
    (sigma * (2.0 * f32::consts::PI).sqrt()).recip() * (-x.powi(2) / (2.0 * sigma.powi(2))).exp()
}

fn gaussian_kernel_f32(sigma: f32) -> Vec<f32> {
    let kernel_radius = (2.0 * sigma).ceil() as usize;
    let mut kernel_data = vec![0.0; 2 * kernel_radius + 1];
    for i in 0..kernel_radius + 1 {
        let value = gaussian_pdf(i as f32, sigma);
        kernel_data[kernel_radius + i] = value;
        kernel_data[kernel_radius - i] = value;
    }
    let sum: f32 = kernel_data.iter().sum();
    kernel_data.iter_mut().for_each(|x| *x /= sum);

    kernel_data
}

// ---- verbatim image/src/imageops/sample.rs Gaussian bodies
pub(crate) fn gaussian(x: f32, r: f32) -> f32 {
    ((2.0 * f32::consts::PI).sqrt() * r).recip() * (-x.powi(2) / (2.0 * r.powi(2))).exp()
}

pub(crate) fn gaussian_kernel(x: f32) -> f32 {
    gaussian(x, 0.5)
}

// ---- verbatim image/src/images/generic_image.rs Pixels::size_hint over a
// minimal GenericImageView scaffold. The pixel type and image representation are
// scaffolding; the compared iterator state arithmetic is verbatim.
pub trait GenericImageView {
    type Pixel;
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel;
}

pub struct Pixels<'a, I: ?Sized + 'a> {
    image: &'a I,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl<I: GenericImageView> Iterator for Pixels<'_, I> {
    type Item = (u32, u32, I::Pixel);

    fn next(&mut self) -> Option<(u32, u32, I::Pixel)> {
        if self.y >= self.height {
            return None;
        }

        let pixel = self.image.get_pixel(self.x, self.y);
        let p = (self.x, self.y, pixel);

        self.x += 1;

        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }

        Some(p)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let total = u64::from(self.width) * u64::from(self.height);
        let done = u64::from(self.width) * u64::from(self.y) + u64::from(self.x);

        let n = total
            .checked_sub(done)
            .and_then(|n| usize::try_from(n).ok());

        if let Some(n) = n {
            (n, Some(n))
        } else {
            (usize::MAX, None)
        }
    }
}

struct DummyImage;
impl GenericImageView for DummyImage {
    type Pixel = u8;
    fn get_pixel(&self, _x: u32, _y: u32) -> u8 { 0 }
}

// ---- verbatim image/src/io/limits.rs usize wrappers over a minimal error
// scaffold. The compared limit arithmetic and conversion branches are verbatim.
#[derive(Clone, Copy)]
pub enum LimitErrorKind {
    InsufficientMemory,
}

pub struct LimitError {
    kind: LimitErrorKind,
}

impl LimitError {
    fn from_kind(kind: LimitErrorKind) -> Self {
        LimitError { kind }
    }
}

pub enum ImageError {
    Limits(LimitError),
}

pub type ImageResult<T> = Result<T, ImageError>;

pub struct Limits {
    pub max_alloc: Option<u64>,
}

impl Limits {
    pub fn reserve(&mut self, amount: u64) -> ImageResult<()> {
        if let Some(max_alloc) = self.max_alloc.as_mut() {
            if *max_alloc < amount {
                return Err(ImageError::Limits(LimitError::from_kind(
                    LimitErrorKind::InsufficientMemory,
                )));
            }

            *max_alloc -= amount;
        }

        Ok(())
    }

    pub fn reserve_usize(&mut self, amount: usize) -> ImageResult<()> {
        match u64::try_from(amount) {
            Ok(n) => self.reserve(n),
            Err(_) if self.max_alloc.is_some() => Err(ImageError::Limits(
                LimitError::from_kind(LimitErrorKind::InsufficientMemory),
            )),
            Err(_) => {
                // Out of bounds, but we weren't asked to consider any limit.
                Ok(())
            }
        }
    }

    pub fn free(&mut self, amount: u64) {
        if let Some(max_alloc) = self.max_alloc.as_mut() {
            *max_alloc = max_alloc.saturating_add(amount);
        }
    }

    pub fn free_usize(&mut self, amount: usize) {
        match u64::try_from(amount) {
            Ok(n) => self.free(n),
            Err(_) if self.max_alloc.is_some() => {
                panic!("max_alloc is set, we should have exited earlier when the reserve failed");
            }
            Err(_) => {
                // Out of bounds, but we weren't asked to consider any limit.
            }
        }
    }
}

fn bits32(x: f32) -> u32 {
    if x.is_nan() { 0x7fc00000 } else { x.to_bits() }
}

fn bits64(x: f64) -> u64 {
    if x.is_nan() { 0x7ff8000000000000 } else { x.to_bits() }
}

fn angle(seed: u64, shift: u32) -> f64 {
    (((seed >> shift) % 4096) as i32 - 2048) as f64 / 16.0
}

pub fn bearing_probe(seed: u64) -> u64 {
    bits64(bearing(angle(seed, 0), angle(seed, 12), angle(seed, 24), angle(seed, 36)))
}

pub fn polar_probe(seed: u64) -> u64 {
    let (magnitude, angle) = rectangular_to_polar(angle(seed, 7), angle(seed, 29));
    bits64(magnitude) ^ bits64(angle).rotate_left(1)
}

fn node(frequency: u64, symbol: Option<u8>) -> HuffmanNode {
    HuffmanNode { left: None, right: None, symbol, frequency }
}

pub fn huffman_order_probe(seed: u64) -> u64 {
    let a = node(seed % 97, Some(1u8));
    let b = node((seed >> 8) % 97, Some(2u8));
    let cmp = match a.cmp(&b) { Ordering::Less => 0, Ordering::Equal => 1, Ordering::Greater => 2 };
    let partial = match a.partial_cmp(&b) { Some(Ordering::Less) => 0, Some(Ordering::Equal) => 1, Some(Ordering::Greater) => 2, None => 3 };
    cmp * 4 + partial
}

fn positiveish_f32(seed: u64, shift: u32) -> f32 {
    ((seed >> shift) % 512) as f32 / 64.0
}

fn signed_f32(seed: u64, shift: u32) -> f32 {
    (((seed >> shift) % 1024) as i32 - 512) as f32 / 64.0
}

pub fn gaussian_probe(seed: u64) -> u64 {
    let a = bits32(gaussian(signed_f32(seed, 0), positiveish_f32(seed, 16)));
    let b = bits32(gaussian_kernel(signed_f32(seed, 32)));
    (a as u64) << 32 | b as u64
}

pub fn gaussian_pdf_probe(seed: u64) -> u64 {
    bits32(gaussian_pdf(signed_f32(seed, 8), positiveish_f32(seed, 24))) as u64
}

pub fn gaussian_kernel_probe(seed: u64) -> u64 {
    let kernel = gaussian_kernel_f32(positiveish_f32(seed, 12));
    let mut hash = kernel.len() as u64;
    for value in kernel {
        hash = hash.wrapping_mul(131).wrapping_add(bits32(value) as u64);
    }
    hash
}

pub fn pixels_size_hint_probe(seed: u64) -> u64 {
    let width = (seed % 9) as u32;
    let height = ((seed >> 8) % 9) as u32;
    let (x, y) = if width == 0 || height == 0 {
        (0, 0)
    } else {
        let y = ((seed >> 24) as u32) % (height + 1);
        let x = if y == height { 0 } else { ((seed >> 16) as u32) % width };
        (x, y)
    };
    let image = DummyImage;
    let pixels = Pixels { image: &image, x, y, width, height };
    let (lower, upper) = pixels.size_hint();
    (lower as u64).wrapping_mul(131).wrapping_add(upper.map_or(0, |n| n as u64 + 1))
}

pub fn limits_probe(seed: u64) -> u64 {
    let initial = if seed & 1 == 0 { None } else { Some(((seed >> 8) % 700) as u64) };
    let free_amount = ((seed >> 20) % 500) as usize;
    let reserve_amount = ((seed >> 36) % 900) as usize;
    let mut limits = Limits { max_alloc: initial };
    limits.free_usize(free_amount);
    let after_free = limits.max_alloc.unwrap_or(1000000);
    let failed = limits.reserve_usize(reserve_amount).is_err() as u64;
    let after_reserve = limits.max_alloc.unwrap_or(1000000);
    after_free.wrapping_mul(1_000_003).wrapping_add(after_reserve.wrapping_mul(101)).wrapping_add(failed)
}
