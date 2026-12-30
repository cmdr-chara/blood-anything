"""The translated PnmHeader::write offers the pinned image crate's exact buffers."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_io_write_fmt import CLI, TOOLCHAIN, installed

CHECKOUT = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(CHECKOUT) if CHECKOUT else None

ORACLE = r'''
use image::codecs::pnm::*;
use std::io::{self, Write};
struct Log { data: Vec<u8>, events: Vec<u8>, calls: u64, mode: u64, at: u64 }
impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        self.events.extend_from_slice(buf);
        self.events.push(124);
        if self.calls == self.at {
            if self.mode == 1 { return Err(io::ErrorKind::BrokenPipe.into()); }
            if self.mode == 3 { return Err(io::ErrorKind::Interrupted.into()); }
            if self.mode == 4 { return Ok(0); }
        }
        let n = if self.mode == 2 { buf.len().min(3) } else { buf.len() };
        self.data.extend_from_slice(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { self.events.push(33); Ok(()) }
}
fn report(header: PnmHeader, mode: u64, at: u64) {
    let mut log = Log { data: vec![], events: vec![], calls: 0, mode, at };
    let code = match header.write(&mut log) {
        Ok(()) => 0,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 1,
        Err(e) if e.kind() == io::ErrorKind::WriteZero => 2,
        Err(_) => 99,
    };
    println!("{code}|{}|{:?}|{:?}", log.calls, log.data, log.events);
}
'''

WITNESS = r'''namespace baport
priv struct HeaderLog { data: Vec<u8>, events: Vec<u8>, calls: u64, mode: u64, at: u64 }
impl BaTrait_std_io_Write for HeaderLog {
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        arg0.calls = arg0.calls + 1
        for byte in arg1 { arg0.events.push(byte) }
        arg0.events.push(124u8)
        if arg0.calls == arg0.at {
            if arg0.mode == 1 { return .Err(BaIoError { kind: .BrokenPipe, message: "broken pipe" }) }
            if arg0.mode == 3 { return .Err(BaIoError { kind: .Interrupted, message: "interrupted" }) }
            if arg0.mode == 4 { return .Ok(0u64) }
        }
        let n: u64 = arg1.len()
        if arg0.mode == 2 && n > 3 { n = 3 }
        for byte in arg1[..n] { arg0.data.push(byte) }
        .Ok(n)
    }
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> {
        arg0.events.push(33u8)
        .Ok(())
    }
}
fn header_code(move result: std.Result<(), BaError3>) -> u64 {
    match move result {
        .Ok(_) => 0u64,
        .Err(e) => match e.value.kind { .BrokenPipe => 1u64, .WriteZero => 2u64, _ => 99u64 }
    }
}
'''

TUPLES = ["BlackAndWhite", "BlackAndWhiteAlpha", "Grayscale", "GrayscaleAlpha", "RGB", "RGBAlpha"]


def headers():
    made = []
    for encoding in ("Binary", "Ascii"):
        for kind, extra in (("Bitmap", []), ("Graymap", ["maxwhite"]), ("Pixmap", ["maxval"])):
            for width, height, top in ((0, 1, 255), (4294967295, 10, 65535)):
                fields = f"height: {height}, width: {width}" + "".join(f", {name}: {top}" for name in extra)
                made.append((
                    f"PnmHeader::from({kind}Header {{ encoding: SampleEncoding::{encoding}, {fields} }})",
                    f".{kind} {{ field0: {kind}Header {{ encoding: .{encoding}, {fields} }} }}",
                    ".None",
                ))
    fields = "height: 7, width: 12, depth: 4, maxval: 255"
    choices = [("None", ".None")]
    choices += [(f"Some(ArbitraryTuplType::{name})", f".Some(.{name})") for name in TUPLES]
    choices += [(f'Some(ArbitraryTuplType::Custom("{text}".into()))', f'.Some(.Custom {{ field0: "{text}" }})') for text in ("", "é x")]
    for rust, blood in choices:
        made.append((
            f"PnmHeader::from(ArbitraryHeader {{ {fields}, tupltype: {rust} }})",
            f".Arbitrary {{ field0: ArbitraryHeader {{ {fields}, tupltype: {blood} }} }}",
            ".None",
        ))
    bitmap = "BitmapHeader { encoding: SampleEncoding::Ascii, height: 1, width: 2 }"
    for content in ([], [10, 35, 255, 0, 10]):
        made.append((
            f"PnmHeader::from({bitmap}).probe_encoded(vec!{content})",
            f".Bitmap {{ field0: {bitmap.replace('SampleEncoding::', '.')} }}",
            f".Some({content})",
        ))
    return made


@unittest.skipUnless(IMAGE and IMAGE.exists() and installed(), "requires Blood, pinned rustc and the pinned image checkout")
class PnmHeaderWrite(unittest.TestCase):
    def test_header_write_matches_rust(self):
        cases = [(header, 0, 0) for header in headers()] + [(header, 2, 0) for header in headers()]
        for header in (headers()[3], headers()[15], headers()[-1]):
            cases += [(header, mode, at) for mode in (1, 3, 4) for at in range(1, 15)]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "image"
            shutil.copytree(IMAGE, crate, ignore=shutil.ignore_patterns("target", ".git", "tests"))
            with (crate / "src/codecs/pnm/header.rs").open("a") as source:
                source.write(
                    "impl PnmHeader { #[allow(missing_docs)] pub fn probe_encoded(mut self, bytes: Vec<u8>) -> Self "
                    "{ self.encoded = Some(bytes); self } }\n"
                )
            app = root / "oracle"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "oracle"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n[dependencies]\n'
                'image = { path = "../image", default-features = false, features = ["pnm"] }\n'
            )
            calls = "\n".join(f"    report({header[0]}, {mode}, {at});" for header, mode, at in cases)
            (app / "src/main.rs").write_text(ORACLE + "fn main() {\n" + calls + "\n}\n")
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=app, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr[-3000:])
            answers = [line.split("|", 3) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(answers), len(cases))
            self.assertEqual({answer[0] for answer in answers}, {"0", "1", "2"})
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            todo = {function["name"]: function["todo"] for function in report["functions"]}
            self.assertIsNone(todo["codecs__pnm__header__PnmHeader_write"])
            lines = [WITNESS]
            for index, ((header, mode, at), (code, count, data, events)) in enumerate(zip(cases, answers)):
                lines.append(f'''test "pnm header {index}" {{
    let header = PnmHeader {{ decoded: {header[1]}, encoded: {header[2]} }}
    let log = HeaderLog {{ data: [], events: [], calls: 0, mode: {mode}, at: {at} }}
    let result = try codecs__pnm__header__PnmHeader_write<HeaderLog>(header, mut log)
    assert header_code(move result) == {code}u64
    assert log.calls == {count}u64
    let data: Vec<u8> = {data}
    let events: Vec<u8> = {events}
    assert log.data == data
    assert log.events == events
}}''')
            (port / "header_write_test.blood").write_text("\n".join(lines))
            run = subprocess.run(
                ["blood", "test", "header_write_test.blood", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, "\n".join(line for line in output.splitlines() if "unprepared" not in line and "same as above" not in line)[:4000])
            self.assertIn(f"executed={len(cases)} passed={len(cases)} failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
