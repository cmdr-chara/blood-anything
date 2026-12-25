//! Verbatim extraction of mutable escaping-borrow bodies unlocked in Rust,
//! serde_json and image. Local payload types are scaffolds; target bodies are verbatim.
use std::collections::HashMap;

// ---- Rust/src/math/relu.rs, sigmoid.rs, tanh.rs and sorting/wiggle_sort.rs (verbatim) ----
pub fn relu(array: &mut Vec<f32>) -> &mut Vec<f32> {
    for value in &mut *array {
        if value <= &mut 0. {
            *value = 0.;
        }
    }
    array
}

use std::f32::consts::E;

pub fn sigmoid(array: &mut Vec<f32>) -> &mut Vec<f32> {
    for value in &mut *array {
        *value = 1. / (1. + E.powf(-1. * *value));
    }

    array
}

pub fn tanh(array: &mut Vec<f32>) -> &mut Vec<f32> {
    for value in &mut *array {
        *value = (2. / (1. + E.powf(-2. * *value))) - 1.;
    }

    array
}

pub fn wiggle_sort(nums: &mut Vec<i32>) -> &mut Vec<i32> {
    let len = nums.len();
    for i in 1..len {
        let num_x = nums[i - 1];
        let num_y = nums[i];
        if (i % 2 == 1) == (num_x > num_y) {
            nums[i - 1] = num_y;
            nums[i] = num_x;
        }
    }
    nums
}

// ---- Rust/src/data_structures/graph.rs (verbatim target methods) ----
pub struct DirectedGraph {
    adjacency_table: HashMap<String, Vec<(String, i32)>>,
}

pub struct UndirectedGraph {
    adjacency_table: HashMap<String, Vec<(String, i32)>>,
}

pub trait Graph {
    fn new() -> Self;
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>>;
}

impl Graph for DirectedGraph {
    fn new() -> DirectedGraph {
        DirectedGraph {
            adjacency_table: HashMap::new(),
        }
    }
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>> {
        &mut self.adjacency_table
    }
}

impl Graph for UndirectedGraph {
    fn new() -> UndirectedGraph {
        UndirectedGraph {
            adjacency_table: HashMap::new(),
        }
    }
    fn adjacency_table_mutable(&mut self) -> &mut HashMap<String, Vec<(String, i32)>> {
        &mut self.adjacency_table
    }
}

// ---- serde_json/src/value/mod.rs shape (methods verbatim over a local scaffold) ----
pub enum Value {
    Null,
    Array(Vec<u8>),
    Object(Vec<(u8, u8)>),
}

impl Value {
    pub fn as_object_mut(&mut self) -> Option<&mut Vec<(u8, u8)>> {
        match self {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<u8>> {
        match self {
            Value::Array(list) => Some(list),
            _ => None,
        }
    }
}

// ---- image DynamicImage and animation::Frame shapes (methods verbatim over local scaffolds) ----
pub struct ImageData {
    data: Vec<u8>,
}
impl ImageData {
    fn poke(&mut self, x: u8) -> u64 {
        self.data.push(x);
        self.total()
    }
    fn poke_fail(&mut self, x: u8) -> Result<u64, u8> {
        self.data.push(x);
        if x % 2 == 0 {
            Err(9)
        } else {
            Ok(self.total())
        }
    }
    fn total(&self) -> u64 {
        let mut out = 0;
        for x in &self.data {
            out += *x as u64;
        }
        out
    }
}
pub type RgbImage = ImageData;
pub type RgbaImage = ImageData;
pub type GrayImage = ImageData;
pub type GrayAlphaImage = ImageData;
pub type Rgb16Image = ImageData;
pub type Rgba16Image = ImageData;
pub type Rgb32FImage = ImageData;
pub type Rgba32FImage = ImageData;
pub type Gray16Image = ImageData;
pub type Gray32FImage = ImageData;
pub type GrayAlpha16Image = ImageData;
pub type GrayAlpha32FImage = ImageData;

pub enum DynamicImage {
    ImageRgb8(RgbImage),
    ImageRgba8(RgbaImage),
    ImageLuma8(GrayImage),
    ImageLumaA8(GrayAlphaImage),
    ImageRgb16(Rgb16Image),
    ImageRgba16(Rgba16Image),
    ImageRgb32F(Rgb32FImage),
    ImageRgba32F(Rgba32FImage),
    ImageLuma16(Gray16Image),
    ImageLuma32F(Gray32FImage),
    ImageLumaA16(GrayAlpha16Image),
    ImageLumaA32F(GrayAlpha32FImage),
}

impl DynamicImage {
    pub fn as_mut_rgb8(&mut self) -> Option<&mut RgbImage> {
        match *self {
            DynamicImage::ImageRgb8(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_rgba8(&mut self) -> Option<&mut RgbaImage> {
        match *self {
            DynamicImage::ImageRgba8(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma8(&mut self) -> Option<&mut GrayImage> {
        match *self {
            DynamicImage::ImageLuma8(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma_alpha8(&mut self) -> Option<&mut GrayAlphaImage> {
        match *self {
            DynamicImage::ImageLumaA8(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_rgb16(&mut self) -> Option<&mut Rgb16Image> {
        match *self {
            DynamicImage::ImageRgb16(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_rgba16(&mut self) -> Option<&mut Rgba16Image> {
        match *self {
            DynamicImage::ImageRgba16(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_rgb32f(&mut self) -> Option<&mut Rgb32FImage> {
        match *self {
            DynamicImage::ImageRgb32F(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_rgba32f(&mut self) -> Option<&mut Rgba32FImage> {
        match *self {
            DynamicImage::ImageRgba32F(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma16(&mut self) -> Option<&mut Gray16Image> {
        match *self {
            DynamicImage::ImageLuma16(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma32f(&mut self) -> Option<&mut Gray32FImage> {
        match *self {
            DynamicImage::ImageLuma32F(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma_alpha16(&mut self) -> Option<&mut GrayAlpha16Image> {
        match *self {
            DynamicImage::ImageLumaA16(ref mut p) => Some(p),
            _ => None,
        }
    }
    pub fn as_mut_luma_alpha32f(&mut self) -> Option<&mut GrayAlpha32FImage> {
        match *self {
            DynamicImage::ImageLumaA32F(ref mut p) => Some(p),
            _ => None,
        }
    }
}

pub struct Frame {
    buffer: RgbaImage,
    delay: u32,
}
impl Frame {
    pub fn buffer_mut(&mut self) -> &mut RgbaImage {
        &mut self.buffer
    }
}

fn data(x: u8) -> ImageData {
    ImageData { data: vec![x] }
}

fn dynamic_probe_image(image: &mut DynamicImage, x: u8) -> u64 {
    let mut out = 0;
    match image.as_mut_rgb8() { Some(p) => { out += 1 + p.poke(x); }, None => {} }
    match image.as_mut_rgba8() { Some(p) => { out += 2 + p.poke(x + 1); }, None => {} }
    match image.as_mut_luma8() { Some(p) => { out += 4 + p.poke(x + 2); }, None => {} }
    match image.as_mut_luma_alpha8() { Some(p) => { out += 8 + p.poke(x + 3); }, None => {} }
    match image.as_mut_rgb16() { Some(p) => { out += 16 + p.poke(x + 4); }, None => {} }
    match image.as_mut_rgba16() { Some(p) => { out += 32 + p.poke(x + 5); }, None => {} }
    match image.as_mut_rgb32f() { Some(p) => { out += 64 + p.poke(x + 6); }, None => {} }
    match image.as_mut_rgba32f() { Some(p) => { out += 128 + p.poke(x + 7); }, None => {} }
    match image.as_mut_luma16() { Some(p) => { out += 256 + p.poke(x + 8); }, None => {} }
    match image.as_mut_luma32f() { Some(p) => { out += 512 + p.poke(x + 9); }, None => {} }
    match image.as_mut_luma_alpha16() { Some(p) => { out += 1024 + p.poke(x + 10); }, None => {} }
    match image.as_mut_luma_alpha32f() { Some(p) => { out += 2048 + p.poke(x + 11); }, None => {} }
    out
}

pub fn loan_math_probe(n: u32) -> u64 {
    let mut xs = vec![1.0f32, -2.0, (n % 7) as f32, 0.0];
    relu(&mut xs);
    let a = (xs[0].to_bits() as u64).wrapping_add(xs[1].to_bits() as u64).wrapping_add(xs[2].to_bits() as u64);
    let mut ys = vec![1.0f32, -1.0, (n % 5) as f32];
    sigmoid(&mut ys);
    let b = (ys[0].to_bits() as u64).wrapping_add(ys[1].to_bits() as u64).wrapping_add(ys[2].to_bits() as u64);
    let mut zs = vec![0.5f32, -0.5, (n % 3) as f32];
    tanh(&mut zs);
    let c = (zs[0].to_bits() as u64).wrapping_add(zs[1].to_bits() as u64).wrapping_add(zs[2].to_bits() as u64);
    let mut ns = vec![3, 5, 2, (n % 11) as i32, 6];
    wiggle_sort(&mut ns);
    let d = ns[0] as u64 * 1000000 + ns[1] as u64 * 10000 + ns[2] as u64 * 100 + ns[3] as u64;
    a.wrapping_add(b.rotate_left(1)).wrapping_add(c.rotate_left(2)).wrapping_add(d)
}

pub fn loan_json_probe(n: u32) -> u64 {
    let x = (n % 250) as u8;
    let mut array = Value::Array(vec![x]);
    match array.as_array_mut() {
        Some(list) => { list.push(x + 1); },
        None => {},
    }
    let mut object = Value::Object(vec![(x, 1)]);
    match object.as_object_mut() {
        Some(map) => { map.push((x + 2, 2)); },
        None => {},
    }
    let wrong = match array.as_object_mut() {
        Some(_) => 1000,
        None => 7,
    };
    let av = match array { Value::Array(xs) => xs.len() as u64 + xs[0] as u64 * 10 + xs[1] as u64 * 100, _ => 0 };
    let ov = match object { Value::Object(xs) => xs.len() as u64 + xs[0].0 as u64 * 10 + xs[1].0 as u64 * 100, _ => 0 };
    av + 1000 * ov + 100000 * wrong
}

pub fn loan_image_probe(n: u32) -> u64 {
    let x = (n % 100) as u8;
    let choice = n % 12;
    let mut image = match choice {
        0 => DynamicImage::ImageRgb8(data(x)),
        1 => DynamicImage::ImageRgba8(data(x)),
        2 => DynamicImage::ImageLuma8(data(x)),
        3 => DynamicImage::ImageLumaA8(data(x)),
        4 => DynamicImage::ImageRgb16(data(x)),
        5 => DynamicImage::ImageRgba16(data(x)),
        6 => DynamicImage::ImageRgb32F(data(x)),
        7 => DynamicImage::ImageRgba32F(data(x)),
        8 => DynamicImage::ImageLuma16(data(x)),
        9 => DynamicImage::ImageLuma32F(data(x)),
        10 => DynamicImage::ImageLumaA16(data(x)),
        _ => DynamicImage::ImageLumaA32F(data(x)),
    };
    let hit = dynamic_probe_image(&mut image, x);
    let mut frame = Frame { buffer: data(x), delay: n };
    let frame_total = frame.buffer_mut().poke(x + 20);
    hit * 100000 + frame_total
}

fn frame_fail(frame: &mut Frame, x: u8) -> Result<u64, u8> {
    frame.buffer_mut().poke_fail(x)?;
    Ok(frame.buffer.total())
}

pub fn loan_failure_probe(n: u32) -> u64 {
    let x = (n % 100) as u8;
    let mut frame = Frame { buffer: data(x), delay: n };
    let penalty = match frame_fail(&mut frame, x) {
        Ok(v) => v * 1000,
        Err(e) => e as u64,
    };
    frame.buffer.total() + penalty
}

pub fn loan_break_probe(n: u32) -> u64 {
    let x = (n % 100) as u8;
    let mut frame = Frame { buffer: data(x), delay: n };
    for i in 1..4u32 {
        frame.buffer_mut().poke(i as u8);
        if i == n % 3 {
            break;
        }
    }
    frame.buffer.total()
}

pub fn loan_return_probe(n: u32) -> u64 {
    let x = (n % 100) as u8;
    let mut frame = Frame { buffer: data(x), delay: n };
    if n % 2 == 0 {
        frame.buffer_mut().poke(1);
        return frame.buffer.total();
    }
    frame.buffer_mut().poke(2);
    frame.buffer.total()
}

pub fn loan_graph_probe(n: u32) -> u64 {
    let key = (n % 4).to_string();
    let mut directed = DirectedGraph::new();
    <DirectedGraph as Graph>::adjacency_table_mutable(&mut directed).insert(key.clone(), vec![(key.clone(), (n % 1000) as i32)]);
    let mut undirected = UndirectedGraph::new();
    <UndirectedGraph as Graph>::adjacency_table_mutable(&mut undirected).insert(key.clone(), vec![(key.clone(), ((n % 1000) + 1) as i32)]);
    (directed.adjacency_table.len() as u64 * 1000)
        .wrapping_add(directed.adjacency_table[&key][0].1 as u64)
        .wrapping_add(undirected.adjacency_table.len() as u64 * 100)
        .wrapping_add(undirected.adjacency_table[&key][0].1 as u64)
}
