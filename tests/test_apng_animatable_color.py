import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
_IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(_IMAGE_ENV) if _IMAGE_ENV else next(
    (candidate for candidate in [ROOT.parent / "clones" / "image", Path("/home/ubuntu/repos/clones/image")] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "image",
)
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
PINNED_IMAGE = "e70e9fe5073f4b298a33b72993847241a8eaaca6"

VALID = ["L8", "La8", "Rgb8", "Rgba8", "L16", "La16", "Rgb16", "Rgba16"]
INVALID = ["L32F", "La32F", "Rgb32F", "Rgba32F"]


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def extract_function(text, signature):
    start = text.index(signature)
    brace = text.index("{", start)
    depth = 0
    for index in range(brace, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[start:index + 1]
    raise AssertionError(f"unterminated Rust function: {signature}")


def decoder_literal(color):
    return (
        "ApngDecoderView { "
        "inner: PngDecoderView { color_type: " + color + ", "
        "limits: Limits { max_image_width: .None, max_image_height: .None, max_alloc: .None } }, "
        "current: .None, previous: .None, dispose: Ext_png__DisposeOp.None, "
        "raw_frame_buffer: [], dispose_region: .None, remaining: 0, has_thumbnail: false }"
    )


def call(color):
    return (
        "codecs__png__ApngDecoder_R__animatable_color_type<[u8]>("
        + decoder_literal("." + color) + ")"
    )


def blood_common():
    return "namespace baport\n"


def valid_test():
    lines = [blood_common(), 'test "apng animatable valid colors" {']
    for color in VALID:
        lines.extend([
            f"    match (try {call(color)}) {{",
            "        .Ok(_) => (),",
            "        .Err(_) => assert false,",
            "    }",
        ])
    lines.append("}")
    return "\n".join(lines) + "\n"


def debug_negative_test():
    chunks = [blood_common()]
    for color in INVALID:
        chunks.append(
            f'''test "apng {color} debug trap" {{
    match (try {call(color)}) {{
        .Ok(_) => (),
        .Err(_) => (),
    }}
}}'''
        )
    return "\n".join(chunks) + "\n"


def release_error_test():
    chunks = [blood_common()]
    for color in INVALID:
        chunks.append(
            f'''test "apng {color} unsupported error without debug assertions" {{
    match (try {call(color)}) {{
        .Ok(_) => assert false,
        .Err(error) => assert match error.value {{
            .Unsupported {{ field0: UnsupportedError {{ format: .Exact {{ field0: .Png }}, kind: .Color {{ field0: .{color} }} }} }} => true,
            _ => false,
        }},
    }}
}}'''
        )
    return "\n".join(chunks) + "\n"


def run_blood(port, filename, database, expect_code):
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    result = subprocess.run(
        ["blood", "--db", str(database), "test", "--engine", "native", filename],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    return result


@unittest.skipUnless(installed(), "requires Blood, rustup and the pinned nightly")
class ApngAnimatableColor(unittest.TestCase):
    def test_private_apng_color_gate_debug_and_release(self):
        if not (IMAGE / "Cargo.toml").is_file():
            self.skipTest("requires pinned image checkout")
        revision = subprocess.check_output(["git", "-C", IMAGE, "rev-parse", "HEAD"], text=True).strip()
        self.assertEqual(revision, PINNED_IMAGE)
        png_source = (IMAGE / "src/codecs/png.rs").read_text()
        method = extract_function(png_source, "fn animatable_color_type(&self) -> Result<(), ImageError>")
        unsupported = extract_function(png_source, "fn unsupported_color(ect: ExtendedColorType) -> ImageError")
        self.assertIn('debug_assert!(false, "{:?} not a valid png color", self.inner.color_type);', method)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "apng_color_oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE}", default-features = false }}\n'
            )
            rust_oracle = '''use image::{ColorType, ExtendedColorType, ImageError, ImageFormat};
use image::error::{UnsupportedError, UnsupportedErrorKind};
use std::panic::{catch_unwind, AssertUnwindSafe};

struct Inner { color_type: ColorType }
struct ApngProbe { inner: Inner }
impl ApngProbe {
    METHOD
}

UNSUPPORTED

fn main() {
    let colors = [
        ("L8", ColorType::L8), ("La8", ColorType::La8), ("Rgb8", ColorType::Rgb8),
        ("Rgba8", ColorType::Rgba8), ("L16", ColorType::L16), ("La16", ColorType::La16),
        ("Rgb16", ColorType::Rgb16), ("Rgba16", ColorType::Rgba16),
        ("L32F", ColorType::L32F), ("La32F", ColorType::La32F),
        ("Rgb32F", ColorType::Rgb32F), ("Rgba32F", ColorType::Rgba32F),
    ];
    for (name, color) in colors {
        let probe = ApngProbe { inner: Inner { color_type: color } };
        match catch_unwind(AssertUnwindSafe(|| probe.animatable_color_type())) {
            Ok(Ok(())) => println!("ok {name}"),
            Ok(Err(ImageError::Unsupported(error))) => {
                println!("error {name} hint {:?} kind {:?}", error.format_hint(), error.kind())
            }
            Ok(Err(other)) => println!("other-error {name} {:?}", other),
            Err(payload) => {
                let message = payload.downcast_ref::<String>().map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("<non-string panic>");
                println!("panic {name} {message}");
            }
        }
    }
}
'''.replace("METHOD", method).replace("UNSUPPORTED", unsupported)
            (oracle_dir / "src/main.rs").write_text(rust_oracle)

            oracle_env = dict(os.environ, CARGO_TARGET_DIR=str(root / "oracle-target"))
            debug_run = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--manifest-path", str(oracle_dir / "Cargo.toml")],
                env=oracle_env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(debug_run.returncode, 0, debug_run.stdout + debug_run.stderr)
            release_run = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--release", "--manifest-path", str(oracle_dir / "Cargo.toml")],
                env=oracle_env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(release_run.returncode, 0, release_run.stdout + release_run.stderr)

            debug_rows = debug_run.stdout.splitlines()
            release_rows = release_run.stdout.splitlines()
            self.assertEqual(debug_rows[:8], [f"ok {color}" for color in VALID])
            self.assertEqual(release_rows[:8], [f"ok {color}" for color in VALID])
            self.assertEqual(
                debug_rows[8:],
                [f"panic {color} {color} not a valid png color" for color in INVALID],
            )
            self.assertEqual(
                release_rows[8:],
                [f"error {color} hint Exact(Png) kind Color({color})" for color in INVALID],
            )
            self.assertEqual(debug_run.stderr.count("panicked at"), 4)
            for color in INVALID:
                self.assertIn(f"{color} not a valid png color", debug_run.stderr)
            self.assertNotIn("panicked at", release_run.stderr)

            debug_port = root / "debug-port"
            env = dict(os.environ)
            env.pop("RUSTFLAGS", None)
            translated_debug = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", debug_port], env=env, capture_output=True, text=True
            )
            self.assertEqual(translated_debug.returncode, 0, translated_debug.stdout + translated_debug.stderr)
            release_port = root / "release-port"
            release_env = dict(env, RUSTFLAGS="-Cdebug-assertions=off")
            translated_release = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", release_port], env=release_env, capture_output=True, text=True
            )
            self.assertEqual(translated_release.returncode, 0, translated_release.stdout + translated_release.stderr)

            for port in [debug_port, release_port]:
                report = json.loads((port / "translation.json").read_text())
                item = next(
                    item for item in report["functions"]
                    if item["rust"] == "codecs::png::ApngDecoder::<R>::animatable_color_type"
                )
                self.assertIsNone(item["todo"])
                (port / "apng_valid_test.blood").write_text(valid_test())
                if port == debug_port:
                    (port / "apng_debug_negative.blood").write_text(debug_negative_test())
                else:
                    (port / "apng_errors_test.blood").write_text(release_error_test())
                blood_env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
                check = subprocess.run(
                    ["blood", "--db", str(port / "check-db"), "check", "--json", "--all-errors"],
                    cwd=port,
                    env=blood_env,
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
                self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
                valid = run_blood(port, "apng_valid_test.blood", port / "valid-db", 0)
                self.assertEqual(valid.returncode, 0, valid.stdout + valid.stderr)
                self.assertIn(
                    "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                    valid.stdout + valid.stderr,
                )

            debug_body = (debug_port / "port.blood").read_text()
            release_body = (release_port / "port.blood").read_text()
            self.assertIn("assert false", debug_body[debug_body.index("animatable_color_type"):debug_body.index("animatable_color_type") + 1200])
            self.assertNotIn("assert false", release_body[release_body.index("animatable_color_type"):release_body.index("animatable_color_type") + 800])

            negative_name = "apng_debug_negative.blood"
            negative = run_blood(debug_port, negative_name, debug_port / "negative-db", 1)
            self.assertEqual(negative.returncode, 1, negative.stdout + negative.stderr)
            negative_output = negative.stdout + negative.stderr
            self.assertIn("listed=0 picked=4 executed=4 passed=0 failed=4 skipped=0 refused=0", negative_output)
            trap_lines = [line for line in negative_output.splitlines() if "blood trap:" in line]
            self.assertEqual(len(trap_lines), 4)
            for line in trap_lines:
                self.assertIn("assertion_failed", line)
                self.assertIn("codecs__png__ApngDecoder_R__animatable_color_type", line)

            errors = run_blood(release_port, "apng_errors_test.blood", release_port / "errors-db", 0)
            self.assertEqual(errors.returncode, 0, errors.stdout + errors.stderr)
            self.assertIn(
                "ok listed=0 picked=4 executed=4 passed=4 failed=0 skipped=0 refused=0",
                errors.stdout + errors.stderr,
            )


if __name__ == "__main__":
    unittest.main()
