"""Compare the four BMP row readers with the pinned image crate.

The oracle module is appended to a copy of the real decoder, so the original
private methods run unchanged against the same reader, faults and resumptions.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

READERS = (
    "read_palettized_pixel_data",
    "read_16_bit_pixel_data",
    "read_32_bit_pixel_data",
    "read_full_byte_pixel_data",
)

ORACLE = r'''
#[allow(missing_docs)]
pub mod ba_oracle {
    use super::*;
    use std::io::Read;

    struct Tape { data: Vec<u8>, at: u64, reads: u64, fault: u64, log: String }
    impl Read for Tape {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> { unreachable!() }
        fn read_exact(&mut self, out: &mut [u8]) -> io::Result<()> {
            self.reads += 1;
            self.log.push_str(&format!("r{},", out.len()));
            for slot in out.iter_mut() {
                if self.at >= self.data.len() as u64 {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                }
                *slot = self.data[self.at as usize];
                self.at += 1;
            }
            if self.reads == self.fault { return Err(io::Error::from(io::ErrorKind::TimedOut)); }
            Ok(())
        }
    }
    impl BufRead for Tape {
        fn fill_buf(&mut self) -> io::Result<&[u8]> { unreachable!() }
        fn consume(&mut self, _: usize) { unreachable!() }
    }
    impl Seek for Tape {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            match from {
                SeekFrom::Start(at) => { self.log.push_str(&format!("s{at},")); self.at = at; }
                SeekFrom::End(at) => {
                    self.log.push_str(&format!("e{at},"));
                    self.at = (self.data.len() as i64 + at) as u64;
                }
                SeekFrom::Current(_) => unreachable!(),
            }
            Ok(self.at)
        }
        fn stream_position(&mut self) -> io::Result<u64> { self.log.push_str("p,"); Ok(self.at) }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self, bound: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % bound
        }
    }

    struct Chunks { data: Vec<u8>, at: usize, step: usize, fills: u64, fault: u64, log: String }
    impl Read for Chunks {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> { unreachable!() }
    }
    impl BufRead for Chunks {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            self.fills += 1;
            self.log.push_str("f,");
            if self.fills == self.fault { return Err(io::Error::from(io::ErrorKind::TimedOut)); }
            let end = (self.at + self.step).min(self.data.len());
            Ok(&self.data[self.at..end])
        }
        fn consume(&mut self, n: usize) { self.log.push_str(&format!("c{n},")); self.at += n; }
    }

    pub fn emit_rle() {
        let mut rng = Rng(77);
        println!("cases");
        for _ in 0..120 {
            let data: Vec<u8> = (0..rng.next(24)).map(|_| rng.next(256) as u8).collect();
            let (step, fault) = (1 + rng.next(6), rng.next(12));
            let sizes: Vec<u64> = (0..8).map(|_| rng.next(8)).collect();
            let mut source = Chunks { data: data.clone(), at: 0, step: step as usize, fills: 0, fault, log: String::new() };
            let mut text = String::new();
            let mut reader = RleReader::new(&mut source);
            for &size in &sizes {
                let mut out = [9u8; 8];
                let result = if size == 0 {
                    reader.read_byte().map(|value| out[0] = value)
                } else {
                    reader.read_exact(&mut out[..size as usize])
                };
                match result {
                    Ok(()) => text.push_str("ok"),
                    Err(e) if e.kind() == io::ErrorKind::TimedOut => text.push_str("fault"),
                    Err(e) => text.push_str(&format!("{:?}:{e}", e.kind())),
                }
                text.push_str(&format!("|{}|", reader.bytes_read()));
                for value in out { text.push_str(&format!("{value},")); }
                text.push(';');
            }
            println!("{step} {fault} {sizes:?} {data:?}={text}{}", source.log);
        }
    }

    pub fn emit() {
        let mut rng = Rng(20261230);
        println!("cases");
        for case in 0..280u64 {
            let mode = case % 14;
            let (kind, bits) = match mode {
                0 | 1 => (0, 1u16), 2 | 3 => (0, 2), 4 | 5 => (0, 4), 6 | 7 => (0, 8),
                8 | 9 => (1, 16), 10 | 11 => (2, 32),
                12 => (3, 24), _ => (3, 32),
            };
            let format = if mode == 12 { 0 } else if mode == 13 { 1 + rng.next(3) } else { 0 };
            let indexed = bits == 8 && rng.next(3) == 0;
            let alpha = format == 2 || rng.next(2) == 0;
            let (width, height) = (1 + rng.next(9) as i32, 1 + rng.next(4) as i32);
            let (top, strict) = (rng.next(2) == 0, rng.next(2) == 0);
            let start = if rng.next(4) == 0 { rng.next(height as u64) as u32 } else { 0 };
            let offset = rng.next(5);
            let masks: [u32; 4] = if bits == 16 {
                [[0x7c00, 0x3e0, 0x1f, 0], [0xf800, 0x7e0, 0x1f, 0], [0xf00, 0xf0, 0xf, 0xf000]][rng.next(3) as usize]
            } else {
                [[0xff0000, 0xff00, 0xff, 0], [0x3ff00000, 0xffc00, 0x3ff, 0xc0000000],
                 [0xff, 0xff00, 0xff0000, 0xff000000]][rng.next(3) as usize]
            };
            let own = rng.next(2) == 0;
            let row = (i64::from(bits) * i64::from(width) + 31) / 32 * 4;
            let row = if kind == 2 || format != 0 { i64::from(width) * 4 } else { row };
            let full = offset + row as u64 * height as u64;
            let size = match rng.next(4) { 0 => full - 1, 1 => offset + rng.next(full - offset), _ => full };
            let fault = if rng.next(4) == 0 { 1 + rng.next(height as u64) } else { 0 };
            let data: Vec<u8> = (0..size).map(|_| rng.next(256) as u8).collect();
            let palette: Vec<[u8; 3]> = (0..256).map(|i| [i as u8, (i * 7 + 3) as u8, (255 - i) as u8]).collect();

            let strictness = if strict { SpecCompliance::Strict } else { SpecCompliance::Lenient };
            let fields = Bitfields::from_mask(masks[0], masks[1], masks[2], masks[3], if bits == 16 { 16 } else { 32 }, SpecCompliance::Lenient).unwrap();
            let other = Bitfields::from_mask(masks[0], masks[1], masks[2], masks[3], if bits == 16 { 16 } else { 32 }, SpecCompliance::Lenient).unwrap();
            let mut decoder = BmpDecoder::new_decoder(Tape { data: data.clone(), at: 0, reads: 0, fault, log: String::new() });
            decoder.indexed_color = indexed;
            decoder.width = width;
            decoder.height = height;
            decoder.data_offset = offset;
            decoder.top_down = top;
            decoder.add_alpha_channel = alpha;
            decoder.bit_count = bits;
            decoder.palette = Some(palette);
            decoder.bitfields = Some(fields);
            decoder.spec_strictness = strictness;
            decoder.state = DecoderState::ReadingRowData { rows_decoded: start };
            let mut out = vec![9u8; width as usize * height as usize * decoder.num_channels()];
            let mut text = String::new();
            for _ in 0..2 {
                let result = match kind {
                    0 => decoder.read_palettized_pixel_data(&mut out),
                    1 => decoder.read_16_bit_pixel_data(&mut out, if own { None } else { Some(&other) }),
                    2 => decoder.read_32_bit_pixel_data(&mut out),
                    _ => decoder.read_full_byte_pixel_data(&mut out, [
                        &FormatFullBytes::RGB24, &FormatFullBytes::RGB32,
                        &FormatFullBytes::RGBA32, &FormatFullBytes::Format888,
                    ][format as usize]),
                };
                text.push_str(match result {
                    Ok(()) => "ok",
                    Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => "eof",
                    Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::TimedOut => "fault",
                    Err(_) => "other",
                });
                text.push_str(&format!("|{}|{}|{}|", decoder.rows_decoded().rows(), decoder.reader.at, decoder.reader.log));
                for value in &out { text.push_str(&format!("{value},")); }
                text.push(';');
            }
            println!("{kind} {bits} {format} {indexed} {alpha} {width} {height} {top} {strict} {start} {offset} {own} {fault} {} {} {} {} {:?}={text}",
                masks[0], masks[1], masks[2], masks[3], data);
        }
    }
}
'''

PREAMBLE = r'''namespace baport
priv struct Tape { data: Vec<u8>, at: u64, reads: u64, fault: u64, log: str }
impl BaTrait_std_io_Read for Tape {
    fn read(mut arg0: Tape, mut arg1: [u8]) -> std.Result<u64, BaIoError> { assert false }
    fn read_exact(mut arg0: Tape, mut arg1: [u8]) -> std.Result<(), BaIoError> {
        arg0.reads += 1
        arg0.log.push("r${arg1.len()},")
        for i in 0..arg1.len() {
            if arg0.at >= arg0.data.len() { return .Err(BaIoError { kind: .UnexpectedEof, message: "eof" }) }
            arg1[i] = arg0.data[arg0.at]
            arg0.at += 1
        }
        if arg0.reads == arg0.fault { return .Err(BaIoError { kind: .TimedOut, message: "fault" }) }
        .Ok(())
    }
}
impl BaTrait_std_io_Seek for Tape {
    fn seek(mut arg0: Tape, move arg1: Ext_std__io__SeekFrom) -> std.Result<u64, BaIoError> {
        match arg1 {
            .Start { field0 } => { arg0.log.push("s${field0},")
                arg0.at = field0 },
            .End { field0 } => { arg0.log.push("e${field0},")
                arg0.at = (arg0.data.len().to_i64() + field0).to_u64() },
            .Current { .. } => { assert false }
        }
        .Ok(arg0.at)
    }
    fn seek_relative(mut arg0: Tape, move arg1: i64) -> std.Result<(), BaIoError> { assert false }
    fn stream_position(mut arg0: Tape) -> std.Result<u64, BaIoError> {
        arg0.log.push("p,")
        .Ok(arg0.at)
    }
}
layer Reserve: BaVecReserve_u8 {
    fn exact(mut source: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 1 && align == 1
        let items = std.buf.filled<u8>(additional, 0u8)
        items.truncate(0)
        source = std.Vec<u8> { items: items }
        .Ok(())
    }
}
fn outcome(result: std.Result<(), BaError0>) -> str {
    match result {
        .Ok(_) => "ok",
        .Err(e) => match e.value {
            .IoError { field0 } => match field0.kind { .UnexpectedEof => "eof", .TimedOut => "fault", _ => "other" },
            _ => "other"
        }
    }
}
fn masks(m: [u32], bits: u16) -> Bitfields {
    let limit: u32 = if bits == 16 { 16 } else { 32 }
    match (try codecs__bmp__decoder__Bitfields_from_mask(m[0], m[1], m[2], m[3], limit, .Lenient)) {
        .Ok(value) => value,
        .Err(_) => { assert false }
    }
}
fn drive(kind: u64, bits: u16, format: u64, indexed: bool, alpha: bool, width: i32, height: i32, top: bool,
         strict: bool, start: u32, offset: u64, own: bool, fault: u64, m: [u32], data: [u8]) -> str needs { BaVecReserve_u8 } {
    let decoder = codecs__bmp__decoder__BmpDecoder_R__new_decoder<Tape>(Tape { data: data.to_vec(), at: 0, reads: 0, fault: fault, log: "" })
    decoder.indexed_color = indexed
    decoder.width = width
    decoder.height = height
    decoder.data_offset = offset
    decoder.top_down = top
    decoder.add_alpha_channel = alpha
    decoder.bit_count = bits
    let palette: Vec<[u8; 3]> = []
    for i in 0u64..256u64 { palette.push([i.to_u8(), ((i * 7 + 3) % 256).to_u8(), (255 - i).to_u8()]) }
    decoder.palette = .Some(palette)
    decoder.bitfields = .Some(masks(m, bits))
    decoder.spec_strictness = if strict { SpecCompliance.Strict } else { SpecCompliance.Lenient }
    decoder.state = DecoderState.ReadingRowData { rows_decoded: start }
    let size: u64 = width.to_u64() * height.to_u64() * codecs__bmp__decoder__BmpDecoder_R__num_channels<Tape>(decoder)
    let out: Vec<u8> = std.Vec<u8> { items: std.buf.filled<u8>(size, 9u8) }
    let text: str = ""
    for turn in 0u64..2u64 {
        let result: std.Result<(), BaError0> = if kind == 0 {
            try codecs__bmp__decoder__BmpDecoder_R__read_palettized_pixel_data<Tape>(mut decoder, mut out[..])
        } else if kind == 1 {
            let other: Option<Bitfields> = if own { .None } else { .Some(masks(m, bits)) }
            try codecs__bmp__decoder__BmpDecoder_R__read_16_bit_pixel_data<Tape>(mut decoder, mut out[..], other)
        } else if kind == 2 {
            try codecs__bmp__decoder__BmpDecoder_R__read_32_bit_pixel_data<Tape>(mut decoder, mut out[..])
        } else {
            let layout: FormatFullBytes = if format == 0 { .RGB24 } else if format == 1 { .RGB32 } else if format == 2 { .RGBA32 } else { .Format888 }
            try codecs__bmp__decoder__BmpDecoder_R__read_full_byte_pixel_data<Tape>(mut decoder, mut out[..], layout)
        }
        text.push(outcome(result))
        text.push("|${codecs__bmp__decoder__RowsDecoded_rows(codecs__bmp__decoder__BmpDecoder_R__rows_decoded<Tape>(decoder))}|${decoder.reader.at}|")
        text.push(decoder.reader.log)
        text.push("|")
        for value in out { text.push("${value},") }
        text.push(";")
    }
    text
}
'''


RLE_PREAMBLE = r'''namespace baport
priv struct Chunks { data: Vec<u8>, at: u64, step: u64, fills: u64, fault: u64, log: str }
impl BaTrait_std_io_BufRead for Chunks {
    fn consume(mut arg0: Chunks, move arg1: u64) -> () { arg0.log.push("c${arg1},")
        arg0.at += arg1 }
    fn fill_buf(mut arg0: Chunks) -> std.Result<[u8], BaIoError> {
        arg0.fills += 1
        arg0.log.push("f,")
        if arg0.fills == arg0.fault { return .Err(BaIoError { kind: .TimedOut, message: "fault" }) }
        let end: u64 = if arg0.at + arg0.step < arg0.data.len() { arg0.at + arg0.step } else { arg0.data.len() }
        .Ok(arg0.data[arg0.at..end])
    }
}
fn drive(step: u64, fault: u64, sizes: [u64], data: [u8]) -> str {
    let reader = RleReaderView<Chunks> {
        reader: Chunks { data: data.to_vec(), at: 0, step: step, fills: 0, fault: fault, log: "" }, bytes_read: 0
    }
    let text: str = ""
    for size in sizes {
        let out: [u8; 8] = [9, 9, 9, 9, 9, 9, 9, 9]
        let result: std.Result<(), BaError3> = if size == 0 {
            match (try codecs__bmp__decoder__RleReader__a__R__read_byte<Chunks>(mut reader)) {
                .Ok(value) => { out[0] = value
                    .Ok(()) },
                .Err(e) => .Err(e)
            }
        } else { try codecs__bmp__decoder__RleReader__a__R__read_exact<Chunks>(mut reader, mut out[..size]) }
        text.push(match result {
            .Ok(_) => "ok",
            .Err(e) => match e.value.kind { .TimedOut => "fault", .UnexpectedEof => "UnexpectedEof:${e.value.message}", _ => "other" }
        })
        text.push("|${codecs__bmp__decoder__RleReader__a__R__bytes_read<Chunks>(reader)}|")
        for value in out { text.push("${value},") }
        text.push(";")
    }
    text.push(reader.reader.log)
    text
}
'''


def oracle(root, entry="emit"):
    crate = root / "image"
    shutil.copytree(IMAGE, crate, ignore=shutil.ignore_patterns("target", ".git"))
    with (crate / "src/codecs/bmp/decoder.rs").open("a") as decoder:
        decoder.write(ORACLE)
    with (crate / "src/codecs/bmp/mod.rs").open("a") as module:
        module.write("#[allow(missing_docs)]\npub use self::decoder::ba_oracle;\n")
    app = root / "oracle"
    (app / "src").mkdir(parents=True)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "oracle"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
        '[dependencies]\nimage = { path = "../image", default-features = false, features = ["bmp"] }\n'
    )
    (app / "src/main.rs").write_text("fn main() { image::codecs::bmp::ba_oracle::" + entry + "(); }\n")
    shutil.copy(IMAGE / "Cargo.lock", app / "Cargo.lock")
    run = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
        cwd=app, capture_output=True, text=True,
    )
    assert run.returncode == 0, run.stderr[-3000:]
    return run.stdout.split("cases\n", 1)[1].splitlines()


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class BmpRowReaders(unittest.TestCase):
    def test_rows_errors_and_resumption_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual(len(rows), 280)
            outcomes = {part.split("|")[0] for row in rows for part in row.split("=")[1].split(";")[:-1]}
            self.assertEqual(outcomes, {"ok", "eof", "fault"})
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in READERS:
                self.assertIsNone(todos["codecs__bmp__decoder__BmpDecoder_R__" + name], name)
            tests = [PREAMBLE]
            for index, row in enumerate(rows):
                inputs, expected = row.split("=")
                words, data = re.match(r"(.*?) \[(.*)\]$", inputs).groups()
                words = words.split()
                call = ", ".join(words[:13])
                tests.append(
                    f'test "bmp rows {index}" {{\n    let data: Vec<u8> = [{data}]\n'
                    f'    provide {{ Reserve }} {{\n        let text = drive({call}, [{", ".join(words[13:])}], data)\n'
                    f'        assert text == "{expected}"\n    }}\n}}'
                )
            (port / "bmp_rows_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            run = subprocess.run(
                ["blood", "test", "bmp_rows_test.blood", "--engine", "native", "--db", root / "native-db"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[-4000:])
            self.assertIn("executed=280 passed=280 failed=0 skipped=0 refused=0", output)

    def test_rle_reader_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root, "emit_rle")
            self.assertEqual(len(rows), 120)
            for outcome in ("ok|", "fault|", "UnexpectedEof:unexpected end of RLE data|"):
                self.assertTrue(any(outcome in row for row in rows), outcome)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True)
            tests = [RLE_PREAMBLE]
            for index, row in enumerate(rows):
                inputs, expected = row.split("=")
                step, fault, sizes, data = re.match(r"(\d+) (\d+) (\[.*?\]) (\[.*\])$", inputs).groups()
                tests.append(
                    f'test "rle reader {index}" {{\n    let sizes: Vec<u64> = {sizes}\n    let data: Vec<u8> = {data}\n'
                    f'    let text = drive({step}, {fault}, sizes, data)\n    assert text == "{expected}"\n}}'
                )
            (port / "rle_reader_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            run = subprocess.run(
                ["blood", "test", "rle_reader_test.blood", "--engine", "native", "--db", root / "native-db"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=120 passed=120 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
