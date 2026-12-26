use image::{ColorType, DynamicImage, Frame, GenericImageView, ImageBuffer, Luma, LumaA, Pixel, Rgb, Rgba};

struct ProbeContainer([u8; 4]);
impl Default for ProbeContainer {
    fn default() -> Self {
        Self([0; 4])
    }
}
impl std::ops::Deref for ProbeContainer {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone, Copy)]
#[repr(transparent)]
struct ProbePixel([u8; 1]);

impl Pixel for ProbePixel {
    type Subpixel = u8;
    const CHANNEL_COUNT: u8 = 1;
    const COLOR_MODEL: &'static str = "Y";

    fn channels(&self) -> &[u8] {
        &self.0
    }

    fn channels_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }

    fn from_slice(slice: &[u8]) -> &Self {
        assert_eq!(slice.len(), 1);
        unsafe { &*(slice.as_ptr() as *const Self) }
    }

    fn from_slice_mut(slice: &mut [u8]) -> &mut Self {
        assert_eq!(slice.len(), 1);
        unsafe { &mut *(slice.as_mut_ptr() as *mut Self) }
    }

    fn pixels_from_channels(slice: &[u8]) -> &[Self] {
        unsafe { std::slice::from_raw_parts(slice.as_ptr() as *const Self, slice.len()) }
    }

    fn pixels_from_channels_mut(slice: &mut [u8]) -> &mut [Self] {
        unsafe { std::slice::from_raw_parts_mut(slice.as_mut_ptr() as *mut Self, slice.len()) }
    }

    fn pixels_as_channels(slice: &[Self]) -> &[u8] {
        unsafe { std::slice::from_raw_parts(slice.as_ptr() as *const u8, slice.len()) }
    }

    fn pixels_as_channels_mut(slice: &mut [Self]) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(slice.as_mut_ptr() as *mut u8, slice.len()) }
    }

    fn broadcast(value: u8) -> Self {
        Self([value])
    }

    fn to_rgb(&self) -> Rgb<u8> {
        Rgb([self.0[0], self.0[0], self.0[0]])
    }

    fn to_rgba(&self) -> Rgba<u8> {
        Rgba([self.0[0], self.0[0], self.0[0], u8::MAX])
    }

    fn to_luma(&self) -> Luma<u8> {
        Luma(self.0)
    }

    fn to_luma_alpha(&self) -> LumaA<u8> {
        LumaA([self.0[0], u8::MAX])
    }

    fn apply<F>(&mut self, mut f: F)
    where
        F: FnMut(u8) -> u8,
    {
        self.0[0] = f(self.0[0]);
    }

    fn apply_with_alpha<F, G>(&mut self, mut f: F, _g: G)
    where
        F: FnMut(u8) -> u8,
        G: FnMut(u8) -> u8,
    {
        self.0[0] = f(self.0[0]);
    }

    fn apply2<F>(&mut self, other: &Self, mut f: F)
    where
        F: FnMut(u8, u8) -> u8,
    {
        self.0[0] = f(self.0[0], other.0[0]);
    }

    fn invert(&mut self) {
        self.0[0] = u8::MAX - self.0[0];
    }

    fn blend(&mut self, other: &Self) {
        self.0[0] = other.0[0];
    }
}

fn assert_srgb<P, C>(image: &ImageBuffer<P, C>)
where
    P: Pixel,
    C: std::ops::Deref<Target = [P::Subpixel]>,
{
    assert_eq!(
        format!("{:?}", image.color_space()),
        "Cicp { primaries: SRgb, transfer: SRgb, matrix: Identity, full_range: FullRange }"
    );
}

macro_rules! check_new {
    ($pixel:ty, $subpixel:ty, $channels:expr) => {{
        let image = ImageBuffer::<$pixel, Vec<$subpixel>>::new(3, 2);
        assert_eq!(image.width(), 3);
        assert_eq!(image.height(), 2);
        assert_eq!(image.as_raw().len(), 3 * 2 * $channels);
        assert!(image.as_raw().iter().all(|v| *v == <$subpixel>::default()));
        assert_srgb(&image);
    }};
}

macro_rules! check_from_raw {
    ($pixel:ty, $subpixel:ty, $channels:expr) => {{
        let exact = (0..(2 * $channels)).map(|v| v as $subpixel + 1).collect::<Vec<_>>();
        let image = ImageBuffer::<$pixel, Vec<$subpixel>>::from_raw(2, 1, exact.clone()).unwrap();
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 1);
        assert_eq!(image.as_raw(), &exact);
        assert_srgb(&image);
        let mut larger = exact.clone();
        larger.push(99 as $subpixel);
        assert!(ImageBuffer::<$pixel, Vec<$subpixel>>::from_raw(2, 1, larger).is_some());
        let short = exact[..exact.len() - 1].to_vec();
        assert!(ImageBuffer::<$pixel, Vec<$subpixel>>::from_raw(2, 1, short).is_none());
    }};
}

fn main() {
    check_new!(Luma<u8>, u8, 1);
    check_new!(LumaA<u8>, u8, 2);
    check_new!(Rgb<u8>, u8, 3);
    check_new!(Rgba<u8>, u8, 4);
    check_new!(Luma<u16>, u16, 1);
    check_new!(LumaA<u16>, u16, 2);
    check_new!(Rgb<u16>, u16, 3);
    check_new!(Rgba<u16>, u16, 4);
    check_new!(Luma<f32>, f32, 1);
    check_new!(LumaA<f32>, f32, 2);
    check_new!(Rgb<f32>, f32, 3);
    check_new!(Rgba<f32>, f32, 4);
    let float = ImageBuffer::<Rgba<f32>, Vec<f32>>::new(1, 1);
    assert!(float.as_raw().iter().all(|v| v.to_bits() == 0));

    check_from_raw!(Luma<u8>, u8, 1);
    check_from_raw!(LumaA<u8>, u8, 2);
    check_from_raw!(Rgb<u8>, u8, 3);
    check_from_raw!(Rgba<u8>, u8, 4);
    check_from_raw!(Luma<u16>, u16, 1);
    check_from_raw!(LumaA<u16>, u16, 2);
    check_from_raw!(Rgb<u16>, u16, 3);
    check_from_raw!(Rgba<u16>, u16, 4);

    let default_buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::default();
    assert_eq!(default_buffer.dimensions(), (0, 0));
    assert!(default_buffer.as_raw().is_empty());
    assert_srgb(&default_buffer);
    let generic_default = ImageBuffer::<Rgba<u8>, ProbeContainer>::default();
    assert_eq!(generic_default.dimensions(), (0, 0));
    assert_eq!(generic_default.as_raw().len(), 4);
    assert!(generic_default.as_raw().iter().all(|v| *v == 0));
    assert_srgb(&generic_default);

    for (color, channels) in [
        (ColorType::L8, 1),
        (ColorType::La8, 2),
        (ColorType::Rgb8, 3),
        (ColorType::Rgba8, 4),
        (ColorType::L16, 1),
        (ColorType::La16, 2),
        (ColorType::Rgb16, 3),
        (ColorType::Rgba16, 4),
        (ColorType::L32F, 1),
        (ColorType::La32F, 2),
        (ColorType::Rgb32F, 3),
        (ColorType::Rgba32F, 4),
    ] {
        let image = DynamicImage::new(2, 1, color);
        assert_eq!(image.dimensions(), (2, 1));
        assert_eq!(image.color().channel_count(), channels);
    }
    assert!(matches!(DynamicImage::new_luma8(2, 1), DynamicImage::ImageLuma8(_)));
    assert!(matches!(DynamicImage::new_luma_a8(2, 1), DynamicImage::ImageLumaA8(_)));
    assert!(matches!(DynamicImage::new_rgb8(2, 1), DynamicImage::ImageRgb8(_)));
    assert!(matches!(DynamicImage::new_rgba8(2, 1), DynamicImage::ImageRgba8(_)));
    assert!(matches!(DynamicImage::new_luma16(2, 1), DynamicImage::ImageLuma16(_)));
    assert!(matches!(DynamicImage::new_luma_a16(2, 1), DynamicImage::ImageLumaA16(_)));
    assert!(matches!(DynamicImage::new_rgb16(2, 1), DynamicImage::ImageRgb16(_)));
    assert!(matches!(DynamicImage::new_rgba16(2, 1), DynamicImage::ImageRgba16(_)));
    assert!(matches!(DynamicImage::new_luma32f(2, 1), DynamicImage::ImageLuma32F(_)));
    assert!(matches!(DynamicImage::new_luma_a32f(2, 1), DynamicImage::ImageLumaA32F(_)));
    assert!(matches!(DynamicImage::new_rgb32f(2, 1), DynamicImage::ImageRgb32F(_)));
    assert!(matches!(DynamicImage::new_rgba32f(2, 1), DynamicImage::ImageRgba32F(_)));
    assert!(matches!(DynamicImage::default(), DynamicImage::ImageRgba8(_)));

    let frame = Frame::new(ImageBuffer::<Rgba<u8>, Vec<u8>>::new(2, 1));
    assert_eq!(frame.left(), 0);
    assert_eq!(frame.top(), 0);
    assert_eq!(frame.delay().as_millis(), 0);
    assert_eq!(frame.buffer().dimensions(), (2, 1));
    assert!(frame.buffer().as_raw().iter().all(|v| *v == 0));

    let channels = (1u8..=24).collect::<Vec<_>>();
    let pixels = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(3, 2, channels).unwrap();
    assert_eq!(pixels.get_pixel(0, 0).0, [1, 2, 3, 4]);
    assert_eq!(pixels.get_pixel(1, 0).0, [5, 6, 7, 8]);
    assert_eq!(pixels.get_pixel(2, 1).0, [21, 22, 23, 24]);
    assert_eq!(pixels.subpixels().len(), 24);
    assert_eq!(pixels.subpixels()[20], 21);

    let padded = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(
        2,
        1,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 99],
    )
    .unwrap();
    assert_eq!(padded.as_raw().len(), 9);
    assert_eq!(padded.subpixels().len(), 8);
    assert_eq!(padded.subpixels()[7], 8);

    let probe = ImageBuffer::<ProbePixel, Vec<u8>>::from_raw(2, 1, vec![9, 8]).unwrap();
    assert_eq!(probe.get_pixel(0, 0).0, [9]);
    assert_eq!(probe.get_pixel(1, 0).0, [8]);
    assert_eq!(probe.subpixels(), &[9, 8]);

    assert!(std::panic::catch_unwind(|| {
        let image = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(1, 1, vec![1, 2, 3, 4]).unwrap();
        let _ = image.get_pixel(1, 0);
    })
    .is_err());

    assert!(std::panic::catch_unwind(|| {
        let _ = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(u32::MAX, u32::MAX);
    })
    .is_err());
}
