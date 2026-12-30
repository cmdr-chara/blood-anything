"""Run the pinned WebP adapter against corresponding Rust and Blood providers."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


def oracle(root):
    patched = root / "image"
    shutil.copytree(IMAGE / "src", patched / "src")
    for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
        if (IMAGE / name).is_file():
            shutil.copy(IMAGE / name, patched / name)
    path = patched / "src/codecs/webp/decoder.rs"
    provider = Path(__file__).with_name("webp_provider.rs").read_text()
    path.write_text(path.read_text().replace("image_webp::WebPDecoder", "Provider") + provider)
    (root / "Cargo.toml").write_text("""
[package]
name = "webp-probe"
version = "0.1.0"
edition = "2021"
[dependencies]
image = { path = "image", default-features = false, features = ["webp"] }
""")
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { image::codecs::webp::WebPDecoder::probe() }")
    return subprocess.check_output(["cargo", "+" + TOOLCHAIN, "run", "--quiet"],
                                   cwd=root, text=True).splitlines()


SERVICE = "BaHostCall_Ext_image_webp__WebPDecoder___R___"
PREFIX = "codecs__webp__decoder__WebPDecoder_R__"
ERROR = "Ext_image_webp__DecodingError"
METADATA = ("icc_profile", "exif_metadata", "xmp_metadata")


def providers():
    def layer(name, result, body, extra=""):
        return f"""
priv layer Probe_{name}: {SERVICE}{name} {{
    fn invoke(n: u64{extra}) -> {result} {{
        assert n < 12
        {body}
    }}
}}"""

    yield layer("is_animated", "bool", "n % 2 == 1")
    yield layer("has_alpha", "bool", "n % 4 >= 2")
    yield layer("dimensions", "(u32, u32)", "(2, 1)")
    yield layer("num_frames", "u32", "2")
    yield layer("loop_count", "Ext_image_webp__LoopCount", """
        if n % 3 == 0 { return .Forever }
        if n % 3 == 1 { return .Times { field0: 1 } }
        .Times { field0: 65535 }""")
    yield layer("set_background_color", f"std.Result<(), {ERROR}>", """
        assert c[0] == n.to_u8() && c[1] == 8 && c[2] == 3 && c[3] == 255
        if n % 2 == 1 { return .Ok(()) }
        .Err(.NoMoreFrames)""", ", c: [u8; 4]")
    for tag, method in enumerate(METADATA, 1):
        yield layer(method, f"std.Result<Option<Vec<u8>>, {ERROR}>", f"""
        if (n + {tag}) % 3 == 0 {{ return .Ok(.None) }}
        if (n + {tag}) % 3 == 1 {{
            let data: Vec<u8> = [n.to_u8(), {tag}]
            return .Ok(.Some(move data))
        }}
        .Err(.NoMoreFrames)""")
    for method, ty, animated, last, value in [
        ("read_frame", "u32", 1, 29, "1234"),
        ("read_image", "()", 0, 87, "()"),
    ]:
        yield layer(method, f"std.Result<{ty}, {ERROR}>", f"""
        assert n % 2 == {animated}
        dst[0] = n.to_u8()
        if n % 4 < 2 {{ return .Err(.NoMoreFrames) }}
        let at = dst.len() - 1
        dst[at] = {last}
        .Ok({value})""", ", mut dst: [u8]")


def expect(result, success):
    if result == "-1":
        return """.Err(e) => match e.value {
            .Parameter { field0: p } => match p.kind { .NoMoreData => true, _ => false },
            _ => false
        }"""
    return f".Ok(v) => {success}"


def cases(rows):
    yield "namespace baport"
    yield from providers()
    for row in rows:
        fields, pixels = row.split("[")
        n, animated, bg, count, width, height, color, *metadata, delay, current, more = fields.split()
        assert len(metadata) == 3
        data = json.loads("[" + pixels)
        loops = ".Infinite" if count == "0" else ".Finite { field0: " + count + " }"
        yield f"""
test "webp decoder {n}" {{
    let d = BaHostExt_codecs__webp__decoder__WebPDecoder {{ baHost: {n}, current: {int(n) % 3} }}
    let animated = provide {{ Probe_is_animated }} {{ {PREFIX}has_animation<u8>(d) }}
    assert animated == {animated}
    let color = Rgba<u8> {{ field0: [{n}, 8, 3, 255] }}
    let bg = provide {{ Probe_set_background_color }} {{
        try {PREFIX}set_background_color<u8>(mut d, color)
    }}
    assert match bg {{ {expect(bg, 'true')}, _ => false }}
    let anim = provide {{ Probe_loop_count }} {{ {PREFIX}animation_attributes<u8>(mut d) }}
    assert match anim {{ .Some(a) => match a.loop_count {{ {loops} => true, _ => false }}, _ => false }}
    let image = provide {{ Probe_dimensions, Probe_has_alpha }} {{ try {PREFIX}prepare_image<u8>(mut d) }}
    assert match image {{
        .Ok(p) => p.layout.width == {width} && p.layout.height == {height}
            && match p.layout.color {{ .{color} => true, _ => false }},
        _ => false
    }}"""
        for method, result in zip(METADATA, metadata, strict=True):
            value = (".None => true" if result == "0" else
                     f".Some(b) => b.len() == 2 && b[0] == {n} && b[1] == {result}")
            check = expect(result, "match v { " + value + ", _ => false }")
            yield f"""
    let {method} = provide {{ Probe_{method} }} {{ try {PREFIX}{method}<u8>(mut d) }}
    assert match {method} {{ {check}, _ => false }}"""
        delay_check = (".None => true" if delay == "0" else
                       f".Some(t) => t.ratio.numer == {delay} && t.ratio.denom == 1")
        attributes = ("v.x == 0 && v.y == 0 && match v.orientation { .None => true, _ => false }"
                      " && match v.original_color_type { .None => true, _ => false }"
                      " && match v.delay { " + delay_check + ", _ => false }")
        yield f"""
    let dst: Vec<u8> = {[99] * len(data)}
    let read = provide {{ Probe_is_animated, Probe_num_frames, Probe_dimensions, Probe_has_alpha,
                          Probe_read_image, Probe_read_frame }} {{
        try {PREFIX}read_image<u8>(mut d, mut dst[..])
    }}
    assert match read {{ {expect(delay, attributes)}, _ => false }}
    assert d.current == {current} && d.baHost == {n}
    let more = provide {{ Probe_num_frames }} {{ {PREFIX}more_images<u8>(d) }}
    assert match more {{ .MaybeMore => true, _ => false }} == {more}"""
        for index, byte in enumerate(data):
            yield f"    assert dst[{index}] == {byte}"
        yield "}"


@unittest.skipUnless(installed(), "requires pinned image and native Blood")
class WebpProvider(unittest.TestCase):
    def test_webp_decoder(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = oracle(root)
            self.assertEqual(len(rows), 12)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            (port / "webp_test.blood").write_text("\n".join(cases(rows)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", "webp_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=12 passed=12 failed=0 skipped=0 refused=0", result.stdout)
