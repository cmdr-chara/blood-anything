// Test dependency substituted into the pinned decoder module.
use image_webp::DecodingError as Fault;

struct Provider<R>(R, u8);
impl<R> Provider<R> {
    fn new(reader: R) -> Result<Self, Fault> {
        Ok(Self(reader, 0))
    }
    fn is_animated(&self) -> bool {
        self.1 % 2 == 1
    }
    fn has_alpha(&self) -> bool {
        self.1 % 4 >= 2
    }
    fn dimensions(&self) -> (u32, u32) {
        (2, 1)
    }
    fn num_frames(&self) -> u32 {
        2
    }
    fn loop_count(&self) -> LoopCount {
        match self.1 % 3 {
            0 => LoopCount::Forever,
            1 => LoopCount::Times(1.try_into().unwrap()),
            _ => LoopCount::Times(u16::MAX.try_into().unwrap()),
        }
    }
    fn set_background_color(&mut self, rgba: [u8; 4]) -> Result<(), Fault> {
        assert_eq!(rgba, [self.1, 8, 3, 255]);
        if self.is_animated() {
            Ok(())
        } else {
            Err(Fault::NoMoreFrames)
        }
    }
    fn metadata(&self, tag: u8) -> Result<Option<Vec<u8>>, Fault> {
        match (self.1 + tag) % 3 {
            0 => Ok(None),
            1 => Ok(Some(vec![self.1, tag])),
            _ => Err(Fault::NoMoreFrames),
        }
    }
    fn icc_profile(&mut self) -> Result<Option<Vec<u8>>, Fault> {
        self.metadata(1)
    }
    fn exif_metadata(&mut self) -> Result<Option<Vec<u8>>, Fault> {
        self.metadata(2)
    }
    fn xmp_metadata(&mut self) -> Result<Option<Vec<u8>>, Fault> {
        self.metadata(3)
    }
    fn read_frame(&mut self, bytes: &mut [u8]) -> Result<u32, Fault> {
        assert!(self.is_animated());
        self.fill(bytes, 29)?;
        Ok(1234)
    }
    fn read_image(&mut self, bytes: &mut [u8]) -> Result<(), Fault> {
        assert!(!self.is_animated());
        self.fill(bytes, 87)
    }
    fn fill(&self, bytes: &mut [u8], value: u8) -> Result<(), Fault> {
        bytes[0] = self.1;
        if self.1 % 4 < 2 {
            return Err(Fault::NoMoreFrames);
        }
        *bytes.last_mut().unwrap() = value;
        Ok(())
    }
}

fn result<T>(r: ImageResult<T>, ok: impl FnOnce(T) -> i32) -> i32 {
    match r {
        Ok(v) => ok(v),
        Err(ImageError::Parameter(e)) if e.kind() == ParameterErrorKind::NoMoreData => -1,
        Err(e) => panic!("{e}"),
    }
}

impl WebPDecoder<std::io::Cursor<Vec<u8>>> {
    pub fn probe() {
        for n in 0..12 {
            let mut d = Self::new(std::io::Cursor::new(vec![])).unwrap();
            d.inner.1 = n;
            d.current = u32::from(n % 3);
            let animated = d.has_animation();
            let bg = result(d.set_background_color(Rgba([n, 8, 3, 255])), |_| 1);
            let count = match d.animation_attributes().unwrap().loop_count {
                crate::metadata::LoopCount::Infinite => 0,
                crate::metadata::LoopCount::Finite(v) => v.get(),
            };
            let prepared = d.prepare_image().unwrap();
            let mut bytes = vec![99; prepared.total_bytes() as usize];
            let layout = prepared.layout;
            print!(
                "{n} {animated} {bg} {count} {} {} {:?}",
                layout.width, layout.height, layout.color
            );
            for m in [d.icc_profile(), d.exif_metadata(), d.xmp_metadata()] {
                let code = result(m, |v| {
                    v.map_or(0, |v| {
                        assert_eq!(v.len(), 2);
                        assert_eq!(v[0], n);
                        i32::from(v[1])
                    })
                });
                print!(" {code}");
            }
            let delay = result(d.read_image(&mut bytes), |v| {
                assert!(
                    v.x == 0
                        && v.y == 0
                        && v.orientation.is_none()
                        && v.original_color_type.is_none()
                );
                v.delay.map_or(0, |d| d.as_millis() as i32)
            });
            let more = matches!(d.more_images(), SequenceControl::MaybeMore);
            println!(" {delay} {} {more} {bytes:?}", d.current);
        }
    }
}
