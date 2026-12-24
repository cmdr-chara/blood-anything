use std::ops::{Index, IndexMut};

pub struct Luma<T: Copy>(pub [T; 1]);
pub struct LumaA<T: Copy>(pub [T; 2]);
pub struct Rgb<T: Copy>(pub [T; 3]);
pub struct Rgba<T: Copy>(pub [T; 4]);

pub trait Pixel {
    fn channels_mut(&mut self) -> &mut [Self::Subpixel];
    type Subpixel: Copy;
}

impl<T: Copy> Pixel for Luma<T> {
    type Subpixel = T;
    fn channels_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}
impl<T: Copy> Pixel for LumaA<T> {
    type Subpixel = T;
    fn channels_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}
impl<T: Copy> Pixel for Rgb<T> {
    type Subpixel = T;
    fn channels_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}
impl<T: Copy> Pixel for Rgba<T> {
    type Subpixel = T;
    fn channels_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

macro_rules! index_impls {
    ($ident:ident) => {
        impl<T: Copy> Index<usize> for $ident<T> {
            type Output = T;
            fn index(&self, _index: usize) -> &T {
                &self.0[_index]
            }
        }
        impl<T: Copy> IndexMut<usize> for $ident<T> {
            fn index_mut(&mut self, _index: usize) -> &mut T {
                &mut self.0[_index]
            }
        }
    };
}
index_impls!(Luma);
index_impls!(LumaA);
index_impls!(Rgb);
index_impls!(Rgba);

pub fn pixel_views_probe(n: u32) -> u64 {
    let at = (n % 4) as usize;
    let add = (n % 2) as u8;
    let mut l = Luma([1u8]);
    l.channels_mut()[0] += add;
    *l.index_mut(0) += 1;
    let mut la = LumaA([1u8, 2]);
    la.channels_mut()[at % 2] += add;
    *la.index_mut((at + 1) % 2) += 1;
    let mut rgb = Rgb([1u8, 2, 3]);
    rgb.channels_mut()[at % 3] += add;
    *rgb.index_mut((at + 1) % 3) += 1;
    let mut rgba = Rgba([1u8, 2, 3, 4]);
    rgba.channels_mut()[at] += add;
    *rgba.index_mut((at + 1) % 4) += 1;
    (l.0[0] as u64)
        + 10 * la.0.iter().map(|&x| x as u64).sum::<u64>()
        + 100 * rgb.0.iter().map(|&x| x as u64).sum::<u64>()
        + 1000 * rgba.0.iter().map(|&x| x as u64).sum::<u64>()
}
