"""Check the CICP update with actual RGB profiles from moxcms."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_image_bmp_profiles import IMAGE, translate
from test_typed import installed


COMPUTE = "metadata__cicp__Cicp_to_moxcms_compute_profile"

# Appended only to the oracle copy, to exercise the private conversion.
ORACLE = """
#[doc(hidden)]
pub fn profile_cases() {
    let source = Cicp {
        primaries: CicpColorPrimaries::SmpteRp432,
        matrix: CicpMatrixCoefficients::Identity,
        transfer: CicpTransferCharacteristics::SRgb,
        full_range: CicpVideoFullRangeFlag::FullRange,
    };
    let mut profile = moxcms::ColorProfile::new_srgb();
    println!("base={profile:?}");
    let translated = source.to_moxcms_compute_profile().unwrap().rgb;
    let cicp = translated.cicp.unwrap();
    let result = profile.update_rgb_colorimetry_from_cicp(cicp);
    println!("result={result}");
    println!("updated={profile:?}");
    println!("red={}", translated.red_colorant.x.to_bits());
    let unsupported = Cicp { matrix: CicpMatrixCoefficients::IptPqC2, ..source };
    assert!(unsupported.to_moxcms_compute_profile().is_none());
}
"""


def oracle(root):
    project = root / "oracle"
    (project / "src").mkdir(parents=True)
    image = project / "image"
    shutil.copytree(IMAGE / "src", image / "src")
    for name in ("Cargo.toml", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
        shutil.copy(IMAGE / name, image / name)
    shutil.copy(IMAGE / "Cargo.lock", project / "Cargo.lock")
    with (image / "src/metadata/moxcms.rs").open("a") as source:
        source.write(ORACLE)
    with (image / "src/metadata.rs").open("a") as source:
        source.write("\n#[doc(hidden)] pub use moxcms::profile_cases;\n")
    (project / "Cargo.toml").write_text("""
[package]
name = "image-profile-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = { path = "image", default-features = false }
""")
    (project / "src/main.rs").write_text("fn main() { image::metadata::profile_cases(); }")
    run = subprocess.run(["cargo", "run", "--quiet"], cwd=project, capture_output=True, text=True)
    if run.returncode:
        raise AssertionError(run.stderr[-3000:])
    return dict(line.split("=", 1) for line in run.stdout.splitlines())


def blood_profile(record):
    # For these two profiles, all fields are records, unit or unary variants,
    # arrays and scalar literals. Preserve strings in the ICC text tags.
    def convert(match):
        if match[0].startswith('"'):
            return match[0]
        if match[0].endswith(" {"):
            return "Ext_moxcms__" + match[0]
        return "." + match[0]

    return re.sub(r'"(?:[^"\\]|\\.)*"|\b[A-Z]\w*(?: \{)?', convert, record)


def fixture(data):
    return f"""
namespace baport

layer NewProfile: BaColorProfileNew {{
    fn srgb() -> Ext_moxcms__ColorProfile {{ {blood_profile(data["base"])} }}
}}

layer UpdateCicp: BaColorProfileUpdateCicp {{
    fn update(mut profile: Ext_moxcms__ColorProfile, cicp: Ext_moxcms__CicpProfile) -> bool {{
        assert match profile.cicp {{
            .Some(c) => c.color_primaries is .Bt709 && !c.full_range,
            _ => false
        }}
        assert cicp.color_primaries is .Smpte432 && cicp.transfer_characteristics is .Srgb
        assert cicp.matrix_coefficients is .Identity && cicp.full_range
        profile = {blood_profile(data["updated"])}
        {data["result"]}
    }}
}}

test "CICP updates the profile even when the primitive returns false" {{
    provide {{ NewProfile, UpdateCicp }} {{
        let source = Cicp {{ primaries: .SmpteRp432, matrix: .Identity, transfer: .SRgb, full_range: .FullRange }}
        let actual = {COMPUTE}(source)
        assert match actual {{
            .Some(c) => c.rgb.red_colorant.x.to_bits() == {data["red"]}u64,
            _ => false
        }}
        source.matrix = .IptPqC2
        assert {COMPUTE}(source).is_none()
    }}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ImageCicpProfiles(unittest.TestCase):
    @unittest.skipUnless(IMAGE and IMAGE.exists(), "requires the pinned image checkout")
    def test_profile_operations(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            functions = translate(IMAGE / "Cargo.toml", port)
            for name in (COMPUTE, "cms_provider"):
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(set(functions[COMPUTE]["needs"]),
                             {"BaColorProfileNew", "BaColorProfileUpdateCicp"})
            (port / "profiles_test.blood").write_text(fixture(oracle(root)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "profiles_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-4000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_same_named_dependency_does_not_get_services(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fake = root / "moxcms"
            (fake / "src").mkdir(parents=True)
            (fake / "Cargo.toml").write_text('[package]\nname="moxcms"\nversion="0.8.2"\nedition="2021"\n')
            (fake / "src/lib.rs").write_text("""
pub struct ColorProfile(pub u8);
#[derive(Clone, Copy)] pub struct CicpProfile(pub u8);
impl ColorProfile {
    pub fn update_rgb_colorimetry_from_cicp(&mut self, c: CicpProfile) -> bool {
        self.0 = c.0;
        true
    }
}
""")
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nmoxcms={path="moxcms"}\n'
            )
            (root / "src/lib.rs").write_text("""
use moxcms::{ColorProfile, CicpProfile};
pub fn update(mut p: ColorProfile, c: CicpProfile) -> bool { p.update_rgb_colorimetry_from_cicp(c) }
""")
            port = root / "port"
            functions = translate(root / "Cargo.toml", port)
            self.assertFalse(any(s.startswith("BaColorProfile") for s in functions["update"]["needs"]))
            self.assertNotIn("BaColorProfile", (port / "port.blood").read_text())
