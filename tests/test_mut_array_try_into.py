import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

PROBE = r'''
pub fn fill_generic<T>(x: &mut [T; 2], value: T) {
    x[0] = value;
}

pub fn convert_generic<T>(buf: &mut [T], offset: usize, value: T) {
    fill_generic((&mut buf[offset..]).try_into().unwrap(), value);
}

pub fn convert_u32(buf: &mut [u32], offset: usize, value: u32) {
    convert_generic(buf, offset, value)
}

pub fn fill_u8(x: &mut [u8; 2]) {
    x[0] = 7;
    x[1] = 8;
}

pub fn fixed_call(x: &mut [u8; 2]) {
    fill_u8(x)
}

pub fn forward_u8(x: &mut [u8; 2]) {
    fill_u8(x)
}

pub fn forwarded_conversion(buf: &mut [u8]) {
    forward_u8((&mut buf[..]).try_into().unwrap())
}

pub fn whole_u8(buf: &mut [u8]) {
    fill_u8((&mut buf[..]).try_into().unwrap());
}

pub fn short_u8(buf: &mut [u8]) {
    fill_u8((&mut buf[1..]).try_into().unwrap());
}

pub fn bounded_u8(buf: &mut [u8], start: usize, end: usize) {
    fill_u8((&mut buf[start..end]).try_into().unwrap());
}

pub fn copy_parts(x: &mut [u32; 2]) -> u32 {
    let [a, b] = *x;
    x[0] = 9;
    a * 10 + b
}

pub fn copy_conversion(buf: &mut [u32]) -> u32 {
    copy_parts((&mut buf[..]).try_into().unwrap())
}

pub fn overwrite_array(x: &mut [u8; 2], value: [u8; 2]) {
    *x = value;
}

pub fn overwrite_conversion(buf: &mut [u8]) {
    overwrite_array((&mut buf[..]).try_into().unwrap(), [7, 8]);
}

pub fn copy_probe(seed: u32) -> u32 {
    let mut buf = [seed % 17, 3];
    copy_conversion(&mut buf) * 100 + buf[0]
}

pub struct Owner {
    pub data: [u8; 2],
}

pub fn field_conversion(owner: &mut Owner) {
    fill_u8((&mut owner.data[..]).try_into().unwrap());
}

pub fn generic_probe(seed: u32) -> u32 {
    let mut buf = [1u32, 2];
    convert_generic(&mut buf, 0, seed % 23);
    buf[0] * 10 + buf[1]
}

pub fn offset_probe(seed: u32) -> u32 {
    let mut buf = [1u32, 2, 3];
    convert_generic(&mut buf, 1, seed % 23);
    buf[0] * 100 + buf[1] * 10 + buf[2]
}

pub fn bounded_probe(seed: u32) -> u32 {
    let mut buf = [0u8, 1, 2, 3];
    bounded_u8(&mut buf, (seed % 2) as usize, 2 + (seed % 2) as usize);
    buf[0] as u32 * 1000 + buf[1] as u32 * 100 + buf[2] as u32 * 10 + buf[3] as u32
}

pub fn fill2(x: &mut [u8; 2], value: u8) {
    x[0] = value;
    x[1] = value + 1;
}

pub fn effect_order(buf: &mut [u8], n: &mut u32, value: u8) {
    fill2(
        (&mut buf[{ *n = *n * 10 + 1; 1 }..{ *n = *n * 10 + 2; 3 }])
            .try_into()
            .unwrap(),
        { *n = *n * 10 + 3; value },
    );
}

pub fn effect_probe(seed: u32) -> u32 {
    let mut buf = [0u8; 3];
    let mut n = seed % 2;
    effect_order(&mut buf, &mut n, 7);
    n * 1000 + buf[1] as u32 * 100 + buf[2] as u32
}

pub fn take(x: &mut [[u32; 2]], n: &mut usize) -> u32 {
    let a = *(&mut x[{ *n += 1; *n - 1 }]);
    a[0] * 10 + a[1]
}

pub fn take_probe(seed: u32) -> u32 {
    let mut rows = [[1u32, 2], [3, 4], [5, 6]];
    let mut n = (seed % 2) as usize;
    take(&mut rows, &mut n) * 10 + n as u32
}
'''

SIGNED = r'''
fn fmt_u128(mut value: u128, buf: &mut [u8; 39]) -> usize {
    let mut offset = buf.len();
    if value == 0 {
        offset -= 1;
        buf[offset] = b'0';
        return offset;
    }
    while value != 0 {
        offset -= 1;
        buf[offset] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    offset
}

pub fn write_i128_reduced(value: i128, buf: &mut [u8; 40]) -> usize {
    let mut offset = 40 - 39;
    offset += fmt_u128(
        value.unsigned_abs(),
        (&mut buf[offset..]).try_into().unwrap(),
    );
    if value < 0 {
        offset -= 1;
        buf[offset] = b'-';
    }
    offset
}

fn signed_probe(value: i128, fill: u8) -> u64 {
    let mut buf = [fill; 40];
    let offset = write_i128_reduced(value, &mut buf);
    let mut hash = 0u64;
    let mut index = 0usize;
    while index < buf.len() {
        hash = hash.wrapping_mul(131).wrapping_add(buf[index] as u64);
        index += 1;
    }
    hash.wrapping_add((offset as u64) << 56)
}

pub fn min_probe() -> u64 { signed_probe(i128::MIN, b'!') }
pub fn negative_probe() -> u64 { signed_probe(-42, b'?') }
pub fn positive_probe() -> u64 { signed_probe(42, b'.') }
pub fn zero_probe() -> u64 { signed_probe(0, b'z') }
'''

FORWARD = r'''
pub fn set_generic<T>(x: &mut T, value: T) { *x = value; }
pub fn view_get<T: Copy>(x: &T) -> T { *x }

pub fn set_array(x: &mut [u8; 2]) { set_generic(x, [7, 8]); }
pub fn convert_set(buf: &mut [u8]) { set_array(buf.try_into().unwrap()) }
pub fn read_array(x: &mut [u8; 2]) -> [u8; 2] { view_get(x) }
pub fn convert_read(buf: &mut [u8]) -> [u8; 2] { read_array(buf.try_into().unwrap()) }
pub fn reborrow_array(x: &mut [u8; 2]) -> [u8; 2] {
    let prior = *(&mut *x);
    *{ &mut *x } = [4, 5];
    prior
}
pub fn convert_reborrow(buf: &mut [u8]) -> [u8; 2] {
    reborrow_array(buf.try_into().unwrap())
}

pub fn replace_array(x: &mut [u8; 2], n: &mut u8) -> [u8; 2] {
    std::mem::replace(&mut *x, { *n += 1; [*n, 9] })
}
pub fn convert_replace(buf: &mut [u8], n: &mut u8) -> [u8; 2] {
    replace_array((&mut buf[1..3]).try_into().unwrap(), n)
}
pub fn swap_arrays(x: &mut [u8; 2], y: &mut [u8; 2]) { std::mem::swap(x, y); }
pub fn swap_first(x: &mut [u8], y: &mut [u8; 2]) {
    swap_arrays(x.try_into().unwrap(), y);
}
pub fn swap_second(x: &mut [u8; 2], y: &mut [u8]) {
    swap_arrays(x, y.try_into().unwrap());
}
pub fn swap_both(x: &mut [u8], y: &mut [u8]) {
    swap_arrays(x.try_into().unwrap(), y.try_into().unwrap());
}
pub fn exchange_probe(a: u8, b: u8, c: u8, d: u8) -> u64 {
    let mut x = [a, b, c, d];
    let mut y = [a, d];
    let mut n = 1;
    let old = convert_replace(&mut x, &mut n);
    swap_both(&mut x[1..3], &mut y);
    let read = convert_read(&mut y);
    convert_set(&mut y);
    let mut result = 0u64;
    for v in [old[0], old[1], x[1], x[2], read[0], read[1], y[0], y[1]] {
        result = (result << 8) | v as u64;
    }
    result
}
'''

NESTED = r'''
pub fn set(x: &mut [[u32; 2]; 3], n: &mut usize) {
    *(&mut x[{ *n += 1; *n - 1 }]) = [7, 8];
}

pub fn set_slice(s: &mut [[u32; 2]], n: &mut usize) {
    set(s.try_into().unwrap(), n);
}

pub fn try_return(x: &mut [u32; 2], fail: bool) -> Result<(), u8> {
    x[0] = 12;
    if fail { return Err(3); }
    return { x[1] = 42; Ok(()) };
}

pub fn try_slice(s: &mut [u32], fail: bool) -> Result<u32, u8> {
    try_return((&mut s[1..]).try_into().unwrap(), fail)?;
    Ok(s[2])
}
'''

NEGATIVE = r'''
pub fn fill_u8(x: &mut [u8; 2]) { x[0] = 7; }

pub fn rebound_conversion(buf: &mut [u8]) {
    let converted = (&mut buf[..]).try_into().unwrap();
    fill_u8(converted);
}

pub fn expect_conversion(buf: &mut [u8]) {
    fill_u8((&mut buf[..]).try_into().expect("exact length"));
}

pub struct Owner {
    pub data: [u8; 2],
}

pub fn indexed_base(owners: &mut [Owner], index: usize) {
    fill_u8((&mut owners[index].data[..]).try_into().unwrap());
}

pub struct Custom([u8; 2]);

impl std::ops::Deref for Custom {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.0 }
}

impl std::ops::DerefMut for Custom {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.0 }
}

pub fn custom_deref(custom: &mut Custom) {
    fill_u8((&mut custom[..]).try_into().unwrap());
}

fn too_large(x: &mut [u8; 65]) { *x = [5; 65]; }
pub fn large_slice(buf: &mut [u8]) { too_large(buf.try_into().unwrap()) }
fn owned(x: &mut [String; 2]) { *x = [String::new(), String::new()]; }
pub fn owned_slice(buf: &mut [String]) { owned(buf.try_into().unwrap()) }
fn borrowed(x: &mut [&u8; 2]) { x[1] = x[0]; }
pub fn borrowed_slice(buf: &mut [&u8]) { borrowed(buf.try_into().unwrap()) }
fn swap_owned(x: &mut [String; 2], y: &mut [String; 2]) { std::mem::swap(x, y); }
pub fn swap_owned_slice(x: &mut [String], y: &mut [String; 2]) {
    swap_owned(x.try_into().unwrap(), y);
}
fn replace_large(x: &mut [u8; 65]) -> [u8; 65] { std::mem::replace(x, [5; 65]) }
pub fn replace_large_slice(x: &mut [u8]) -> [u8; 65] {
    replace_large(x.try_into().unwrap())
}
fn effectful(x: &mut [u8; 2], n: &mut usize) {
    *{ *n += 1; x } = [4, 5];
}
pub fn effectful_slice(x: &mut [u8], n: &mut usize) {
    effectful(x.try_into().unwrap(), n);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableArrayTryInto(unittest.TestCase):
    def translate(self, root, source, *, verify=False, directory="port"):
        probe = root / f"{directory}.rs"
        probe.write_text(source)
        port = root / directory
        flags = ["--verify", "--edges", "--count", "20"] if verify else []
        subprocess.run([*CLI, probe, port, *flags], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_private_variant_writes_through_and_preserves_fixed_signatures(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = PROBE + SIGNED + FORWARD
            _, verified_report = self.translate(
                root,
                source,
                verify=True,
                directory="verified",
            )
            self.assertEqual(verified_report["verified_samples"], 220)
            self.assertEqual(verified_report["blocked"], 0)
            port, report = self.translate(root, source + NESTED, directory="port")
            for instance in report["instances"]:
                self.assertIsInstance(instance["types"], list)
                self.assertIsInstance(instance["consts"], list)
            self.assertEqual(report["blocked"], 0)
            statuses = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in [
                "fill_generic",
                "convert_generic",
                "convert_u32",
                "fill_u8",
                "fixed_call",
                "forward_u8",
                "forwarded_conversion",
                "whole_u8",
                "short_u8",
                "bounded_u8",
                "copy_parts",
                "copy_conversion",
                "overwrite_array",
                "overwrite_conversion",
                "copy_probe",
                "field_conversion",
                "effect_order",
                "take",
                "write_i128_reduced",
            ]:
                self.assertIsNone(statuses[name], name)
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn fill_generic<T>(mut x: [T; 2], move value: T)", text)
            self.assertIn("priv fn fill_generic__baArrayMut0<T>(mut x: [T], move value: T)", text)
            self.assertIn("pub fn fill_u8(mut x: [u8; 2])", text)
            self.assertIn("priv fn fill_u8__baArrayMut0(mut x: [u8])", text)
            self.assertIn("pub fn write_i128_reduced(value: (u64, u64), mut buf: [u8; 40])", text)
            self.assertIn("priv fn fmt_u128__baArrayMut1(value: (u64, u64), mut buf: [u8])", text)
            self.assertIn("pub fn take(mut x: [[u32; 2]], mut n: u64) -> u32", text)
            fixed_body = text.split("pub fn fixed_call", 1)[1].split("}", 1)[0]
            self.assertIn("fill_u8(mut x)", fixed_body)
            self.assertNotIn("fill_u8__baArrayMut0", fixed_body)
            # Private variants are visible only in the file defining them.
            setter = next(i["name"] for i in report["instances"] if i["rust"] == "set_generic"
                          and i.get("array_views") == 1 and not i["todo"])
            with (port / "port.blood").open("a") as generated:
                generated.write(f'''
test "generic assignment specialized for a whole array" {{
    let buf: Vec<u8> = [1, 2]
    {setter}(mut buf, [5u8, 6u8])
    assert buf[0] == 5 && buf[1] == 6
}}
''')
                generated.write('''
test "private generic and concrete array views" {
    let buf: Vec<u32> = [1, 2]
    fill_generic__baArrayMut0<u32>(mut buf, 7)
    assert buf[0] == 7 && buf[1] == 2
    fill_generic__u32__baArrayMut0(mut buf, 8)
    assert buf[0] == 8 && buf[1] == 2
}
''')
            (port / "direct.blood").write_text(
                '''namespace baport
test "generic read and write through fixed arrays and forwarded views" {
    let fixed: [u8; 2] = [1, 2]
    set_generic<[u8; 2]>(mut fixed, move [3u8, 4u8])
    let read = view_get<[u8; 2]>(fixed)
    assert read[0] == 3 && read[1] == 4
    let buf: Vec<u8> = [1, 2]
    let before = convert_read(mut buf)
    convert_set(mut buf)
    assert before[0] == 1 && before[1] == 2
    assert buf[0] == 7 && buf[1] == 8
    let prior = convert_reborrow(mut buf)
    assert prior[0] == 7 && prior[1] == 8
    assert buf[0] == 4 && buf[1] == 5
}
test "replace returns the old array and evaluates its replacement once" {
    let buf: Vec<u8> = [11, 12, 13, 14]
    let n = 3u8
    let old = convert_replace(mut buf, mut n)
    assert old[0] == 12 && old[1] == 13 && n == 4
    assert buf[0] == 11 && buf[1] == 4 && buf[2] == 9 && buf[3] == 14
}
test "swap writes both arrays with a view in either or both positions" {
    let a: Vec<u8> = [1, 2]
    let b: [u8; 2] = [3, 4]
    swap_first(mut a, mut b)
    assert a[0] == 3 && a[1] == 4 && b[0] == 1 && b[1] == 2
    swap_second(mut b, mut a)
    assert a[0] == 1 && a[1] == 2 && b[0] == 3 && b[1] == 4
    let c: Vec<u8> = [5, 6]
    swap_both(mut a, mut c)
    assert a[0] == 5 && a[1] == 6 && c[0] == 1 && c[1] == 2
}
test "nested array assignment evaluates its index once" {
    let x: [[u32; 2]; 3] = [[1,2],[3,4],[5,6]]
    let n = 0u64
    set_slice(mut x, mut n)
    assert n == 1u64
    assert x[0][0] == 7 && x[0][1] == 8 && x[1][0] == 3 && x[2][1] == 6
}
test "writeback across early failure and mutation in return" {
    let buf: Vec<u32> = [1, 2, 3]
    assert match (try try_slice(mut buf, true)) { .Ok(_) => false, .Err(e) => e.value == 3 }
    assert buf[0] == 1 && buf[1] == 12 && buf[2] == 3
    assert match (try try_slice(mut buf, false)) { .Ok(v) => v == 42, .Err(_) => false }
    assert buf[0] == 1 && buf[1] == 12 && buf[2] == 42
}
test "direct generic callee writes through" {
    let buf: [u32; 2] = [1, 2]
    fill_generic<u32>(mut buf, 5)
    assert buf[0u64] == 5 && buf[1u64] == 2
}
test "direct generic conversion writes through" {
    let buf: Vec<u32> = [1, 2, 3]
    convert_generic<u32>(mut buf, 1u64, 9)
    assert buf[0u64] == 1 && buf[1u64] == 9 && buf[2u64] == 3
}
test "specialized conversion writes through" {
    let buf: Vec<u32> = [1, 2, 3]
    convert_u32(mut buf, 1u64, 8)
    assert buf[0u64] == 1 && buf[1u64] == 8 && buf[2u64] == 3
    convert_generic__u32(mut buf, 1u64, 6)
    assert buf[0u64] == 1 && buf[1u64] == 6 && buf[2u64] == 3
}
test "array copy conversion copies once and writes back" {
    let buf: Vec<u32> = [4, 3]
    let answer = copy_conversion(mut buf)
    assert answer == 43 && buf[0u64] == 9 && buf[1u64] == 3
}
test "struct field conversion writes through" {
    let owner = Owner { data: [1u8, 2] }
    field_conversion(mut owner)
    assert owner.data[0u64] == 7u8 && owner.data[1u64] == 8u8
}
test "whole array replacement writes through elementwise" {
    let buf: Vec<u8> = [1u8, 2]
    overwrite_conversion(mut buf)
    assert buf[0u64] == 7u8 && buf[1u64] == 8u8
}
test "forwarded array loans keep writing through" {
    let buf: Vec<u8> = [1u8, 2]
    forwarded_conversion(mut buf)
    assert buf[0u64] == 7u8 && buf[1u64] == 8u8
}
test "whole and short exact slices write through" {
    let whole: Vec<u8> = [1u8, 2]
    whole_u8(mut whole)
    assert whole[0u64] == 7u8 && whole[1u64] == 8u8
    let short: Vec<u8> = [1u8, 2, 3]
    short_u8(mut short)
    assert short[0u64] == 1u8 && short[1u64] == 7u8 && short[2u64] == 8u8
}
test "bounds and later arguments keep Rust effect order" {
    let buf: Vec<u8> = [0u8, 0, 0]
    let n: u32 = 0
    effect_order(mut buf, mut n, 7)
    assert n == 123u32
    assert buf[1u64] == 7u8 && buf[2u64] == 8u8
}
test "fixed array read evaluates an effectful index once" {
    let rows: Vec<[u32; 2]> = [[1, 2], [3, 4], [5, 6]]
    let n: u64 = 0
    let answer = take(mut rows, mut n)
    assert answer == 12
    assert n == 1u64
}
test "positive signed bytes stay intact" {
    let buf: [u8; 40] = [46u8; 40]
    let offset = write_i128_reduced((42u64, 0u64), mut buf)
    assert offset == 38u64
    assert buf[0u64] == 46u8 && buf[37u64] == 46u8
    assert buf[38u64] == 52u8 && buf[39u64] == 50u8
}
test "negative signed bytes stay intact" {
    let buf: [u8; 40] = [63u8; 40]
    let offset = write_i128_reduced((18446744073709551574u64, 18446744073709551615u64), mut buf)
    assert offset == 37u64
    assert buf[36u64] == 63u8 && buf[37u64] == 45u8
    assert buf[38u64] == 52u8 && buf[39u64] == 50u8
}
test "minimum signed bytes are exact" {
    let buf: [u8; 40] = [33u8; 40]
    let offset = write_i128_reduced((0u64, 9223372036854775808u64), mut buf)
    assert offset == 0u64
    assert buf[0u64] == 45u8
    let expected = b"170141183460469231731687303715884105728"
    for i in 0..expected.len() {
        assert buf[(i + 1u64)] == expected[i]
    }
}
test "zero uses the final offset" {
    let buf: [u8; 40] = [122u8; 40]
    let offset = write_i128_reduced((0u64, 0u64), mut buf)
    assert offset == 39u64
    assert buf[38u64] == 122u8 && buf[39u64] == 48u8
}
'''
            )
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(check.stdout)["ok"])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            positive = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "positive.db"],
                cwd=port,
                check=True,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=21 passed=21 failed=0 skipped=0 refused=0", positive.stdout + positive.stderr)
            (port / "panic_cases.blood").write_text(
                '''namespace baport
test "conversion requires the exact remaining length" {
    let buf: Vec<u8> = [1u8, 2, 3]
    whole_u8(mut buf)
}
test "range end cannot pass the buffer" {
    let buf: Vec<u8> = [1u8, 2]
    bounded_u8(mut buf, 1, 3)
}
test "range start cannot exceed its end" {
    let buf: Vec<u8> = [1u8, 2]
    bounded_u8(mut buf, 2, 1)
}
'''
            )
            wrong = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = wrong.stdout + wrong.stderr
            self.assertNotEqual(wrong.returncode, 0)
            # The range is indexed before try_into checks the resulting length.
            self.assertEqual(output.count("blood trap: bounds_check in baport:baport.bounded_u8"), 2, output)
            self.assertEqual(output.count("blood trap: assertion_failed in baport:baport.baTryArrayMut"), 1, output)
            self.assertIn("executed=24 passed=21 failed=3 skipped=0 refused=0", output)

    def test_indirect_and_unproven_conversions_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            statuses = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(statuses["fill_u8"])
            self.assertIsNotNone(statuses["rebound_conversion"])
            self.assertIsNotNone(statuses["expect_conversion"])
            self.assertIsNotNone(statuses["indexed_base"])
            self.assertIsNotNone(statuses["custom_deref"])
            self.assertIsNotNone(statuses["large_slice"])
            self.assertIsNotNone(statuses["owned_slice"])
            self.assertIsNotNone(statuses["borrowed_slice"])
            self.assertIsNotNone(statuses["swap_owned_slice"])
            self.assertIsNotNone(statuses["replace_large_slice"])
            self.assertIsNotNone(statuses["effectful_slice"])




APP = r'''
pub fn palette(indices: &[u8], palette: &[(u8, u8, u8)], transparent: Option<u8>) -> Vec<[u8; 4]> {
    let mut full_palette = vec![[0u8; 4]; 256];
    let full_palette: &mut [[u8; 4]; 256] = full_palette.as_mut_slice().try_into().unwrap();
    for ((r, g, b), entry) in palette.iter().zip(full_palette.iter_mut()) {
        *entry = [*r, *g, *b, 255];
    }
    if let Some(index) = transparent {
        full_palette[index as usize][3] = 0;
    }
    indices.iter().map(|&index| full_palette[index as usize]).collect()
}
pub fn view_len() -> usize {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view.len()
}
pub fn owner_after() -> Vec<[u8; 2]> {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view[0][0] = 7;
    values[1][0] = 9;
    values
}
pub fn flatten_scalar(values: Vec<[u8; 2]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_mapped(bytes: &[u8], calls: &mut u32) -> Vec<u8> {
    fn source<'a>(bytes: &'a [u8], calls: &mut u32) -> &'a [u8] {
        *calls += 1;
        bytes
    }
    let rows: Vec<[u8; 2]> = source(bytes, calls).iter().map(|&b| {
        *calls = *calls * 10 + u32::from(b);
        assert!(b != 255);
        [b, !b]
    }).collect();
    rows.into_flattened()
}
pub fn mapped_chunks(bytes: &[u8]) -> Vec<[u8; 2]> {
    bytes.as_chunks::<3>().0.iter().map(|&[a, _, b]| [b, a]).collect()
}
pub fn flatten_zero(values: Vec<[u8; 0]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_effect(values: Vec<[u8; 2]>, log: &mut Vec<u8>) -> Vec<u8> {
    fn make(values: Vec<[u8; 2]>, log: &mut Vec<u8>) -> Vec<[u8; 2]> {
        log.push(1);
        values
    }
    make(values, log).into_flattened()
}
pub fn flatten_n<const N: usize>(values: Vec<[u8; N]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_n2(values: Vec<[u8; 2]>) -> Vec<u8> {
    flatten_n(values)
}
pub fn flatten_u16(values: Vec<[u16; 2]>) -> Vec<u16> {
    values.into_flattened()
}
pub fn flatten_bool(values: Vec<[bool; 2]>) -> Vec<bool> {
    values.into_flattened()
}
fn takes_fixed(view: &mut [[u8; 2]; 2]) {
    view[1][0] = 8;
}
pub fn pass_fixed() -> Vec<[u8; 2]> {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    takes_fixed(view);
    values
}
pub fn partial_view() {
    let mut values = vec![[0u8; 2]; 2];
    let slice = values.as_mut_slice();
    let view: &mut [[u8; 2]; 1] = (&mut slice[1..]).try_into().unwrap();
    view[0][0] = 1;
}
pub fn flatten_nonscalar(values: Vec<[Vec<u8>; 2]>) -> Vec<Vec<u8>> {
    values.into_flattened()
}
pub fn mismatch() -> usize {
    let mut values = vec![[0u8; 2]; 1];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view.len()
}
'''

ORACLE = r'''
fn main() {
    let out = app::palette(&[0, 1, 2], &[(10, 20, 30), (40, 50, 60)], Some(1));
    assert_eq!(out, vec![[10,20,30,255],[40,50,60,0],[0,0,0,0]]);
    assert_eq!(app::view_len(), 2);
    let owner = app::owner_after();
    assert_eq!(owner[0], [7, 0]);
    assert_eq!(owner[1], [9, 0]);
    let fixed = app::pass_fixed();
    assert_eq!(fixed[1], [8, 0]);
    assert_eq!(app::flatten_scalar(vec![[1, 2], [3, 4]]), vec![1, 2, 3, 4]);
    assert_eq!(app::flatten_scalar(Vec::<[u8; 2]>::new()), Vec::<u8>::new());
    let mut rows = Vec::with_capacity(7);
    rows.push([1, 2]);
    let flat = app::flatten_scalar(rows);
    assert_eq!(flat, [1, 2]);
    assert_eq!(flat.capacity(), 14);
    assert_eq!(app::flatten_scalar(Vec::with_capacity(7)).capacity(), 14);
    let mut calls = 0;
    let out = app::flatten_mapped(&[3, 2, 1], &mut calls);
    assert_eq!((out.capacity(), calls), (6, 1321));
    assert_eq!(out, [3, 252, 2, 253, 1, 254]);
    calls = 0;
    assert_eq!(app::flatten_mapped(&[], &mut calls).capacity(), 0);
    assert_eq!(calls, 1);
    let chunks = app::mapped_chunks(&[1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(chunks, [[3, 1], [6, 4]]);
    assert_eq!(chunks.capacity(), 2);
    assert_eq!(app::mapped_chunks(&[1, 2]).capacity(), 0);
    assert!(std::panic::catch_unwind(|| app::flatten_mapped(&[3, 255, 1], &mut 0)).is_err());
    assert_eq!(app::flatten_zero(vec![[0u8; 0], [0u8; 0]]), Vec::<u8>::new());
    assert_eq!(app::flatten_n::<2>(vec![[1, 2], [3, 4]]), vec![1, 2, 3, 4]);
    assert_eq!(app::flatten_n2(vec![[5, 6]]), vec![5, 6]);
    assert_eq!(app::flatten_u16(vec![[257, 2]]), vec![257u16, 2]);
    assert_eq!(app::flatten_bool(vec![[true, false]]), vec![true, false]);
    let mut log = Vec::new();
    assert_eq!(app::flatten_effect(vec![[5, 6]], &mut log), vec![5, 6]);
    assert_eq!(log, vec![1]);
    assert!(std::panic::catch_unwind(app::mismatch).is_err());
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class MutArrayViewFlatten(unittest.TestCase):
    def test_views_and_flatten_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(APP)
            (package / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "palette", "view_len", "owner_after", "flatten_scalar", "flatten_effect", "flatten_mapped",
                "flatten_n", "flatten_n2", "flatten_u16", "flatten_bool", "flatten_zero", "mapped_chunks",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["flatten_n__2"]["todo"])
            for name in ["flatten_nonscalar", "pass_fixed", "partial_view"]:
                self.assertIsNotNone(functions[name]["todo"], name)

            (port / "array_view_test.blood").write_text(r'''namespace baport
struct K2 {}
impl BaConst_usize for K2 { fn value() -> u64 { 2u64 } }
test "mutable array view and flatten" {
    let out = palette([0u8, 1u8, 2u8], [(10u8, 20u8, 30u8), (40u8, 50u8, 60u8)], .Some(1u8))
    assert out.len() == 3u64
    assert out[0] == [10u8, 20u8, 30u8, 255u8]
    assert out[1] == [40u8, 50u8, 60u8, 0u8]
    assert out[2] == [0u8, 0u8, 0u8, 0u8]
    assert view_len() == 2u64
    let owner = owner_after()
    assert owner[0] == [7u8, 0u8]
    assert owner[1] == [9u8, 0u8]
    assert flatten_scalar([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_scalar([]) == []
    let rows = Vec.filled<[u8; 2]>(7u64, [1u8, 2u8])
    rows.truncate(1u64)
    let flat = flatten_scalar(move rows)
    assert flat == [1u8, 2u8]
    assert flat.cap() == 14u64
    let empty = Vec.filled<[u8; 2]>(7u64, [0u8, 0u8])
    empty.clear()
    assert flatten_scalar(move empty).cap() == 14u64
    let calls = 0u32
    let mapped = flatten_mapped([3u8, 2u8, 1u8], mut calls)
    assert mapped.cap() == 6u64
    assert calls == 1321u32
    assert mapped == [3u8, 252u8, 2u8, 253u8, 1u8, 254u8]
    let empty_calls = 0u32
    assert flatten_mapped([], mut empty_calls).cap() == 0u64
    assert empty_calls == 1u32
    let chunks = mapped_chunks([1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8])
    assert chunks.cap() == 2u64 && chunks.len() == 2u64
    assert chunks[0] == [3u8, 1u8] && chunks[1] == [6u8, 4u8]
    assert mapped_chunks([1u8, 2u8]).cap() == 0u64
    assert flatten_zero([[], []]) == []
    assert flatten_n<K2>([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_n__2([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_n2([[5u8, 6u8]]) == [5u8, 6u8]
    assert flatten_u16([[257u16, 2u16]]) == [257u16, 2u16]
    assert flatten_bool([[true, false]]) == [true, false]
    let log: Vec<u8> = []
    assert flatten_effect([[5u8, 6u8]], mut log) == [5u8, 6u8]
    assert log == [1u8]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "array_view_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "array_view_panic_test.blood").write_text('''namespace baport
test "length mismatch traps" {
    let _ = mismatch()
}
test "mapper traps on second row" {
    let calls = 0u32
    let _ = flatten_mapped([3u8, 255u8, 1u8], mut calls)
}
''')
            trapped = subprocess.run(["blood", "test", "array_view_panic_test.blood", "--engine", "native", "--db", root / "panic.db"], cwd=port, env=env, capture_output=True, text=True)
            trap_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, trap_output)
            self.assertIn("blood trap:", trap_output)
            self.assertIn("listed=0 picked=2 executed=2 passed=0 failed=2 skipped=0 refused=0", trap_output)


if __name__ == "__main__":
    unittest.main()
