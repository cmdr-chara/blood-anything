"""Compare ImageReader calls with the pinned methods on a stateful boxed decoder."""
from pathlib import Path
import os
import re
import subprocess
import tempfile
import unittest

from test_image_enum_dispatch import provider
from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


PREFIX = "io__image_reader_type__ImageReader__stream__"


def oracle(root):
    source = (IMAGE / "src/io/image_reader_type.rs").read_text()
    methods = [re.search(rf"    pub fn {name}\(.*?\n    }}", source, re.S)[0]
               for name in ("peek_layout", "animation_attributes", "set_limits")]
    code = """
type ImageResult<T> = Result<T, u32>;
type DecoderPreparedImage = u32;
type DecodedAnimationAttributes = u32;
#[derive(Clone)]
struct Limits { max_alloc: Option<u64> }
trait Decoder {
    fn prepare_image(&mut self) -> ImageResult<u32>;
    fn animation_attributes(&mut self) -> Option<u32>;
    fn set_limits(&mut self, limits: Limits) -> ImageResult<()>;
    fn state(&self) -> u32;
}
struct Probe(u32);
impl Decoder for Probe {
    fn prepare_image(&mut self) -> ImageResult<u32> {
        self.0 += 1;
        if self.0 % 3 == 0 { Err(self.0) } else { Ok(self.0) }
    }
    fn animation_attributes(&mut self) -> Option<u32> {
        self.0 += 2;
        (self.0 % 3 != 0).then_some(self.0)
    }
    fn set_limits(&mut self, limits: Limits) -> ImageResult<()> {
        self.0 += 7;
        print!("{} ", limits.max_alloc.unwrap_or(99));
        if self.0 % 3 == 0 { Err(self.0) } else { Ok(()) }
    }
    fn state(&self) -> u32 { self.0 }
}
struct Reader { inner: Box<dyn Decoder>, limits: Limits }
impl Reader {
""" + "\n".join(methods) + """
}
fn main() {
    for start in 0..12 {
        let mut r = Reader { inner: Box::new(Probe(start)), limits: Limits { max_alloc: Some(17) } };
        let width = r.peek_layout().map(i64::from).unwrap_or_else(|e| -i64::from(e));
        let loops = r.animation_attributes().unwrap_or(0);
        let max_alloc = [None, Some(0), Some(11), Some(u64::MAX)][start as usize % 4];
        let error = r.set_limits(Limits { max_alloc }).err().unwrap_or(0);
        println!("{start} {width} {loops} {} {error} {} {}", max_alloc.unwrap_or(99),
                 r.limits.max_alloc.unwrap_or(99), r.inner.state());
    }
}
"""
    (root / "main.rs").write_text(code)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "main.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def alloc(value):
    return "Option<u64>.None" if value == "99" else f"Option<u64>.Some({value}u64)"


def fixture(rows):
    yield """namespace baport
fn failure(n: u32) -> ImageError {
    .IoError { field0: BaIoError { kind: .Other, message: "$n" } }
}"""
    yield from provider("Probe", observe_alloc=True)
    for row in rows:
        seen, start, width, loops, request, error, stored, state = row.split()
        yield f"""
test "reader {start}" {{
    let reader = BaObjectField_Ext_io__image_reader_type__ImageReader<Probe> {{
        inner: Probe {{ n: {start}, expected: {alloc(seen)} }},
        settings: io__image_reader_type__ImageReaderSettings_default(),
        limits: Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: .Some(17) }},
        last_attributes: DecodedImageAttributes {{ x: 4, y: 5, delay: .None, orientation: .None,
            original_color_type: .None }},
        metadata_buffers: MetadataBuffers {{ exif: .None, icc: .None, xmp: .None, iptc: .None,
            first_meta_retrieved: false }}
    }}
    let layout = try {PREFIX}peek_layout<Probe>(mut reader)
"""
        if width.startswith("-"):
            yield f'assert match layout {{ .Err(e) => match e.value {{ .IoError {{ field0: v }} => v.message == "{width[1:]}", _ => false }}, _ => false }}'
        else:
            yield f"assert match layout {{ .Ok(p) => p.layout.width == {width}, _ => false }}"
        yield f"""
    let animation = {PREFIX}animation_attributes<Probe>(mut reader)
    assert match animation {{
        .None => {loops}u32 == 0,
        .Some(a) => match a.loop_count {{ .Finite {{ field0: n }} => n == {loops}, _ => false }}
    }}
    let result = try {PREFIX}set_limits<Probe>(mut reader, move Limits {{
        max_image_width: .Some(7), max_image_height: .None, max_alloc: {alloc(request)}
    }})
"""
        if error == "0":
            yield "assert result is .Ok(_)"
        else:
            yield f'assert match result {{ .Err(e) => match e.value {{ .IoError {{ field0: v }} => v.message == "{error}", _ => false }}, _ => false }}'
        yield f"""
    assert reader.inner.n == {state}
    assert reader.limits.max_alloc == {alloc(stored)}
    assert reader.last_attributes.x == 4
}}"""


@unittest.skipUnless(installed(), "requires pinned image and native Blood")
class BoxedReader(unittest.TestCase):
    def test_reader(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            rows = oracle(root)
            self.assertEqual(len(rows), 12)
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            (port / "reader_test.blood").write_text("\n".join(fixture(rows)))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            output = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                              root / "native.db"], cwd=port, env=env, text=True)
            self.assertIn("executed=12 passed=12 failed=0 skipped=0 refused=0", output)
