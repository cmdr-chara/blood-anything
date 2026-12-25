use image::{GenericImage, GenericImageView, Rgba};
use image::imageops::{flip_horizontal_in_place, flip_vertical_in_place, interpolate_nearest, invert, overlay, replace, rotate180_in_place, sample_nearest, tile};
use image::math::Rect;

#[derive(Clone, Copy)]
struct TestImage { data: [Rgba<u8>; 16], width: u32, height: u32 }
fn base_image() -> TestImage {
    TestImage { data: [Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255]), Rgba([52, 28, 20, 255]), Rgba([65, 35, 25, 255]), Rgba([78, 42, 30, 255]), Rgba([91, 49, 35, 255]), Rgba([104, 56, 40, 255]), Rgba([117, 63, 45, 255]), Rgba([130, 70, 50, 255]), Rgba([143, 77, 55, 255]), Rgba([156, 84, 60, 255]), Rgba([169, 91, 65, 255]), Rgba([182, 98, 70, 255]), Rgba([195, 105, 75, 255])], width: 4, height: 4 }
}
fn top_image() -> TestImage {
    TestImage { data: [Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([127, 115, 111, 255]), Rgba([140, 122, 116, 255]), Rgba([153, 129, 121, 255]), Rgba([166, 136, 126, 255]), Rgba([179, 143, 131, 255]), Rgba([192, 150, 136, 255]), Rgba([205, 157, 141, 255]), Rgba([218, 164, 146, 255]), Rgba([231, 171, 151, 255]), Rgba([244, 178, 156, 255]), Rgba([1, 185, 161, 255]), Rgba([14, 192, 166, 255]), Rgba([27, 199, 171, 255]), Rgba([40, 206, 176, 255])], width: 4, height: 4 }
}
fn tile_top_image() -> TestImage {
    let mut image = top_image();
    image.width = 2;
    image.height = 2;
    image
}
impl GenericImageView for TestImage {
    type Pixel = Rgba<u8>;
    fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel { self.data[(y * self.width + x) as usize] }
}
impl GenericImage for TestImage {
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) { self.data[(y * self.width + x) as usize] = pixel; }
}

fn shrink_to_bounds_of_probe(rect: Rect, image: &TestImage) -> Rect {
    let (width, height) = image.dimensions();
    let x = std::cmp::min(rect.x, width);
    let y = std::cmp::min(rect.y, height);
    let width = std::cmp::min(rect.width, width - x);
    let height = std::cmp::min(rect.height, height - y);
    Rect { x, y, width, height }
}

fn assert_data(image: TestImage, expected: [Rgba<u8>; 16]) {
    for index in 0..16 { assert_eq!(image.data[index].0, expected[index].0, "pixel {index}"); }
}

fn png_color_type_info(info: &png::Info<'_>) -> image::ExtendedColorType {
    use image::ExtendedColorType::*;
    match (info.color_type, info.bit_depth) {
        (png::ColorType::Grayscale, png::BitDepth::One) => L1,
        (png::ColorType::Grayscale, png::BitDepth::Two) => L2,
        (png::ColorType::Grayscale, png::BitDepth::Four) => L4,
        (png::ColorType::Grayscale, png::BitDepth::Eight) => L8,
        (png::ColorType::Grayscale, png::BitDepth::Sixteen) => L16,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::One) => La1,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Two) => La2,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Four) => La4,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => La8,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Sixteen) => La16,
        (png::ColorType::Rgb, png::BitDepth::One) => Rgb1,
        (png::ColorType::Rgb, png::BitDepth::Two) => Rgb2,
        (png::ColorType::Rgb, png::BitDepth::Four) => Rgb4,
        (png::ColorType::Rgb, png::BitDepth::Eight) => Rgb8,
        (png::ColorType::Rgb, png::BitDepth::Sixteen) => Rgb16,
        (png::ColorType::Rgba, png::BitDepth::One) => Rgba1,
        (png::ColorType::Rgba, png::BitDepth::Two) => Rgba2,
        (png::ColorType::Rgba, png::BitDepth::Four) => Rgba4,
        (png::ColorType::Rgba, png::BitDepth::Eight) => Rgba8,
        (png::ColorType::Rgba, png::BitDepth::Sixteen) => Rgba16,
        (png::ColorType::Indexed, png::BitDepth::One) => Unknown(1),
        (png::ColorType::Indexed, png::BitDepth::Two) => Unknown(2),
        (png::ColorType::Indexed, png::BitDepth::Four) => Unknown(4),
        (png::ColorType::Indexed, png::BitDepth::Eight) => Unknown(8),
        (png::ColorType::Indexed, png::BitDepth::Sixteen) => Unknown(16),
    }
}
fn decoded_png_color_type(color: png::ColorType, depth: png::BitDepth) -> image::ExtendedColorType {
    let mut info = png::Info::default();
    info.color_type = color;
    info.bit_depth = depth;
    png_color_type_info(&info)
}


fn lerp_u8_copied_body(a: u8, b: u8, ratio: f32) -> u8 {
    use num::NumCast;
    let a = <f32 as NumCast>::from(a).unwrap();
    let b = <f32 as NumCast>::from(b).unwrap();
    let res = a + (b - a) * ratio;
    if res > NumCast::from(u8::MAX).unwrap() {
        u8::MAX
    } else if res < NumCast::from(0).unwrap() {
        NumCast::from(0).unwrap()
    } else {
        NumCast::from(res).unwrap()
    }
}

fn main() {    assert_eq!(lerp_u8_copied_body(10, 20, 0.5), 15);
    assert_eq!(lerp_u8_copied_body(10, 250, 2.0), 255);
    assert_eq!(lerp_u8_copied_body(20, 10, 2.0), 0);

    let mut image = base_image();
    invert(&mut image);
    assert_data(image, [Rgba([255, 255, 255, 255]), Rgba([242, 248, 250, 255]), Rgba([229, 241, 245, 255]), Rgba([216, 234, 240, 255]), Rgba([203, 227, 235, 255]), Rgba([190, 220, 230, 255]), Rgba([177, 213, 225, 255]), Rgba([164, 206, 220, 255]), Rgba([151, 199, 215, 255]), Rgba([138, 192, 210, 255]), Rgba([125, 185, 205, 255]), Rgba([112, 178, 200, 255]), Rgba([99, 171, 195, 255]), Rgba([86, 164, 190, 255]), Rgba([73, 157, 185, 255]), Rgba([60, 150, 180, 255])]);
    let mut image = base_image();
    flip_horizontal_in_place(&mut image);
    assert_data(image, [Rgba([39, 21, 15, 255]), Rgba([26, 14, 10, 255]), Rgba([13, 7, 5, 255]), Rgba([0, 0, 0, 255]), Rgba([91, 49, 35, 255]), Rgba([78, 42, 30, 255]), Rgba([65, 35, 25, 255]), Rgba([52, 28, 20, 255]), Rgba([143, 77, 55, 255]), Rgba([130, 70, 50, 255]), Rgba([117, 63, 45, 255]), Rgba([104, 56, 40, 255]), Rgba([195, 105, 75, 255]), Rgba([182, 98, 70, 255]), Rgba([169, 91, 65, 255]), Rgba([156, 84, 60, 255])]);
    let mut image = base_image();
    flip_vertical_in_place(&mut image);
    assert_data(image, [Rgba([156, 84, 60, 255]), Rgba([169, 91, 65, 255]), Rgba([182, 98, 70, 255]), Rgba([195, 105, 75, 255]), Rgba([104, 56, 40, 255]), Rgba([117, 63, 45, 255]), Rgba([130, 70, 50, 255]), Rgba([143, 77, 55, 255]), Rgba([52, 28, 20, 255]), Rgba([65, 35, 25, 255]), Rgba([78, 42, 30, 255]), Rgba([91, 49, 35, 255]), Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255])]);
    let mut image = base_image();
    rotate180_in_place(&mut image);
    assert_data(image, [Rgba([195, 105, 75, 255]), Rgba([182, 98, 70, 255]), Rgba([169, 91, 65, 255]), Rgba([156, 84, 60, 255]), Rgba([143, 77, 55, 255]), Rgba([130, 70, 50, 255]), Rgba([117, 63, 45, 255]), Rgba([104, 56, 40, 255]), Rgba([91, 49, 35, 255]), Rgba([78, 42, 30, 255]), Rgba([65, 35, 25, 255]), Rgba([52, 28, 20, 255]), Rgba([39, 21, 15, 255]), Rgba([26, 14, 10, 255]), Rgba([13, 7, 5, 255]), Rgba([0, 0, 0, 255])]);
    let mut image = base_image();
    replace(&mut image, &top_image(), 1, 1);
    assert_data(image, [Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255]), Rgba([52, 28, 20, 255]), Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([127, 115, 111, 255]), Rgba([104, 56, 40, 255]), Rgba([153, 129, 121, 255]), Rgba([166, 136, 126, 255]), Rgba([179, 143, 131, 255]), Rgba([156, 84, 60, 255]), Rgba([205, 157, 141, 255]), Rgba([218, 164, 146, 255]), Rgba([231, 171, 151, 255])]);
    let mut image = base_image();
    overlay(&mut image, &top_image(), 1, 1);
    assert_data(image, [Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255]), Rgba([52, 28, 20, 255]), Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([127, 115, 111, 255]), Rgba([104, 56, 40, 255]), Rgba([153, 129, 121, 255]), Rgba([166, 136, 126, 255]), Rgba([179, 143, 131, 255]), Rgba([156, 84, 60, 255]), Rgba([205, 157, 141, 255]), Rgba([218, 164, 146, 255]), Rgba([231, 171, 151, 255])]);
    let mut image = base_image();
    tile(&mut image, &tile_top_image());
    assert_data(image, [Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([127, 115, 111, 255]), Rgba([140, 122, 116, 255]), Rgba([127, 115, 111, 255]), Rgba([140, 122, 116, 255]), Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([101, 101, 101, 255]), Rgba([114, 108, 106, 255]), Rgba([127, 115, 111, 255]), Rgba([140, 122, 116, 255]), Rgba([127, 115, 111, 255]), Rgba([140, 122, 116, 255])]);
    let mut image = base_image();
    assert!(image.copy_within(Rect { x: 0, y: 0, width: 3, height: 3 }, 1, 1));
    assert_data(image, [Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255]), Rgba([52, 28, 20, 255]), Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([104, 56, 40, 255]), Rgba([52, 28, 20, 255]), Rgba([65, 35, 25, 255]), Rgba([78, 42, 30, 255]), Rgba([156, 84, 60, 255]), Rgba([104, 56, 40, 255]), Rgba([117, 63, 45, 255]), Rgba([130, 70, 50, 255])]);
    let mut image = base_image();
    assert!(!image.copy_within(Rect { x: 0, y: 0, width: 4, height: 1 }, 1, 0));
    assert_data(image, [Rgba([0, 0, 0, 255]), Rgba([13, 7, 5, 255]), Rgba([26, 14, 10, 255]), Rgba([39, 21, 15, 255]), Rgba([52, 28, 20, 255]), Rgba([65, 35, 25, 255]), Rgba([78, 42, 30, 255]), Rgba([91, 49, 35, 255]), Rgba([104, 56, 40, 255]), Rgba([117, 63, 45, 255]), Rgba([130, 70, 50, 255]), Rgba([143, 77, 55, 255]), Rgba([156, 84, 60, 255]), Rgba([169, 91, 65, 255]), Rgba([182, 98, 70, 255]), Rgba([195, 105, 75, 255])]);

    let sample_image = base_image();
    assert_eq!(sample_nearest(&sample_image, 0.25, 0.25).map(|p| p.0), Some([65, 35, 25, 255]));
    assert_eq!(sample_nearest(&sample_image, 0.1, 0.9).map(|p| p.0), Some([156, 84, 60, 255]));
    assert_eq!(sample_nearest(&sample_image, -0.1, 0.5), None);
    assert_eq!(sample_nearest(&sample_image, 0.5, 1.1), None);
    assert_eq!(interpolate_nearest(&sample_image, 1.49, 2.51).map(|p| p.0), Some([169, 91, 65, 255]));
    assert_eq!(interpolate_nearest(&sample_image, 0.49, 0.49).map(|p| p.0), Some([0, 0, 0, 255]));
    assert_eq!(interpolate_nearest(&sample_image, 3.1, 0.0), None);
    assert_eq!(interpolate_nearest(&sample_image, 0.0, -0.1), None);
    let shrunk = shrink_to_bounds_of_probe(Rect { x: 2, y: 3, width: 9, height: 8 }, &sample_image);
    assert_eq!((shrunk.x, shrunk.y, shrunk.width, shrunk.height), (2, 3, 2, 1));
    let clamped = shrink_to_bounds_of_probe(Rect { x: 9, y: 8, width: 4, height: 4 }, &sample_image);
    assert_eq!((clamped.x, clamped.y, clamped.width, clamped.height), (4, 4, 0, 0));

    assert_eq!(decoded_png_color_type(png::ColorType::Grayscale, png::BitDepth::One), image::ExtendedColorType::L1);
    assert_eq!(decoded_png_color_type(png::ColorType::Grayscale, png::BitDepth::Two), image::ExtendedColorType::L2);
    assert_eq!(decoded_png_color_type(png::ColorType::Grayscale, png::BitDepth::Four), image::ExtendedColorType::L4);
    assert_eq!(decoded_png_color_type(png::ColorType::Grayscale, png::BitDepth::Eight), image::ExtendedColorType::L8);
    assert_eq!(decoded_png_color_type(png::ColorType::Grayscale, png::BitDepth::Sixteen), image::ExtendedColorType::L16);
    assert_eq!(decoded_png_color_type(png::ColorType::GrayscaleAlpha, png::BitDepth::One), image::ExtendedColorType::La1);
    assert_eq!(decoded_png_color_type(png::ColorType::GrayscaleAlpha, png::BitDepth::Two), image::ExtendedColorType::La2);
    assert_eq!(decoded_png_color_type(png::ColorType::GrayscaleAlpha, png::BitDepth::Four), image::ExtendedColorType::La4);
    assert_eq!(decoded_png_color_type(png::ColorType::GrayscaleAlpha, png::BitDepth::Eight), image::ExtendedColorType::La8);
    assert_eq!(decoded_png_color_type(png::ColorType::GrayscaleAlpha, png::BitDepth::Sixteen), image::ExtendedColorType::La16);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgb, png::BitDepth::One), image::ExtendedColorType::Rgb1);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgb, png::BitDepth::Two), image::ExtendedColorType::Rgb2);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgb, png::BitDepth::Four), image::ExtendedColorType::Rgb4);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgb, png::BitDepth::Eight), image::ExtendedColorType::Rgb8);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgb, png::BitDepth::Sixteen), image::ExtendedColorType::Rgb16);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgba, png::BitDepth::One), image::ExtendedColorType::Rgba1);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgba, png::BitDepth::Two), image::ExtendedColorType::Rgba2);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgba, png::BitDepth::Four), image::ExtendedColorType::Rgba4);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgba, png::BitDepth::Eight), image::ExtendedColorType::Rgba8);
    assert_eq!(decoded_png_color_type(png::ColorType::Rgba, png::BitDepth::Sixteen), image::ExtendedColorType::Rgba16);
    assert_eq!(decoded_png_color_type(png::ColorType::Indexed, png::BitDepth::One), image::ExtendedColorType::Unknown(1));
    assert_eq!(decoded_png_color_type(png::ColorType::Indexed, png::BitDepth::Two), image::ExtendedColorType::Unknown(2));
    assert_eq!(decoded_png_color_type(png::ColorType::Indexed, png::BitDepth::Four), image::ExtendedColorType::Unknown(4));
    assert_eq!(decoded_png_color_type(png::ColorType::Indexed, png::BitDepth::Eight), image::ExtendedColorType::Unknown(8));
    assert_eq!(decoded_png_color_type(png::ColorType::Indexed, png::BitDepth::Sixteen), image::ExtendedColorType::Unknown(16));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut image = base_image();
        image.copy_within(Rect { x: 4, y: 0, width: 1, height: 1 }, 0, 0);
    }))
    .is_err());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut image = base_image();
        let mut zero = tile_top_image();
        zero.width = 0;
        zero.height = 1;
        tile(&mut image, &zero);
    }))
    .is_err());
}
