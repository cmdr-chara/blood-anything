"""Exercise image's ICO delegation with observable BMP and PNG implementations."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed

META = ("icc_profile", "exif_metadata", "xmp_metadata", "iptc_metadata")
METHODS = ("format_attributes", "prepare_image", "animation_attributes", *META,
           "set_limits", "more_images", "finish")
PREFIX = "codecs__ico__decoder__IcoDecoder_R__"
CHOICE = "BaChoice_codecs_ico_decoder_InnerDecoder"


def oracle(root):
    # Compile the pinned methods unchanged. Substitute two instrumented
    # providers so calls, errors and post-call state can all be observed.
    source = (IMAGE / "src/codecs/ico/decoder.rs").read_text()
    impl = source.split("ImageDecoder for IcoDecoder<R> {", 1)[1]
    methods = [re.search(rf"    fn {name}\(.*?\n    }}", impl, re.S)[0] for name in METHODS]
    code = """
type ImageResult<T> = Result<T, u32>;
type FormatAttributes = bool;
type DecodedAnimationAttributes = u32;
type DecoderPreparedImage = u32;
type Limits = u32;
mod io { pub type SequenceControl = bool; }
struct Provider(u32);
enum InnerDecoder { Bmp(Provider), Png(Box<Provider>) }
use InnerDecoder::*;
struct Holder { inner_decoder: InnerDecoder }
impl Holder {
""" + "\n".join(methods) + """
}
impl Provider {
    fn format_attributes(&self) -> bool { self.0 % 2 == 1 }
    fn advance(&mut self, by: u32) -> ImageResult<u32> {
        self.0 += by;
        if self.0 % 3 == 0 { Err(self.0) } else { Ok(self.0) }
    }
    fn prepare_image(&mut self) -> ImageResult<u32> { self.advance(1) }
    fn animation_attributes(&mut self) -> Option<u32> { self.advance(2).ok() }
    fn more_images(&self) -> bool { self.0 % 2 == 0 }
    fn set_limits(&mut self, value: u32) -> ImageResult<()> { self.advance(value).map(drop) }
    fn finish(&mut self) -> ImageResult<()> { self.advance(9).map(drop) }
"""
    for n, name in enumerate(META, 3):
        code += f"""
    fn {name}(&mut self) -> ImageResult<Option<Vec<u8>>> {{
        self.advance({n}).map(|x| Some(vec![x as u8, {n}]))
    }}
"""
    code += """
}
fn main() {
    for start in 0..12 {
        let inner_decoder = if start < 6 { Bmp(Provider(start)) }
                            else { Png(Box::new(Provider(start))) };
        let mut d = Holder { inner_decoder };
"""
    for name in METHODS:
        arg = "7" if name == "set_limits" else ""
        call = f"d.{name}({arg})"
        if name in META:
            call += ".map(|v| v.unwrap()[0] as u32)"
        if name in ("finish", "set_limits"):
            call += ".map(|_| 0)"
        if name == "animation_attributes":
            call += ".unwrap_or(0) as i64"
        elif name not in ("format_attributes", "more_images"):
            call += ".map(i64::from).unwrap_or_else(|e| -i64::from(e))"
        code += f"""
        let result = {call};
        let state = match &d.inner_decoder {{ Bmp(p) => p.0, Png(p) => p.0 }};
        println!("{{start}} {name} {{result}} {{state}}");
"""
    (root / "main.rs").write_text(code + "} }")
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "main.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def provider(name, *, observe_alloc=False):
    extra = ", expected: Option<u64>" if observe_alloc else ""
    yield f"""
struct {name} {{ n: u32{extra} }}
impl BaTrait_io_decoder_ImageDecoder for {name} {{
    fn format_attributes(p: {name}) -> FormatAttributes {{
        FormatAttributes {{ supports_animation: p.n % 2 == 1, supports_sequence: false,
            icc: .None, exif: .None, xmp: .None, iptc: .None }}
    }}
    fn prepare_image(mut p: {name}) -> std.Result<DecoderPreparedImage, ImageError> {{
        p.n += 1
        if p.n % 3 == 0 {{ return .Err(move failure(p.n)) }}
        .Ok(move io__DecoderPreparedImage_new(p.n, 1, .L8))
    }}
    fn animation_attributes(mut p: {name}) -> Option<DecodedAnimationAttributes> {{
        p.n += 2
        if p.n % 3 == 0 {{ return .None }}
        .Some(DecodedAnimationAttributes {{ loop_count: .Finite {{ field0: p.n }} }})
    }}
    fn more_images(p: {name}) -> SequenceControl {{
        if p.n % 2 == 0 {{ .MaybeMore }} else {{ .None }}
    }}
    fn read_image(mut p: {name}, mut buffer: [u8]) -> std.Result<DecodedImageAttributes, ImageError> {{
        assert false
    }}
"""
    for n, method in enumerate(META, 3):
        yield f"""
    fn {method}(mut p: {name}) -> std.Result<Option<Vec<u8>>, ImageError> {{
        p.n += {n}
        if p.n % 3 == 0 {{ return .Err(move failure(p.n)) }}
        .Ok(.Some(move [p.n.to_u8(), {n}u8]))
    }}
"""
    for method, arg, by in (("finish", "", "9"), ("set_limits", ", move limits: Limits",
                             "match limits.max_image_width { .Some(x) => x, .None => 0 }")):
        check = "assert limits.max_alloc == p.expected" if observe_alloc and method == "set_limits" else ""
        yield f"""
    fn {method}(mut p: {name}{arg}) -> std.Result<(), ImageError> {{
        {check}
        let by: u32 = {by}
        p.n += by
        if p.n % 3 == 0 {{ return .Err(move failure(p.n)) }}
        .Ok(())
    }}
"""
    yield "}"


def fixture(rows):
    yield """namespace baport
fn failure(n: u32) -> ImageError {
    .IoError { field0: BaIoError { kind: .Other, message: "$n" } }
}"""
    yield from provider("Bitmap")
    yield from provider("Portable")
    for line in rows:
        start, name, result, state = line.split()
        variant, data = ("Bmp", "Bitmap") if int(start) < 6 else ("Png", "Portable")
        if name == "format_attributes":
            yield f'test "forward {start}" {{'
            yield f"let d = {CHOICE}<Bitmap, Portable>.{variant} {{ data: {data} {{ n: {start} }} }}"
        receiver = "d" if name in ("format_attributes", "more_images") else "mut d"
        if name == "set_limits":
            receiver += ", move Limits { max_image_width: .Some(7), max_image_height: .None, max_alloc: .None }"
        yield f"let r_{name} = {PREFIX}{name}<Bitmap, Portable>({receiver})"
        if name == "format_attributes":
            yield f"assert r_{name}.supports_animation == {result}"
        elif name == "more_images":
            yield f"assert (r_{name} is .MaybeMore) == {result}"
        elif name == "animation_attributes":
            yield f"assert match r_{name} {{ .None => {result}u32 == 0, .Some(a) => match a.loop_count {{ .Finite {{ field0: n }} => n == {result}, _ => false }} }}"
        elif result.startswith("-"):
            yield f'assert match r_{name} {{ .Err(.IoError {{ field0: e }}) => e.message == "{state}", _ => false }}'
        elif name == "prepare_image":
            yield f"assert match r_{name} {{ .Ok(p) => p.layout.width == {result}, _ => false }}"
        elif name in META:
            yield f"assert match r_{name} {{ .Ok(.Some(v)) => v.len() == 2 && v[0] == {result} && v[1] == {3 + META.index(name)}, _ => false }}"
        else:
            yield f"assert match r_{name} {{ .Ok(_) => true, _ => false }}"
        yield f"assert match d {{ .{variant} {{ data: x }} => x.n == {state}, _ => false }}"
        if name == "finish":
            yield "}"


@unittest.skipUnless(installed(), "requires pinned image and native Blood")
class EnumDispatch(unittest.TestCase):
    def test_ico(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            rows = oracle(root)
            self.assertEqual(len(rows), 120)
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {row["name"]: row["todo"] for row in report["functions"]}
            self.assertTrue(todos[PREFIX + "read_image"])
            for name in METHODS:
                self.assertIsNone(todos[PREFIX + name], name)
            (port / "dispatch_test.blood").write_text("\n".join(fixture(rows)))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db", "--all-errors"],
                           cwd=port, env=env, check=True)
            output = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                              root / "native.db"], cwd=port, env=env, text=True)
            self.assertIn("executed=12 passed=12 failed=0 skipped=0 refused=0", output)

    def test_only_direct_forwarding(self):
        source = """
pub trait Forward {
    fn step(&mut self) -> u32;
    fn alternate(&mut self) -> u32;
    fn guarded(&mut self) -> u32;
    fn extra(&mut self) -> u32;
    fn replaced(&mut self) -> u32;
}
pub enum Side<A, B> { One(A), Two(Box<B>) }
use Side::*;
pub struct Outer<A, B> { edge: Side<A,B>, flag: bool }
impl<A: Forward, B: Forward> Forward for Outer<A,B> {
    fn step(&mut self) -> u32 {
        match &mut self.edge { One(a) => a.step(), Two(b) => b.step() }
    }
    fn alternate(&mut self) -> u32 {
        match &mut self.edge { One(a) => a.step(), Two(b) => b.alternate() }
    }
    fn guarded(&mut self) -> u32 {
        match &mut self.edge { One(a) if self.flag => a.guarded(), Two(b) => b.guarded(), _ => 0 }
    }
    fn extra(&mut self) -> u32 {
        self.flag = false;
        match &mut self.edge { One(a) => a.extra(), Two(b) => b.extra() }
    }
    fn replaced(&mut self) -> u32 {
        match &mut self.edge { One(a) => a.replaced() + 1, Two(b) => b.replaced() }
    }
}

impl<T: Forward> Forward for Box<T> {
    fn step(&mut self) -> u32 { (**self).step() }
    fn alternate(&mut self) -> u32 { (**self).alternate() }
    fn guarded(&mut self) -> u32 { (**self).guarded() }
    fn extra(&mut self) -> u32 { (**self).extra() }
    fn replaced(&mut self) -> u32 { (**self).replaced() }
}
"""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            rust = root / "input.rs"
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            forwarded = [row["rust"].split("::")[-1] for row in report["functions"]
                         if "Outer" in row["rust"] and not row["todo"]]
            self.assertEqual(forwarded, ["step"])
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, check=True)
