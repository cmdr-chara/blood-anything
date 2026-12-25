use std::io::Write;
#[derive(Clone, Copy)]
pub struct Rgb<T>(pub [T; 3]);
#[derive(Clone, Copy)]
pub struct Rgba<T>(pub [T; 4]);

impl<T: Copy> Rgb<T> {
    fn apply<F>(&mut self, mut f: F) where F: FnMut(T) -> T {
        for v in &mut self.0 { *v = f(*v) }
    }
    fn apply_with_alpha<F, G>(&mut self, mut f: F, mut g: G)
    where F: FnMut(T) -> T, G: FnMut(T) -> T {
        const ALPHA: usize = 3;
        for v in self.0[..ALPHA].iter_mut() { *v = f(*v) }
        if let Some(v) = self.0.get_mut(ALPHA) { *v = g(*v) }
    }
    fn apply2<F>(&mut self, other: &Rgb<T>, mut f: F) where F: FnMut(T, T) -> T {
        for (a, &b) in self.0.iter_mut().zip(other.0.iter()) { *a = f(*a, b) }
    }
}

impl<T: Copy> Rgba<T> {
    fn apply<F>(&mut self, mut f: F) where F: FnMut(T) -> T {
        for v in &mut self.0 { *v = f(*v) }
    }
    fn apply_with_alpha<F, G>(&mut self, mut f: F, mut g: G)
    where F: FnMut(T) -> T, G: FnMut(T) -> T {
        const ALPHA: usize = 3;
        for v in self.0[..ALPHA].iter_mut() { *v = f(*v) }
        if let Some(v) = self.0.get_mut(ALPHA) { *v = g(*v) }
    }
    fn apply2<F>(&mut self, other: &Rgba<T>, mut f: F) where F: FnMut(T, T) -> T {
        for (a, &b) in self.0.iter_mut().zip(other.0.iter()) { *a = f(*a, b) }
    }
}

#[derive(Clone, Copy)]
pub struct Luma<T>(pub [T; 1]);
#[derive(Clone, Copy)]
pub struct LumaA<T>(pub [T; 2]);

impl<T: Copy> Luma<T> {
    fn apply<F>(&mut self, mut f: F) where F: FnMut(T) -> T {
        for v in &mut self.0 { *v = f(*v) }
    }
    fn apply_with_alpha<F, G>(&mut self, mut f: F, mut g: G)
    where F: FnMut(T) -> T, G: FnMut(T) -> T {
        const ALPHA: usize = 1;
        for v in self.0[..ALPHA].iter_mut() { *v = f(*v) }
        if let Some(v) = self.0.get_mut(ALPHA) { *v = g(*v) }
    }
    fn apply2<F>(&mut self, other: &Luma<T>, mut f: F) where F: FnMut(T, T) -> T {
        for (a, &b) in self.0.iter_mut().zip(other.0.iter()) { *a = f(*a, b) }
    }
}

impl<T: Copy> LumaA<T> {
    fn apply<F>(&mut self, mut f: F) where F: FnMut(T) -> T {
        for v in &mut self.0 { *v = f(*v) }
    }
    fn apply_with_alpha<F, G>(&mut self, mut f: F, mut g: G)
    where F: FnMut(T) -> T, G: FnMut(T) -> T {
        const ALPHA: usize = 1;
        for v in self.0[..ALPHA].iter_mut() { *v = f(*v) }
        if let Some(v) = self.0.get_mut(ALPHA) { *v = g(*v) }
    }
    fn apply2<F>(&mut self, other: &LumaA<T>, mut f: F) where F: FnMut(T, T) -> T {
        for (a, &b) in self.0.iter_mut().zip(other.0.iter()) { *a = f(*a, b) }
    }
}

pub fn pixel_apply_probe(n: u32) -> u64 {
    let add = (n % 20) as u8;
    let mut rgb = Rgb([1u8, 2, 3]);
    rgb.apply(|v| v.wrapping_add(add));
    rgb.apply_with_alpha(|v| v.wrapping_add(1), |v| v.wrapping_add(2));
    let other = Rgb([3u8, 2, 1]);
    rgb.apply2(&other, |a, b| a.wrapping_add(b));
    let mut rgba = Rgba([1u8, 2, 3, 4]);
    rgba.apply(|v| v.wrapping_add(add));
    rgba.apply_with_alpha(|v| v.wrapping_add(1), |v| v.wrapping_add(2));
    let other = Rgba([4u8, 3, 2, 1]);
    rgba.apply2(&other, |a, b| a.wrapping_add(b));
    let mut out = 0u64;
    for x in rgb.0 { out = out.wrapping_mul(31) + x as u64 }
    for x in rgba.0 { out = out.wrapping_mul(31) + x as u64 }
    out
}

pub fn luma_apply_probe(n: u32) -> u64 {
    let add = (n % 20) as u8;
    let mut luma = Luma([1u8]);
    luma.apply(|v| v.wrapping_add(add));
    luma.apply_with_alpha(|v| v.wrapping_add(1), |v| v.wrapping_add(2));
    let other = Luma([3u8]);
    luma.apply2(&other, |a, b| a.wrapping_add(b));
    let mut lumaa = LumaA([1u8, 2]);
    lumaa.apply(|v| v.wrapping_add(add));
    lumaa.apply_with_alpha(|v| v.wrapping_add(1), |v| v.wrapping_add(2));
    let other = LumaA([3u8, 4]);
    lumaa.apply2(&other, |a, b| a.wrapping_add(b));
    let mut out = luma.0[0] as u64;
    for x in lumaa.0 { out = out.wrapping_mul(31) + x as u64 }
    out
}

fn sift_down<T, S>(heap: &mut [T], index: usize, mut less_than: S)
where S: FnMut(&T, &T) -> bool {
    debug_assert!(index <= heap.len());
    let mut pos = index;
    let mut child = 2 * pos + 1;
    while child + 1 < heap.len() {
        child += usize::from(less_than(&heap[child + 1], &heap[child]));
        if !less_than(&heap[child], &heap[pos]) { return; }
        heap.swap(pos, child);
        pos = child;
        child = 2 * pos + 1;
    }
    if child + 1 == heap.len() && less_than(&heap[child], &heap[pos]) {
        heap.swap(pos, child);
    }
}

pub fn sift_probe(n: u32) -> u64 {
    let len = (n % 12) as usize + 2;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 11) % 23) as u8; i += 1; }
    let mut calls = 0u8;
    sift_down(&mut xs, (n % 3) as usize, |a, b| { calls = calls.wrapping_add(1); a < b });
    let mut out = calls as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64 }
    out
}

trait Pred<T> {
    fn pred(&mut self, a: &T, b: &T) -> bool;
}
impl<T, F: FnMut(&T, &T) -> bool> Pred<T> for F {
    fn pred(&mut self, a: &T, b: &T) -> bool { self(a, b) }
}

trait Gen<T> {
    fn generate(&mut self) -> T;
}
impl<T, F: FnMut() -> T> Gen<T> for F {
    fn generate(&mut self) -> T { self() }
}

pub fn callable_trait_probe(n: u32) -> u64 {
    let mut state = (n % 17) as u8;
    let mut pred = |a: &u8, b: &u8| { state = state.wrapping_add(1); a.wrapping_add(*b) % 3 == 0 };
    let yes = pred.pred(&1, &2) as u64;
    let mut generator = || { state = state.wrapping_add(3); state };
    let a = generator.generate();
    let b = generator.generate();
    yes + a as u64 * 31 + b as u64 * 37 + state as u64 * 41
}

fn draw_ellipse<F>(mut render_func: F, center: (i32, i32), width_radius: i32, height_radius: i32)
where F: FnMut(i32, i32, i32, i32) {
    let (x0, y0) = center;
    let w2 = (width_radius * width_radius) as f32;
    let h2 = (height_radius * height_radius) as f32;
    let mut x = 0;
    let mut y = height_radius;
    let mut px = 0.0;
    let mut py = 2.0 * w2 * y as f32;
    render_func(x0, y0, x, y);
    let mut p = h2 - (w2 * height_radius as f32) + (0.25 * w2);
    while px < py {
        x += 1;
        px += 2.0 * h2;
        if p < 0.0 { p += h2 + px; } else {
            y -= 1;
            py += -2.0 * w2;
            p += h2 + px - py;
        }
        render_func(x0, y0, x, y);
    }
    p = h2 * (x as f32 + 0.5).powi(2) + (w2 * (y - 1).pow(2) as f32) - w2 * h2;
    while y > 0 {
        y -= 1;
        py += -2.0 * w2;
        if p > 0.0 { p += w2 - py; } else {
            x += 1;
            px += 2.0 * h2;
            p += w2 - py + px;
        }
        render_func(x0, y0, x, y);
    }
}

pub fn ellipse_probe(n: u32) -> u64 {
    let mut acc = 0u64;
    draw_ellipse(|a, b, x, y| {
        acc = acc.wrapping_mul(31).wrapping_add((a.wrapping_add(b).wrapping_add(x).wrapping_add(y)) as u32 as u64);
    }, ((n % 5) as i32, (n % 7) as i32), (n % 4) as i32 + 1, (n % 5) as i32 + 1);
    acc
}

fn u16_swap_be_ne(data: &mut [u8]) {
    #[cfg(target_endian = "little")]
    {
        for [low, high] in data.as_chunks_mut::<2>().0 { std::mem::swap(low, high); }
    }
}

pub fn swap16_probe(n: u32) -> u64 {
    let len = (n % 15) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 5) % 251) as u8; i += 1; }
    u16_swap_be_ne(&mut xs);
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64 }
    out
}

fn big_endian_to_native_endian(buf: &mut [u8], two_bytes: bool) {
    let bytes_per_channel = if two_bytes { 2 } else { 1 };
    match bytes_per_channel {
        1 => (),
        2 => buf.as_chunks_mut::<2>().0.iter_mut().for_each(|c| {
            *c = u16::from_be_bytes(*c).to_ne_bytes();
        }),
        _ => unreachable!(),
    }
}

pub fn endian_probe(n: u32) -> u64 {
    let len = (n % 16) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 7) % 251) as u8; i += 1; }
    big_endian_to_native_endian(&mut xs, n % 2 == 0);
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64 }
    out
}

fn expand_luma_rgb(luma: &[u8], rgb: &mut [f32]) {
    for (&pix, rgb) in luma.iter().zip(rgb.as_chunks_mut::<3>().0.iter_mut()) {
        let luma = pix as f32 / 255.0;
        rgb[0] = luma;
        rgb[1] = luma;
        rgb[2] = luma;
    }
}

pub fn expand_luma_probe(n: u32) -> u64 {
    let count = (n % 6) as usize;
    let mut input = vec![0u8; count];
    let mut i = 0usize;
    while i < count { input[i] = ((n as usize + i * 13) % 251) as u8; i += 1; }
    let mut out = vec![0.0f32; count * 3 + (n % 2) as usize];
    expand_luma_rgb(&input, &mut out);
    let mut bits = count as u64;
    for x in out { bits = bits.wrapping_mul(31) + x.to_bits() as u64 }
    bits
}

fn reverse_encoding_in_output(color: u8, pixels: &mut [u8]) {
    match color {
        3 => {
            for pixel in pixels.as_chunks_mut::<3>().0 { pixel.swap(0, 2); }
        }
        4 => {
            for pixel in pixels.as_chunks_mut::<4>().0 { pixel.swap(0, 2); }
        }
        _ => {}
    }
}

pub fn reverse_encoding_probe(n: u32) -> u64 {
    let len = (n % 18) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 9) % 251) as u8; i += 1; }
    reverse_encoding_in_output((n % 5) as u8, &mut xs);
    let mut out = len as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64 }
    out
}

struct FarbfeldEncoder<W: Write> {
    w: W,
}
impl<W: Write> FarbfeldEncoder<W> {
    fn encode(self, data: &[u8], width: u32, height: u32) -> std::io::Result<()> {
        let expected_buffer_len = (u64::from(width) * u64::from(height)).saturating_mul(8);
        assert_eq!(expected_buffer_len, data.len() as u64);
        self.encode_impl(data, width, height)?;
        Ok(())
    }
    fn encode_impl(mut self, data: &[u8], width: u32, height: u32) -> std::io::Result<()> {
        self.w.write_all(b"farbfeld")?;
        self.w.write_all(&width.to_be_bytes())?;
        self.w.write_all(&height.to_be_bytes())?;
        let mut buf = [0_u8; 4096];
        for chunk in data.chunks(buf.len()) {
            let buf = &mut buf[..chunk.len()];
            buf.copy_from_slice(chunk);
            u16_swap_be_ne(buf);
            self.w.write_all(buf)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct HashSink {
    hash: u64,
    calls: u64,
    expected: u64,
}
impl HashSink {
    fn mix(&mut self, byte: u8) {
        self.hash = self
            .hash
            .wrapping_mul(1099511628211)
            .wrapping_add(byte as u64 + 1);
    }
}
impl Write for HashSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }
    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.calls += 1;
        for &b in bytes { self.mix(b); }
        if self.calls == 4 {
            if self.hash == self.expected {
                return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "correct"));
            }
        }
        Ok(())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn mix_byte(mut hash: u64, byte: u8) -> u64 {
    hash = hash.wrapping_mul(1099511628211).wrapping_add(byte as u64 + 1);
    hash
}
fn expected_farbfeld_hash(data: &[u8], width: u32, height: u32) -> u64 {
    let mut hash = 7u64;
    for &b in b"farbfeld" { hash = mix_byte(hash, b); }
    for &b in &width.to_be_bytes() { hash = mix_byte(hash, b); }
    for &b in &height.to_be_bytes() { hash = mix_byte(hash, b); }
    let mut i = 0usize;
    while i < data.len() {
        hash = mix_byte(hash, data[i + 1]);
        hash = mix_byte(hash, data[i]);
        i += 2;
    }
    hash
}

pub fn farbfeld_probe(n: u32) -> u64 {
    let width = n % 3 + 1;
    let height = n % 4 + 1;
    let len = width as usize * height as usize * 8;
    let mut data = vec![0u8; len];
    let mut i = 0usize;
    while i < len { data[i] = ((n as usize + i * 17) % 251) as u8; i += 1; }
    let expected = expected_farbfeld_hash(&data, width, height);
    let encoder = FarbfeldEncoder { w: HashSink { hash: 7, calls: 0, expected } };
    match encoder.encode(&data, width, height) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[derive(Clone, Copy)]
struct ProbeBuffer {
    primaries: u8,
    transfer: u8,
}
impl ProbeBuffer {
    fn set_rgb_primaries(&mut self, color: u8) {
        self.primaries = color;
    }
    fn set_transfer_function(&mut self, transfer: u8) {
        self.transfer = transfer;
    }
}
#[derive(Clone, Copy)]
enum ProbeImage {
    Luma(ProbeBuffer),
    Rgb(ProbeBuffer),
}
fn set_rgb_primaries(image: &mut ProbeImage, color: u8) {
    match image {
        ProbeImage::Luma(p) => p.set_rgb_primaries(color),
        ProbeImage::Rgb(p) => p.set_rgb_primaries(color),
    }
}
fn set_transfer_function(image: &mut ProbeImage, transfer: u8) {
    match image {
        ProbeImage::Luma(p) => p.set_transfer_function(transfer),
        ProbeImage::Rgb(p) => p.set_transfer_function(transfer),
    }
}

pub fn dynamic_setters_probe(n: u32) -> u64 {
    let mut image = if n % 2 == 0 {
        ProbeImage::Luma(ProbeBuffer { primaries: 1, transfer: 2 })
    } else {
        ProbeImage::Rgb(ProbeBuffer { primaries: 3, transfer: 4 })
    };
    set_rgb_primaries(&mut image, (n % 250) as u8 + 1);
    set_transfer_function(&mut image, (n % 120) as u8 + 3);
    match image {
        ProbeImage::Luma(p) => p.primaries as u64 * 1000 + p.transfer as u64,
        ProbeImage::Rgb(p) => 100000 + p.primaries as u64 * 1000 + p.transfer as u64,
    }
}

#[derive(Clone, Copy)]
enum ProbeEither {
    Left(u8),
    Right(u8),
}
trait ProbeOrderingMerge {
    fn merge(&mut self, left: u8, right: u8) -> (Option<ProbeEither>, u8);
}
impl<F: FnMut(&u8, &u8) -> bool> ProbeOrderingMerge for F {
    fn merge(&mut self, left: u8, right: u8) -> (Option<ProbeEither>, u8) {
        if self(&left, &right) {
            (Some(ProbeEither::Right(right)), left)
        } else {
            (Some(ProbeEither::Left(left)), right)
        }
    }
}

pub fn ordering_merge_probe(n: u32) -> u64 {
    let left = (n % 31) as u8;
    let right = ((n * 7) % 31) as u8;
    let (putback, chosen) = ProbeOrderingMerge::merge(&mut |a: &u8, b: &u8| a < b, left, right);
    let (tag, value) = match putback {
        Some(ProbeEither::Left(v)) => (1u64, v as u64),
        Some(ProbeEither::Right(v)) => (2u64, v as u64),
        None => (0, 0),
    };
    tag * 1000 + value * 31 + chosen as u64
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warn,
    Info,
}
#[derive(Clone)]
struct Metadata<'a> {
    level: Level,
    target: &'a str,
}
struct MetadataBuilder<'a> {
    metadata: Metadata<'a>,
}
impl<'a> MetadataBuilder<'a> {
    fn new() -> MetadataBuilder<'a> {
        MetadataBuilder { metadata: Metadata { level: Level::Info, target: "" } }
    }
    fn level(&mut self, arg: Level) -> &mut MetadataBuilder<'a> {
        self.metadata.level = arg;
        self
    }
    fn target(&mut self, target: &'a str) -> &mut MetadataBuilder<'a> {
        self.metadata.target = target;
        self
    }
    fn build(&self) -> Metadata<'a> {
        self.metadata.clone()
    }
}

pub fn metadata_builder_probe(n: u32) -> u64 {
    let mut builder = MetadataBuilder::new();
    let level = if n % 2 == 0 { Level::Warn } else { Level::Error };
    builder.level(level);
    builder.target(if n % 3 == 0 { "abc" } else { "xy" });
    let built = builder.build();
    built.level as u64 + built.target.len() as u64 * 31
}

fn sift_down_u8(heap: &mut [u8], index: usize, mut less_than: impl FnMut(&u8, &u8) -> bool) {
    debug_assert!(index <= heap.len());
    let mut pos = index;
    let mut child = 2 * pos + 1;
    while child + 1 < heap.len() {
        child += usize::from(less_than(&heap[child + 1], &heap[child]));
        if !less_than(&heap[child], &heap[pos]) { return; }
        heap.swap(pos, child);
        pos = child;
        child = 2 * pos + 1;
    }
    if child + 1 == heap.len() && less_than(&heap[child], &heap[pos]) {
        heap.swap(pos, child);
    }
}

pub fn sift_concrete_probe(n: u32) -> u64 {
    let len = (n % 12) as usize + 2;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 11) % 23) as u8; i += 1; }
    let mut calls = 0u8;
    sift_down_u8(&mut xs, (n % 3) as usize, |a, b| { calls = calls.wrapping_add(1); a < b });
    let mut out = calls as u64;
    for x in xs { out = out.wrapping_mul(31) + x as u64 }
    out
}

fn inner0<T, II, FF>(it: &mut II, f: &mut FF) -> Result<T, Option<T>>
where II: Iterator<Item = T>, FF: FnMut(T, T) -> T {
    let a = if let Some(v) = it.next() { v } else { return Err(None); };
    let b = if let Some(v) = it.next() { v } else { return Err(Some(a)); };
    Ok(f(a, b))
}

pub fn tree_inner_probe(n: u32) -> u64 {
    let len = (n % 5) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 3) % 19) as u8; i += 1; }
    struct U8Iter { xs: Vec<u8>, at: usize }
    impl Iterator for U8Iter {
        type Item = u8;
        fn next(&mut self) -> Option<u8> {
            if self.at < self.xs.len() {
                let out = self.xs[self.at];
                self.at += 1;
                Some(out)
            } else {
                None
            }
        }
    }
    let mut it = U8Iter { xs, at: 0 };
    let mut calls = 0u8;
    let mut f = |a: u8, b: u8| { calls = calls.wrapping_add(1); a.wrapping_add(b) };
    match inner0(&mut it, &mut f) {
        Ok(v) => 1000 + v as u64 + calls as u64 * 31,
        Err(Some(v)) => 2000 + v as u64 + calls as u64 * 31,
        Err(None) => 3000 + calls as u64 * 31,
    }
}

fn tree_outer<FF: FnMut(u8, u8) -> u8>(mut f: FF, xs: Vec<u8>) -> u64 {
    struct U8Iter { xs: Vec<u8>, at: usize }
    impl Iterator for U8Iter {
        type Item = u8;
        fn next(&mut self) -> Option<u8> {
            if self.at < self.xs.len() {
                let out = self.xs[self.at];
                self.at += 1;
                Some(out)
            } else {
                None
            }
        }
    }
    let mut it = U8Iter { xs, at: 0 };
    match inner0(&mut it, &mut f) {
        Ok(v) => 1000 + v as u64,
        Err(Some(v)) => 2000 + v as u64,
        Err(None) => 3000,
    }
}

pub fn tree_outer_probe(n: u32) -> u64 {
    let len = (n % 5) as usize;
    let mut xs = vec![0u8; len];
    let mut i = 0usize;
    while i < len { xs[i] = ((n as usize + i * 3) % 19) as u8; i += 1; }
    let mut calls = 0u8;
    let out = tree_outer(|a, b| { calls = calls.wrapping_add(1); a.wrapping_add(b) }, xs);
    out + calls as u64 * 31
}
