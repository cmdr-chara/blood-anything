"""Exercise calibrated BMP profiles and the boundary with moxcms."""

import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest

from test_bmp_row_readers import IMAGE, PREAMBLE
from test_typed import CLI, installed


PROFILE = "codecs__bmp__decoder__CalibratedRgb_to_color_profile"
DECODER = "codecs__bmp__decoder__BmpDecoder_R__"
CALLERS = (
    "read_headers", "read_metadata_impl", "read_metadata", "read_metadata_in_ico_format",
    "new", "with_spec_compliance", "new_without_file_header", "new_with_ico_format",
)

# The profile starts with CICP metadata and no TRCs. The translated image code
# must clear CICP and create all three curves after updating the colorimetry.
LAYERS = """
layer BaseProfile: BaColorProfileNew {
    fn srgb() -> Ext_moxcms__ColorProfile {
        let origin = Ext_moxcms__Xyzd { x: 0.0, y: 0.0, z: 0.0 }
        let cicp = Ext_moxcms__CicpProfile { color_primaries: .Bt709,
            transfer_characteristics: .Srgb, matrix_coefficients: .Identity, full_range: true }
        Ext_moxcms__ColorProfile {
            pcs: .Xyz, color_space: .Rgb, profile_class: .DisplayDevice, rendering_intent: .Perceptual,
            red_colorant: origin, green_colorant: origin, blue_colorant: origin, white_point: origin,
            black_point: .None, media_white_point: .None, luminance: .None, measurement: .None,
            red_trc: .None, green_trc: .None, blue_trc: .None, gray_trc: .None,
            cicp: .Some(cicp), chromatic_adaptation: .None,
            lut_a_to_b_perceptual: .None, lut_a_to_b_colorimetric: .None, lut_a_to_b_saturation: .None,
            lut_b_to_a_perceptual: .None, lut_b_to_a_colorimetric: .None, lut_b_to_a_saturation: .None,
            gamut: .None, copyright: .None, description: .None, device_manufacturer: .None,
            device_model: .None, char_target: .None, viewing_conditions: .None,
            viewing_conditions_description: .None, technology: .None, calibration_date: .None,
            creation_date_time: Ext_moxcms__ColorDateTime {
                year: 2026, month: 1, day_of_the_month: 1, hours: 0, minutes: 0, seconds: 0
            }, version_internal: .V4_3
        }
    }
}

layer Calibration: BaColorProfileUpdate {
    fn update(mut profile: Ext_moxcms__ColorProfile, white: Ext_moxcms__XyY, primaries: Ext_moxcms__ColorPrimaries) {
        assert profile.cicp.is_some() && profile.red_trc.is_none()
        // WHITE_POINT_D65 from moxcms 0.8.2, evaluated as f64 by rustc.
        assert white.x.to_bits() == 4599304975558106750u64
        assert white.y.to_bits() == 4599600502526844918u64 && white.yb == 1.0f64
        assert primaries.red.x == 0.625f32 && primaries.red.y == 0.3125f32
        assert primaries.green.x == 0.25f32 && primaries.green.y == 0.6875f32
        assert primaries.blue.x == 0.125f32 && primaries.blue.y == 0.0625f32
        profile.white_point.z = white.yb
    }
}

priv fn gamma(curve: Option<Ext_moxcms__ToneReprCurve>) -> f32 {
    match curve {
        .Some(.Parametric { field0 }) => { assert field0.len() == 1
            field0[0] },
        _ => { assert false }
    }
}

layer EncodeProfile: BaColorProfileEncode {
    fn encode(profile: Ext_moxcms__ColorProfile) -> std.Result<Vec<u8>, Ext_moxcms__CmsError> {
        assert profile.white_point.z == 1.0f64 && profile.cicp.is_none()
        assert gamma(profile.red_trc) == 1.25f32
        assert gamma(profile.green_trc) == 1.0f32
        assert gamma(profile.blue_trc) == 2.5f32
        .Ok([73u8, 67u8, 67u8])
    }
}

layer RejectProfile: BaColorProfileEncode {
    fn encode(profile: Ext_moxcms__ColorProfile) -> std.Result<Vec<u8>, Ext_moxcms__CmsError> {
        .Err(.InvalidProfile)
    }
}

test "nonpositive and NaN gamma fall back to one" {
    let rgb = CalibratedRgb {
        rx: 0.625, ry: 0.3125, gx: 0.25, gy: 0.6875, bx: 0.125, by: 0.0625,
        gamma_r: -2.0, gamma_g: f32.from_bits(2143289344u32), gamma_b: 0.75
    }
    provide { BaseProfile, Calibration } {
        let profile = codecs__bmp__decoder__CalibratedRgb_to_color_profile(rgb)
        assert profile.white_point.z == 1.0f64 && profile.cicp.is_none()
        assert gamma(profile.red_trc) == 1.0f32
        assert gamma(profile.green_trc) == 1.0f32
        assert gamma(profile.blue_trc) == 0.75f32
    }
}
"""


def fixture():
    # One 24-bit pixel and a BITMAPV4HEADER with calibrated RGB endpoints.
    bmp = bytearray(14 + 108 + 4)
    struct.pack_into("<2sIII", bmp, 0, b"BM", len(bmp), 0, 122)
    struct.pack_into("<IiiHH", bmp, 14, 108, 1, 1, 1, 24)
    struct.pack_into("<9I", bmp, 14 + 60, *(n << 26 for n in (10, 5, 1, 4, 11, 1, 2, 1, 13)))
    struct.pack_into("<3I", bmp, 14 + 96, 5 << 14, 0, 10 << 14)
    tests = [PREAMBLE, LAYERS]
    dib = bmp[14:]
    ico = dib.copy()
    # ICO stores the height of the pixels and the AND mask together.
    struct.pack_into("<i", ico, 8, 2)
    for method, data, layer, extra_arg, flags in (
        ("new", bmp, "EncodeProfile", "", "!decoded.no_file_header"),
        ("new", bmp, "RejectProfile", "", "!decoded.no_file_header"),
        ("with_spec_compliance", bmp, "EncodeProfile", ", .Strict", "decoded.spec_strictness is .Strict"),
        ("new_without_file_header", dib, "EncodeProfile", "", "decoded.no_file_header"),
        ("new_with_ico_format", ico, "EncodeProfile", "", "decoded.no_file_header && decoded.add_alpha_channel"),
    ):
        check = "decoded.icc_profile.is_none()"
        if layer == "EncodeProfile":
            check = "match decoded.icc_profile { .Some(data) => data == expected, _ => false }"
        tests.append(f"""
test "BMP V4 metadata via {method} with {layer}" {{
    let tape = Tape {{ data: {list(data)}, at: 0, reads: 0, fault: 0, log: "" }}
    provide {{ Reserve, BaseProfile, Calibration, {layer} }} {{
        let decoded = match (try {DECODER}{method}<Tape>(move tape{extra_arg})) {{
            .Ok(value) => value, .Err(_) => {{ assert false }}
        }}
        assert decoded.data_offset == {122 if data is bmp else 108}u64
        assert decoded.width == 1 && decoded.height == 1
        assert {flags}
        let expected: Vec<u8> = [73, 67, 67]
        assert {check}
    }}
}}
""")
    return "\n".join(tests)


def translate(manifest, port):
    subprocess.run([*CLI, manifest, port], check=True, capture_output=True, text=True)
    report = json.loads((port / "translation.json").read_text())
    return {row["name"]: row for row in report["functions"]}


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ImageBmpProfiles(unittest.TestCase):
    @unittest.skipUnless(IMAGE and IMAGE.exists(), "requires the pinned BA_IMAGE_CHECKOUT")
    def test_calibration_and_metadata(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            functions = translate(IMAGE / "Cargo.toml", port)
            services = {"BaColorProfileNew", "BaColorProfileUpdate"}
            self.assertIsNone(functions[PROFILE]["todo"])
            self.assertEqual(set(functions[PROFILE]["needs"]), services)
            for name in CALLERS:
                row = functions[DECODER + name]
                self.assertIsNone(row["todo"], name)
                self.assertEqual(
                    {s for s in row["needs"] if s.startswith("BaColorProfile")},
                    services | {"BaColorProfileEncode"}, name,
                )
            (port / "profiles_test.blood").write_text(fixture())
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "profiles_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-4000:])
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", result.stdout)

    def test_same_named_path_dependency_gets_no_services(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fake = root / "moxcms"
            (fake / "src").mkdir(parents=True)
            (fake / "Cargo.toml").write_text('[package]\nname="moxcms"\nversion="0.8.2"\nedition="2021"\n')
            (fake / "src/lib.rs").write_text("""
pub struct ColorProfile(pub u8);
impl ColorProfile {
    pub fn new_srgb() -> Self { Self(9) }
    pub fn update_rgb_colorimetry(&mut self, w: u8, p: u8) { self.0 = w + p; }
    pub fn encode(&self) -> Result<Vec<u8>, u8> { Err(self.0) }
}
""")
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nmoxcms={path="moxcms"}\n'
            )
            (root / "src/lib.rs").write_text("""
use moxcms::ColorProfile;
pub fn new_profile() -> ColorProfile { ColorProfile::new_srgb() }
pub fn update(p: &mut ColorProfile) { p.update_rgb_colorimetry(1, 3) }
pub fn encode(p: &ColorProfile) -> Result<Vec<u8>, u8> { p.encode() }
""")
            port = root / "port"
            functions = translate(root / "Cargo.toml", port)
            for name in ("new_profile", "update", "encode"):
                self.assertFalse(any(s.startswith("BaColorProfile") for s in functions[name]["needs"]))
            self.assertNotIn("BaColorProfile", (port / "port.blood").read_text())
