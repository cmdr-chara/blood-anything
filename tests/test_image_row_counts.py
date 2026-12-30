"""Compare row construction, traversal and counts against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


GRAY_PIXEL = """
// One grayscale channel per pixel lets the generic Pixel implementation
// borrow the exact input range without allocating converted elements.
impl BaTrait_traits_Pixel<u8> for u8 {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn HAS_ALPHA() -> bool { false }
    fn alpha(arg0: u8) -> u8 { 255u8 }
    fn apply(mut arg0: u8, arg1: (u8) -> u8) -> () { arg0 = arg1(arg0) }
    fn apply2(mut arg0: u8, arg1: u8, arg2: (u8, u8) -> u8) -> () { arg0 = arg2(arg0, arg1) }
    fn apply_with_alpha(mut arg0: u8, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0 = arg1(arg0) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: u8, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0 = arg1(arg0) }
    fn broadcast(move arg0: u8) -> u8 { arg0 }
    fn channels(arg0: u8) -> [u8] { assert false }
    fn from_slice(arg0: [u8]) -> u8 { arg0[0] }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: u8, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> u8 { arg1(arg0) }
    fn pixels_from_channels(arg0: [u8]) -> [u8] { arg0 }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }
    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(arg0: u8) -> LumaA<u8> { LumaA<u8> { field0: [arg0,255u8] } }
}
"""


ORACLE = r"""
use image::{GrayImage, ImageBuffer, Luma, LumaA, Rgb, Rgba};
use image::metadata::CicpTransferCharacteristics;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};

fn main() {
    macro_rules! format_buffer {
        ($pixel:ident, $channel:ty) => {{
            let mut img = ImageBuffer::<$pixel<$channel>, _>::from_raw(
                2, 1, vec![7 as $channel; 9],
            ).unwrap();
            let before = format!("{img:?}");
            img.set_transfer_function(CicpTransferCharacteristics::Bt709);
            println!("format {} {} {}|{before}|{img:?}", stringify!($pixel), stringify!($channel),
                     std::any::type_name::<$pixel<$channel>>());
        }};
    }
    macro_rules! format_pixels {
        ($channel:ty) => {{
            format_buffer!(Luma, $channel);
            format_buffer!(LumaA, $channel);
            format_buffer!(Rgb, $channel);
            format_buffer!(Rgba, $channel);
        }};
    }
    format_pixels!(u8);
    format_pixels!(u16);
    format_pixels!(f32);
    macro_rules! pixel_case {
        ($pixel:ident, $channel:ty, $channels:expr) => {{
            let data = (1..=6 * $channels + 1).map(|v| v as $channel).collect::<Vec<_>>();
            let image = ImageBuffer::<$pixel<$channel>, _>::from_raw(3, 2, data).unwrap();
            let mut rows = image.rows();
            print!("{} {} {}", stringify!($pixel), stringify!($channel), rows.len());
            let first = rows.next().unwrap();
            let last = rows.next_back().unwrap();
            assert!(rows.next().is_none() && rows.next_back().is_none());
            for pixel in first.iter().chain(last) {
                for value in pixel.0 { print!(" {value}"); }
            }
            println!();
        }};
    }
    pixel_case!(LumaA, u8, 2);
    pixel_case!(LumaA, u16, 2);
    pixel_case!(Rgba, u8, 4);
    pixel_case!(Rgba, u16, 4);
    for (width, height) in [(0, 3), (3, 0), (1, 1), (2, 4), (5, 3)] {
        let image = GrayImage::new(width, height);
        let mut rows = image.rows();
        let mut numbered = image.enumerate_rows();
        let mut a = image.clone();
        let mut b = image.clone();
        let mut writable = a.rows_mut();
        let mut indexed = b.enumerate_rows_mut();
        for step in 0..=height + 1 {
            let (low, high) = rows.size_hint();
            let (first, last) = numbered.size_hint();
            assert_eq!(writable.len(), rows.len());
            assert_eq!(writable.size_hint(), (low, high));
            assert_eq!(indexed.len(), numbered.len());
            assert_eq!(indexed.size_hint(), (first, last));
            print!("{width} {height} {step} {} {low} {} {} {first} {}",
                     rows.len(), high.unwrap(), numbered.len(), last.unwrap());
            if step % 2 == 0 {
                rows.next();
            } else {
                rows.next_back();
            }
            numbered.next();
            let next = if step % 2 == 0 { writable.next() } else { writable.next_back() };
            if let Some(row) = next {
                assert_eq!(row.len(), width as usize);
                row[0].0[0] = step as u8 + 1;
            }
            println!(" {}", writable.len());
            indexed.next();
        }
        println!("buffer {:?}", a.into_raw());
    }
    for (width, height) in [(0, 3), (3, 0), (1, 1), (1, 4), (3, 2), (5, 3)] {
        macro_rules! parallel {
            ($pixel:ident, $ty:ty, $channels:expr) => {{
                let size = (width * height) as usize * $channels;
                let mut img = ImageBuffer::<$pixel<$ty>, _>::from_raw(
                    width, height, vec![7; size + $channels],
                ).unwrap();
                let shared = format!("{:?}", img.par_enumerate_pixels());
                let cursor = img.par_enumerate_pixels_mut();
                let exclusive = format!("{cursor:?}");
                let len = cursor.len();
                let hint = cursor.opt_len().unwrap();
                assert_eq!(len, cursor.len());
                cursor.for_each(|(x, y, pixel)| pixel.0[0] = (x + y + 11) as $ty);
                let after = format!("{:?}", img.par_enumerate_pixels());
                println!("parallel {} {} {width} {height} {len} {hint} {:?}|{shared}|{exclusive}|{after}",
                         stringify!($pixel), stringify!($ty), img.into_raw());
            }};
        }
        parallel!(LumaA, u8, 2);
        parallel!(Rgba, u16, 4);
        let image = GrayImage::from_fn(width, height, |x, y| image::Luma([(y * width + x + 7) as u8]));
        let mut numbered = image.enumerate_rows();
        let mut copy = image.clone();
        let mut writable = copy.enumerate_rows_mut();
        print!("{width} {height}");
        for _ in 0..height + 2 {
            print!("|{} ", numbered.len());
            assert_eq!(writable.len(), numbered.len());
            if let Some((row, pixels)) = numbered.next() {
                let (index, mut targets) = writable.next().unwrap();
                assert_eq!(index, row);
                print!("{row}");
                for (x, y, pixel) in pixels {
                    let (column, line, target) = targets.next().unwrap();
                    assert_eq!((column, line, &*target), (x, y, pixel));
                    target.0[0] += 17;
                    print!(" {x} {y} {}", pixel.0[0]);
                }
                assert!(targets.next().is_none());
            } else {
                assert!(writable.next().is_none());
                print!("-1");
            }
        }
        println!();
        println!("numbered {:?}", copy.into_raw());
        let mut pixels = image.enumerate_pixels();
        let mut other = image.clone();
        let mut mutable = other.enumerate_pixels_mut();
        print!("{width} {height}");
        for _ in 0..width * height + 2 {
            let mut copy = pixels.clone();
            print!("|{copy:?}|{mutable:?}|");
            let cloned = copy.next();
            let (low, high) = pixels.size_hint();
            assert_eq!(mutable.len(), pixels.len());
            assert_eq!(mutable.size_hint(), (low, high));
            print!(" {} {low} {}", pixels.len(), high.unwrap());
            let original = pixels.next();
            assert_eq!(cloned, original);
            let writable = mutable.next();
            assert_eq!(writable.as_ref().map(|(x,y,p)| (*x,*y,&**p)), original);
            match writable {
                Some((x, y, p)) => {
                    print!(" {x} {y} {}", p.0[0]);
                    p.0[0] += 31;
                }
                None => print!(" -1 -1 -1"),
            }
        }
        println!();
        println!("painted {:?}", other.into_raw());
    }
}
"""


BMP_ORACLE = r"""
fn main() {
    for bits in [8, 4, 2, 1] {
        let palette = [[13u8, 21, 34], [55, 89, 144]];
        for pixels in [1usize, 2, 5] {
            let indices = match (bits, pixels) {
                (_, 1) => vec![0u8],
                (8, _) => vec![1, 0, 1, 0],
                (4, _) => vec![0x10, 0x10],
                (2, _) => vec![0x44],
                _ => vec![0xaa],
            };
            let n = if pixels == 1 { 1 } else { 4 };
            let mut data = vec![99u8; 3 * pixels];
            println!("test \"owned bmp {bits} bits {pixels} slots\" {{");
            println!("    let palette = [[13u8, 21u8, 34u8], [55u8, 89u8, 144u8]]");
            println!("    let owner: Vec<u8> = [{}]\n    let c = baCursor(mut owner[..], 3u64)",
                     vec!["99u8"; data.len()].join(", "));
            let mut c = data.chunks_exact_mut(3);
            let input = indices.iter().map(|i| format!("{i}u8")).collect::<Vec<_>>().join(", ");
            let call = format!("set_{bits}bit_pixel_run(mut c, palette[..], [{input}]");
            if bits == 1 {
                set_1bit_pixel_run(&mut c, &palette, indices.iter());
                println!("    {call})");
            } else {
                let ok = match bits {
                    8 => set_8bit_pixel_run(&mut c, &palette, indices.iter(), n),
                    4 => set_4bit_pixel_run(&mut c, &palette, indices.iter(), n),
                    _ => set_2bit_pixel_run(&mut c, &palette, indices.iter(), n),
                };
                println!("    assert {call}, {n}u64) == {ok}");
            }
            println!("    assert c.front == {}u64", pixels - c.len());
            for (i, value) in data.iter().enumerate() {
                println!("    assert c.data[{i}] == {value}u8");
            }
            println!("}}");
        }
    }
}
"""


def bmp_cases(root):
    # Compile the four private functions verbatim from the pinned decoder.
    source = (IMAGE / "src/codecs/bmp/decoder.rs").read_text()
    first = source.index("fn set_8bit_pixel_run")
    last = source.index("\n}", source.index("fn set_1bit_pixel_run")) + 2
    rust = "use std::slice::ChunksExactMut;\n" + source[first:last] + "\n" + BMP_ORACLE
    (root / "bmp.rs").write_text(rust)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "bmp.rs"],
                   cwd=root, check=True)
    return subprocess.check_output([root / "bmp"], text=True)


def format_case(line):
    header, before, after = line.split("|")
    _, pixel, channel, rust_name = header.split()
    item = f"{pixel}<{channel}>"
    debug = "images__buffer__ImageBuffer_P__Container__fmt_debug"
    generic = f"{debug}<{item}, Vec<{channel}>>"
    concrete = f"{debug}__color__{pixel}_{channel}__std__vec__Vec_{channel}_"
    data = ", ".join(["7.0f32" if channel == "f32" else f"7{channel}"] * 9)
    return f"""
impl BaRustTypeName for {item} {{
    fn rust_type_name() -> str {{ {json.dumps(rust_name)} }}
}}
test "borrowed buffer Debug {item}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<{item}, Vec<{channel}>> {{
        width: 2, height: 1, color: rgb, _phantom: (), data: [{data}]
    }}
    assert {generic}(img) == {json.dumps(before)}
    assert {concrete}(img) == {json.dumps(before)}
    images__buffer__ImageBuffer_P__Container__set_transfer_function<{item}, Vec<{channel}>>(mut img, .Bt709)
    assert {generic}(img) == {json.dumps(after)}
    assert {concrete}(img) == {json.dumps(after)}
}}
"""


def constructor_case(line):
    pixel, channel, length, *expected = line.split()
    item = f"{pixel}<{channel}>"
    channels = len(expected) // 6
    data = []
    for index in range(6):
        values = ", ".join(f"{index * channels + offset + 1}{channel}" for offset in range(channels))
        data.append(f"{item} {{ field0: [{values}] }}")
    snapshot = f"images__buffer__ImageBuffer_P__Container__rows__color__{pixel}_{channel}__std__vec__Vec_{channel}_"
    checks = [
        f"    assert {'first' if i < 3 * channels else 'last'}[{i // channels % 3}]"
        f".field0[{i % channels}] == {value}{channel}"
        for i, value in enumerate(expected)
    ]
    cases = [f"""
test "owned rows {item}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<{item}, Vec<{channel}>> {{
        width: 3, height: 2, color: rgb, _phantom: (), data: {list(range(1, 6 * channels + 2))}
    }}
    let owned = {snapshot}(img)
    assert owned.data.len() == 6
    assert owned.width == 3 && owned.front == 0 && owned.back == 0
    let rows = images__buffer__Rows__a__P__with_image<{item}>(owned.data[..], owned.width.to_u32(), 2u32)
    assert images__buffer__Rows__a__P__len<{item}>(rows) == {length}u64
    let first = images__buffer__Rows__a__P__next<{item}>(mut rows) ?? owned.data[..0]
{chr(10).join(checks[:3 * channels])}
    let last = images__buffer__Rows__a__P__next_back<{item}>(mut rows) ?? owned.data[..0]
{chr(10).join(checks[3 * channels:])}
}}
"""]
    for suffix in (f"<{item}>", f"__color__{pixel}_{channel}_"):
        cases.append(f"""
test "construct rows {suffix}" {{
    let data = [{', '.join(data)}]
    let rows = images__buffer__Rows__a__P__with_image{suffix}(data, 3u32, 2u32)
    assert images__buffer__Rows__a__P__len<{item}>(rows) == {length}u64
    assert rows.pixels.chunk_size == 3u64
    assert rows.pixels.rem.len() == 0u64
    assert rows.pixels.v.len() == 6u64
    let first = images__buffer__Rows__a__P__next{suffix}(mut rows) ?? data[..0]
    assert first.len() == 3u64
{chr(10).join(checks[:3 * channels])}
    assert images__buffer__Rows__a__P__len<{item}>(rows) == 1u64
    let last = images__buffer__Rows__a__P__next_back<{item}>(mut rows) ?? data[..0]
    assert last.len() == 3u64
{chr(10).join(checks[3 * channels:])}
    assert images__buffer__Rows__a__P__len<{item}>(rows) == 0u64
    assert (images__buffer__Rows__a__P__next{suffix}(mut rows) ?? data[..1]).len() == 1u64
    assert (images__buffer__Rows__a__P__next_back<{item}>(mut rows) ?? data[..1]).len() == 1u64
}}
""")
    return "".join(cases)


def row_case(line, expected):
    width, height, step, length, low, high, count, first, last, remaining = map(int, line.split())
    pixels = width * height
    visits = []
    for index in range(step + 1):
        method = "next" if index % 2 == 0 else "next_back"
        call = f"images__buffer__RowsMut__a__P__{method}<Luma<u8>>(mut writable)"
        if index < height and width:
            visits.append(f"""
    match {call} {{
        .Some(row) => {{
            assert row.1.1 - row.1.0 == {width}u64
            row.0[row.1.0].field0[0] = {index + 1}u8
        }},
        .None => {{ assert false }},
    }}""")
        else:
            visits.append(f"    assert match {call} {{ .Some(_) => false, .None => true }}")
    last_visit = visits.pop()
    checks = [
        f"    assert backing[{index}].field0[0] == {value}u8"
        for index, value in enumerate(expected) if remaining == 0
    ]
    advances = []
    for index in range(step):
        method = "next" if index % 2 == 0 else "next_back"
        size = width if index < height else 0
        advances.append(
            f"    assert (images__buffer__Rows__a__P__{method}<Luma<u8>>(mut rows)"
            f" ?? data[..0]).len() == {size}u64"
        )
    return f"""
test "remaining rows {width} by {height} after {step}" {{
    let data = [Luma<u8> {{ field0: [0u8] }}; {max(1, pixels)}]
    let backing = data[..{pixels}].to_vec()
    let writable = images__buffer__RowsMut__a__P__with_image<Luma<u8>>(
        mut backing[..], {width}u32, {height}u32
    )
    assert writable.pixels.width == {max(1, width)}u64
    let storage = data[..{pixels}].to_vec()
    let owned = images__buffer__RowsMut__a__P__with_image<Luma<u8>>(
        mut storage[..], {width}u32, {height}u32
    )
{chr(10).join(visits).replace("mut writable", "mut owned")}
    assert images__buffer__RowsMut__a__P__len<Luma<u8>>(owned) == {length}u64
{last_visit.replace("mut writable", "mut owned")}
    assert images__buffer__RowsMut__a__P__len<Luma<u8>>(owned) == {remaining}u64
{chr(10).join(checks).replace("backing[", "owned.pixels.data[")}
{chr(10).join(visits)}
    assert images__buffer__RowsMut__a__P__len<Luma<u8>>(writable) == {length}u64
    assert images__buffer__RowsMut__a__P__size_hint<Luma<u8>>(writable) == ({low}u64, Option<u64>.Some({high}u64))
    let indexed = EnumerateRowsMut<Luma<u8>> {{ rows: writable.clone(), y: {step}, width: {width} }}
    assert images__buffer__EnumerateRowsMut__a__P__len<Luma<u8>>(indexed) == {count}u64
    assert images__buffer__EnumerateRowsMut__a__P__size_hint<Luma<u8>>(indexed) == ({first}u64, Option<u64>.Some({last}u64))
{last_visit}
    assert images__buffer__RowsMut__a__P__len<Luma<u8>>(writable) == {remaining}u64
{chr(10).join(checks)}
    let rows = images__buffer__Rows__a__P__with_image<Luma<u8>>(
        data[..{pixels}], {width}u32, {height}u32
    )
{chr(10).join(advances)}
    assert rows.pixels.chunk_size == {max(1, width)}u64
    assert images__buffer__Rows__a__P__len<Luma<u8>>(rows) == {length}u64
    assert images__buffer__Rows__a__P__size_hint<Luma<u8>>(rows) == ({low}u64, Option<u64>.Some({high}u64))
    let numbered = EnumerateRows<Luma<u8>> {{ rows: rows, y: {step}u32, width: {width}u32 }}
    assert images__buffer__EnumerateRows__a__P__len<Luma<u8>>(numbered) == {count}u64
    assert images__buffer__EnumerateRows__a__P__size_hint<Luma<u8>>(numbered) == ({first}u64, Option<u64>.Some({last}u64))
}}
"""


def numbered_case(line, painted):
    dimensions, *states = line.split("|")
    width, height = map(int, dimensions.split())
    assert len(states) == height + 2
    data = ", ".join(f"Luma<u8> {{ field0: [{i + 7}u8] }}" for i in range(max(1, width * height)))
    prefix = "images__buffer__EnumerateRows__a__P"
    pixel = "images__buffer__EnumeratePixels__a__P__next<Luma<u8>>"
    mutable = "images__buffer__EnumerateRowsMut__a__P"
    next_pixel = "images__buffer__EnumeratePixelsMut__a__P__next<Luma<u8>>(mut targets)"
    checks = []
    gray = []
    for index, state in enumerate(states):
        count, row, *values = map(int, state.split())
        checks.extend([
            f"    assert {prefix}__len<Luma<u8>>(it) == {count}u64",
            f"    let item{index} = {prefix}__next<Luma<u8>>(mut it)",
            f"    assert it.y == {index + 1}u32",
            f"    assert {mutable}__len<Luma<u8>>(write) == {count}u64",
        ])
        call = f"{mutable}__next<Luma<u8>>(mut write)"
        if row == -1:
            checks.append(f"    assert match move item{index} {{ .None => true, .Some(_) => false }}")
            checks.append(f"    assert match {call} {{ .None => true, .Some(_) => false }}")
            checks.append(f"    assert write.y == {index + 1}u32")
            continue
        assert len(values) == 3 * width
        checks.extend([
            f"    match move item{index} {{ .None => {{ assert false }}, .Some(pair) => {{",
            f"        assert pair.0 == {row}u32",
            "        let pixels = move pair.1",
        ])
        for offset in range(0, len(values), 3):
            x, y, value = values[offset:offset + 3]
            gray.append(value)
            checks.append(
                f"        assert match {pixel}(mut pixels) {{ .None => false, .Some(p) => "
                f"p.0 == {x}u32 && p.1 == {y}u32 && p.2.field0[0] == {value}u8 }}"
            )
        checks.extend([
            f"        assert match {pixel}(mut pixels) {{ .None => true, .Some(_) => false }}",
            "    } }",
            f"    match {call} {{ .None => {{ assert false }}, .Some((line, targets)) => {{",
            f"        assert line == {row}u32",
        ])
        for offset in range(0, len(values), 3):
            x, y, value = values[offset:offset + 3]
            checks.extend([
                f"        match {next_pixel} {{ .None => {{ assert false }}, .Some((x, y, p)) => {{",
                f"            assert x == {x}u32 && y == {y}u32 && p.0[p.1].field0[0] == {value}u8",
                "            p.0[p.1].field0[0] += 17u8",
                "        } }",
            ])
        checks.extend([
            f"        assert match {next_pixel} {{ .None => true, .Some(_) => false }}",
            "    } }",
            f"    assert write.y == {index + 1}u32",
        ])
    assert len(painted) == width * height
    checks.extend(f"    assert raw[{i}].field0[0] == {v}u8" for i, v in enumerate(painted))
    return f"""
test "numbered rows {width} by {height}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<u8, Vec<u8>> {{
        width: {width}, height: {height}, color: rgb, _phantom: (),
        data: {list(range(7, 7 + width * height))}
    }}
    let owned = images__buffer__ImageBuffer_P__Container__rows<u8, u8, Vec<u8>>(img)
    assert owned.width == {max(1, width)} && owned.front == 0 && owned.back == 0
    let expected: Vec<u8> = {gray}
    assert owned.data == expected
    let shared = images__buffer__ImageBuffer_P__Container__enumerate_rows<u8, u8, Vec<u8>>(img)
    assert shared.width == {width} && shared.y == 0
    assert shared.rows.width == owned.width
    assert shared.rows.front == 0 && shared.rows.back == 0
    assert shared.rows.data == expected
    let indexed = images__buffer__ImageBuffer_P__Container__par_enumerate_pixels<u8, u8, Vec<u8>>(img)
    assert indexed.width == {width} && indexed.pixels == expected
    let cursor = EnumeratePixelsPar<u8> {{
        pixels: Ext_rayon__slice__Iter<u8> {{ slice: indexed.pixels[..] }},
        width: indexed.width
    }}
    assert images__buffer_par__EnumeratePixelsPar__a__P__len<u8>(cursor) == {width * height}u64
    assert images__buffer_par__EnumeratePixelsPar__a__P__opt_len<u8>(cursor) == Option<u64>.Some({width * height}u64)
    let raw: Vec<Luma<u8>> = [{data}]
    let pending = images__buffer__RowsMut__a__P__with_image<Luma<u8>>(
        mut raw[..{width * height}], {width}u32, {height}u32
    )
    let write = EnumerateRowsMut<Luma<u8>> {{ rows: move pending, y: 0u32, width: {width}u32 }}
    let data = [{data}]
    let rows = images__buffer__Rows__a__P__with_image<Luma<u8>>(
        data[..{width * height}], {width}u32, {height}u32
    )
    let it = EnumerateRows<Luma<u8>> {{ rows: rows, y: 0u32, width: {width}u32 }}
{chr(10).join(checks)}
}}
"""


def parallel_case(line):
    line, shared, exclusive, after = line.split("|")
    _, pixel, ty, width, height, size, hint, result = line.split(" ", 7)
    channels = {"LumaA": 2, "Rgba": 4}[pixel]
    item = f"{pixel}<{ty}>"
    call = "images__buffer_par__EnumeratePixelsMutPar__a__P__"
    debug = "images__buffer_par__EnumeratePixelsPar_____P__fmt_debug"
    read = f"""EnumeratePixelsPar<{item}> {{
        pixels: Ext_rayon__slice__Iter<{item}> {{ slice: raw[0u64..{size}u64] }},
        width: {width}u32
    }}"""
    return f"""
test "parallel {item} {width} x {height}" {{
    let raw = Vec.filled<{item}>({int(size) + 1}u64, {item} {{ field0: [{', '.join(['7' + ty] * channels)}] }})
    assert {debug}<{item}>({read}) == "{shared}"
    let cursor = parallel_pixels<{item}>(mut raw[0u64..{size}u64], {width}u32)
    assert {debug.replace('PixelsPar', 'PixelsMutPar')}<{item}>(cursor) == "{exclusive}"
    assert {call}len<{item}>(cursor) == {size}u64
    let count = {call}opt_len<{item}>(cursor)
    match count {{ .Some(v) => {{ assert v == {hint}u64 }}, .None => {{ assert false }} }}
    assert {call}len<{item}>(cursor) == {size}u64
    let w = cursor.width.to_u64()
    for i in 0u64..{size}u64 {{
        cursor.pixels.slice[i].field0[0] = (i % w + i / w + 11u64).to_{ty}()
    }}
    assert {debug}<{item}>({read}) == "{after}"
    let expected: Vec<{ty}> = {result}
    for k in 0u64..expected.len() {{
        assert raw[k / {channels}u64].field0[k % {channels}u64] == expected[k]
    }}
}}"""


def pixel_case(line, painted):
    dimensions, *states = line.split("|")
    width, height = map(int, dimensions.split())
    assert len(states) == 3 * (width * height + 2)
    data = ", ".join(f"Luma<u8> {{ field0: [{i + 7}u8] }}" for i in range(width * height))
    prefix = "images__buffer__EnumeratePixels__a__P"
    checks = []
    for index in range(0, len(states), 3):
        debug, mutable_debug, values = states[index:index + 3]
        length, low, high, x, y, value = map(int, values.split())
        checks.extend([
            f"    assert images__buffer__EnumeratePixelsMut__a__P__len<Luma<u8>>(write) == {length}u64",
            f"    assert images__buffer__EnumeratePixelsMut__a__P__size_hint<Luma<u8>>(write) == "
            f"({low}u64, Option<u64>.Some({high}u64))",
            f'    assert images__buffer__EnumeratePixelsMut_____P__fmt_debug<Luma<u8>>(write) == "{mutable_debug}"',
            f"    let copy{index} = images__buffer__EnumeratePixels_____P__clone<Luma<u8>>(it)",
            f'    assert images__buffer__EnumeratePixels_____P__fmt_debug<Luma<u8>>(copy{index}) == "{debug}"',
            f"    let cloned{index} = {prefix}__next<Luma<u8>>(mut copy{index})",
            f'    assert images__buffer__EnumeratePixels_____P__fmt_debug<Luma<u8>>(it) == "{debug}"',
            f"    assert {prefix}__len<Luma<u8>>(it) == {length}u64",
            f"    assert {prefix}__size_hint<Luma<u8>>(it) == ({low}u64, Option<u64>.Some({high}u64))",
            f"    let item{index} = {prefix}__next<Luma<u8>>(mut it)",
        ])
        call = "images__buffer__EnumeratePixelsMut__a__P__next<Luma<u8>>(mut write)"
        if value < 0:
            checks.append(f"    assert match {call} {{ .None => true, .Some(_) => false }}")
        else:
            checks.extend([
                f"    match {call} {{ .None => {{ assert false }}, .Some((x, y, p)) => {{",
                f"        assert x == {x}u32 && y == {y}u32",
                f"        assert p.1 < p.0.len() && p.0[p.1].field0[0] == {value}u8",
                "        p.0[p.1].field0[0] += 31u8",
                "    } }",
            ])
        for item in (f"cloned{index}", f"item{index}"):
            if value < 0:
                checks.append(f"    assert match {item} {{ .None => true, .Some(_) => false }}")
            else:
                checks.append(
                    f"    assert match {item} {{ .None => false, .Some(p) => "
                    f"p.0 == {x}u32 && p.1 == {y}u32 && p.2.field0[0] == {value}u8 }}"
                )
    assert len(painted) == width * height
    checks.extend(f"    assert raw[{i}].field0[0] == {v}u8" for i, v in enumerate(painted))
    return f"""
test "enumerate pixels {width} by {height}" {{
    let data: Vec<Luma<u8>> = [{data}]
    let raw: Vec<Luma<u8>> = [{data}]
    let write = writable_pixels<Luma<u8>>(mut raw[..], {width}u32)
    let it = EnumeratePixels<Luma<u8>> {{
        pixels: (move data, (0u64, {width * height}u64)), x: 0u32, y: 0u32, width: {width}u32
    }}
{chr(10).join(checks)}
}}
"""


SHARED_CHUNKS = r"""
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Pair(pub [u8; 2]);
pub struct Store(pub Vec<u8>);
pub struct Groups<'a, T> { pub chunks: std::slice::ChunksExact<'a, T> }
pub struct Both<'a, T> { pub first: Groups<'a, T>, pub second: Groups<'a, T> }

fn pack(bytes: &[u8]) -> &[Pair] {
    let n = bytes.len() / 2;
    unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const Pair, n) }
}
fn split<T>(items: &[T], width: usize) -> Groups<'_, T> {
    assert!(width > 0);
    Groups { chunks: items.chunks_exact(width) }
}
fn suffix<T>(items: &[T], width: usize) -> Groups<'_, T> {
    Groups { chunks: items[1..].chunks_exact(width) }
}
fn width(trace: &mut u32, size: usize) -> usize {
    *trace = *trace * 10 + 2;
    size
}
impl Store {
    pub fn pairs(&self, trace: &mut u32) -> &[Pair] {
        *trace = *trace * 10 + 1;
        pack(&self.0)
    }
    pub fn groups(&self, trace: &mut u32, size: usize) -> Groups<'_, Pair> {
        split(self.pairs(trace), width(trace, size))
    }
    pub fn offset(&self, trace: &mut u32) -> Groups<'_, Pair> {
        suffix(self.pairs(trace), 2)
    }
    pub fn extract(&self, trace: &mut u32) -> std::slice::ChunksExact<'_, Pair> {
        self.groups(trace, 2).chunks
    }
    pub fn two(&self, trace: &mut u32) -> Both<'_, Pair> {
        Both { first: self.groups(trace, 1), second: self.groups(trace, 2) }
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageRowCounts(unittest.TestCase):
    def test_snapshot_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "groups.rs"
            source.write_text(SHARED_CHUNKS)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["Store_groups"], items)
            self.assertTrue(items["Store_offset"])
            self.assertTrue(items["Store_extract"])
            self.assertTrue(items["Store_two"])
            source.write_text(SHARED_CHUNKS + r"""
fn main() {
    let store = Store(vec![3, 5, 7, 11, 13, 17, 19]);
    for size in [1, 2, 3, 4] {
        let mut trace = 0;
        let groups = store.groups(&mut trace, size);
        let items = groups.chunks;
        let count = items.len();
        let rest = items.remainder().len();
        println!("{size} {trace} {count} {rest}");
    }
}
""")
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", source], cwd=root, check=True)
            tests = ["namespace baport"]
            for line in subprocess.check_output([root / "groups"], text=True).splitlines():
                size, trace, count, rest = map(int, line.split())
                tests.append(f"""
test "order width {size}" {{
    let store = Store {{ field0: [3u8,5u8,7u8,11u8,13u8,17u8,19u8] }}
    let trace = 0u32
    let groups = Store_groups(store, mut trace, {size}u64)
    assert trace == {trace}u32
    assert groups.width == {size}u64
    assert groups.data.len() / groups.width == {count}u64
    assert groups.data.len() % groups.width == {rest}u64
    assert groups.data[2].field0 == [13u8,17u8]
}}""")
            fixture = port / "groups_test.blood"
            fixture.write_text(complete((port / "port.blood").read_text(), "\n".join(tests)))
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, env=env, check=True)
            result = subprocess.run(
                ["blood", "test", fixture.name, "--engine", "native", "--db", root / "test.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=4 passed=4 failed=0 skipped=0 refused=0", result.stdout)

    def test_remaining_rows(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f"""[package]
name = "image-row-counts"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false, features = ["rayon"] }}
rayon = "1.12"
""")
            lines = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            buffers = [json.loads(line.removeprefix("buffer ")) for line in lines if line.startswith("buffer ")]
            painted = [json.loads(line.removeprefix("painted ")) for line in lines if line.startswith("painted ")]
            self.assertEqual(len(painted), 6)
            numbered = [json.loads(line.removeprefix("numbered ")) for line in lines if line.startswith("numbered ")]
            self.assertEqual(len(numbered), 6)
            parallel = [line for line in lines if line.startswith("parallel ")]
            self.assertEqual(len(parallel), 12)
            formatted = [line for line in lines if line.startswith("format ")]
            self.assertEqual(len(formatted), 12)
            lines = [line for line in lines if not line.startswith(("buffer ", "painted ", "numbered ", "parallel ", "format "))]
            self.assertEqual(len(lines), 37)
            self.assertEqual(len(buffers), 5)
            writable_rows = []
            for line in lines[4:25]:
                if line.split()[2] == "0":
                    expected = buffers.pop(0)
                writable_rows.append(row_case(line, expected))
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            snapshots = [
                entry["todo"] for entry in report["instances"]
                if entry["rust"] == "images::buffer::ImageBuffer::<P, Container>::rows"
            ]
            self.assertEqual(snapshots, [None] * 4)
            methods = {entry["name"]: entry["todo"] for entry in report["functions"]}
            for name in ("drive", "drive_unindexed", "with_producer"):
                self.assertTrue(methods["images__buffer_par__EnumeratePixelsMutPar__a__P__" + name])
            fixture = port / "rows_test.blood"
            fixture.write_text(complete((port / "port.blood").read_text(), """namespace baport
""" + GRAY_PIXEL + """
fn baCursor(mut owner: [u8], width: u64) -> Ext_std__slice__ChunksExactMut<u8> from { owner } { Ext_std__slice__ChunksExactMut<u8> { data: owner, width: width, front: 0 } }
fn parallel_pixels<P>(mut raw: [P], width: u32) -> EnumeratePixelsMutPar<P> from { raw } {
    EnumeratePixelsMutPar<P> { pixels: Ext_rayon__slice__IterMut<P> { slice: raw }, width: width }
}
fn writable_pixels<P>(mut raw: [P], width: u32) -> EnumeratePixelsMut<P> from { raw } {
    EnumeratePixelsMut<P> { pixels: (raw, (0u64, raw.len())), width: width, x: 0, y: 0 }
}
impl BaTrait_std_marker_Copy for Luma<u8> {
    fn copy_value(value: Luma<u8>) -> Luma<u8> { value }
}
impl BaTrait_std_fmt_Debug for Luma<u8> {
    fn debug_text(value: Luma<u8>) -> str { color__Luma_T__fmt_debug<u8>(value) }
}
impl BaTrait_std_fmt_Debug for LumaA<u8> {
    fn debug_text(value: LumaA<u8>) -> str { color__LumaA_T__fmt_debug<u8>(value) }
}
impl BaTrait_std_fmt_Debug for Rgba<u16> {
    fn debug_text(value: Rgba<u16>) -> str { color__Rgba_T__fmt_debug<u16>(value) }
}
""" + bmp_cases(root)
                + "".join(map(format_case, formatted))
                + "".join(map(parallel_case, parallel))
                + "".join(map(constructor_case, lines[:4]))
                + "".join(writable_rows)
                + "".join(map(numbered_case, lines[25::2], numbered))
                + "".join(map(pixel_case, lines[26::2], painted))))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--json", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            result = json.loads(check.stdout)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", fixture.name, "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=81 executed=81 passed=81 failed=0 skipped=0 refused=0", output)
