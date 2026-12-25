use std::marker::PhantomData;

pub trait Pixel {
    type Subpixel;
}

#[derive(Clone, Copy, PartialEq)]
pub struct TestPixel;

impl Pixel for TestPixel {
    type Subpixel = u8;
}

#[derive(Clone, Copy, PartialEq)]
enum CicpRgb {
    Yes,
    No,
}

pub struct ImageBuffer<P: Pixel, Container> {
    width: u32,
    height: u32,
    _phantom: PhantomData<P>,
    color: CicpRgb,
    data: Container,
}

impl<P, Container> Clone for ImageBuffer<P, Container>
where
    P: Pixel,
    Container: Clone,
{
    fn clone(&self) -> ImageBuffer<P, Container> {
        ImageBuffer {
            data: self.data.clone(),
            width: self.width,
            height: self.height,
            color: self.color,
            _phantom: PhantomData,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.data.clone_from(&source.data);
        self.width = source.width;
        self.height = source.height;
        self.color = source.color;
    }
}

pub fn imagebuffer_clone_check(seed: u64) -> u64 {
    let mut data = Vec::new();
    for i in 0..6u32 {
        data.push(((seed as u32).wrapping_add(i) % 251) as u8);
    }
    let original = ImageBuffer::<TestPixel, Vec<u8>> {
        width: 3,
        height: 2,
        _phantom: PhantomData,
        color: CicpRgb::Yes,
        data,
    };
    let copied = original.clone();
    let mut acc = (copied.width as u64).wrapping_mul(31).wrapping_add(copied.height as u64);
    for i in 0..copied.data.len() {
        acc = acc.wrapping_mul(31).wrapping_add(copied.data[i] as u64);
    }
    let second = original.clone();
    acc = acc.wrapping_mul(31).wrapping_add(second.width as u64).wrapping_add(second.data.len() as u64);
    acc
}
