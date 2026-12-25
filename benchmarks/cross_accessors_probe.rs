//! Verbatim imageproc template accessor bodies used to compare methods whose
//! implementations live in the dependency crate image. The wrappers are test
//! scaffolding; the four measured bodies keep their original statements.

use image::GrayImage;

pub trait OutputDims {
    fn output_dims(&self) -> (u32, u32);
}

struct ImageTemplate<'a> {
    image: &'a GrayImage,
    template: &'a GrayImage,
}
impl<'a> ImageTemplate<'a> {
    fn new(image: &'a GrayImage, template: &'a GrayImage) -> Self {
        assert!(
            image.width() >= template.width(),
            "image width must be greater than or equal to template width"
        );
        assert!(
            image.height() >= template.height(),
            "image height must be greater than or equal to template height"
        );
        Self { image, template }
    }
}
impl OutputDims for ImageTemplate<'_> {
    fn output_dims(&self) -> (u32, u32) {
        let width = self.image.width() - self.template.width() + 1;
        let height = self.image.height() - self.template.height() + 1;
        (width, height)
    }
}

struct ImageTemplateMask<'a> {
    inner: ImageTemplate<'a>,
    mask: &'a GrayImage,
}
impl<'a> ImageTemplateMask<'a> {
    fn new(image: &'a GrayImage, template: &'a GrayImage, mask: &'a GrayImage) -> Self {
        assert_eq!(
            template.dimensions(),
            mask.dimensions(),
            "the template and mask must be the same size"
        );
        let inner = ImageTemplate::new(image, template);
        Self { inner, mask }
    }
}
impl OutputDims for ImageTemplateMask<'_> {
    fn output_dims(&self) -> (u32, u32) {
        self.inner.output_dims()
    }
}

pub fn template_dims(image: &GrayImage, template: &GrayImage) -> (u32, u32) {
    ImageTemplate::new(image, template).output_dims()
}

pub fn mask_dims(image: &GrayImage, template: &GrayImage, mask: &GrayImage) -> (u32, u32) {
    ImageTemplateMask::new(image, template, mask).output_dims()
}
