import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate"]
ALGORITHMS = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))

PROBE = r'''
use num_bigint::{BigInt, BigUint};
use num_traits::{FromPrimitive, Num, ToPrimitive, Zero};
use std::cmp::Ordering;

pub fn signed_div(a: i64, b: i64) -> BigInt {
    BigInt::from_i64(a).unwrap() / BigInt::from_i64(b).unwrap()
}
pub fn signed_rem(a: i64, b: i64) -> BigInt {
    BigInt::from_i64(a).unwrap() % BigInt::from_i64(b).unwrap()
}
pub fn signed_cmp(a: i64, b: i64) -> bool {
    BigInt::from_i64(a).unwrap() < BigInt::from_i64(b).unwrap()
}
pub fn uint_sub(a: u64, b: u64) -> BigUint {
    BigUint::from(a) - BigUint::from(b)
}
pub fn uint_div(a: u64, b: u64) -> BigUint {
    BigUint::from(a) / BigUint::from(b)
}
pub fn uint_from_signed(x: i32) -> Option<BigUint> {
    BigUint::from_i64(x as i64)
}
fn order_left(tag: &mut u64) -> BigUint {
    *tag = *tag * 10 + 1;
    BigUint::from(3u32)
}
fn order_right(tag: &mut u64) -> BigUint {
    *tag = *tag * 10 + 2;
    BigUint::from(4u32)
}
pub fn multiply_order() -> (u64, BigUint) {
    let mut tag = 0u64;
    let value = order_left(&mut tag) * order_right(&mut tag);
    (tag, value)
}
pub fn product_biguint(values: Vec<BigUint>) -> BigUint {
    values.into_iter().product()
}
pub fn negative_literal() -> BigInt {
    BigInt::from_i64(-7).unwrap()
}
pub fn identity<T>(value: T) -> T { value }
fn compound_place(tag: &mut u64) -> usize {
    *tag = *tag * 10 + 1;
    0
}
fn compound_rhs(tag: &mut u64) -> u32 {
    *tag = *tag * 10 + 2;
    3
}
pub fn compound_order() -> (u64, BigUint) {
    let mut values = vec![BigUint::from(5u32)];
    let mut tag = 0u64;
    values[compound_place(&mut tag)] *= compound_rhs(&mut tag);
    (tag, values[0].clone())
}
pub fn cmp_order() -> bool {
    BigUint::from(5u32).cmp(&BigUint::from(3u32)) == Ordering::Greater
}
pub fn eq_value() -> bool {
    BigUint::from(5u32).eq(&BigUint::from(5u32))
}
pub fn conversion_edges() -> (u64, bool) {
    let small = BigUint::from(42u32).to_u64().unwrap();
    let large = (BigUint::from(1u32) << 64u64).to_u64().is_none();
    (small, large)
}
pub fn trailing_probe(x: u64) -> u64 {
    BigUint::from(x).trailing_zeros().unwrap()
}
pub fn trailing_zero_none() -> bool {
    BigUint::zero().trailing_zeros().is_none()
}
pub fn shift_probe() -> BigUint {
    let base = BigUint::from(32u32);
    let shifted = &base >> 3u64;
    base + shifted
}
pub fn modpow_probe() -> BigUint {
    BigUint::from(4u32).modpow(&BigUint::from(13u32), &BigUint::from(497u32))
}
pub fn modpow_zero_exponent_mod1() -> BigUint {
    BigUint::from(4u32).modpow(&BigUint::zero(), &BigUint::from(1u32))
}
pub fn modpow_zero_modulus() -> BigUint {
    BigUint::from(4u32).modpow(&BigUint::from(13u32), &BigUint::zero())
}
pub fn reference_reuse() -> BigUint {
    let x = BigUint::from(5u32);
    let modulus = BigUint::from(7u32);
    let square = (&x * &x) % &modulus;
    x + square
}
fn mp_base(tag: &mut u64) -> BigUint {
    *tag = *tag * 10 + 1;
    BigUint::from(4u32)
}
fn mp_exp(tag: &mut u64) -> BigUint {
    *tag = *tag * 10 + 2;
    BigUint::from(13u32)
}
fn mp_mod(tag: &mut u64) -> BigUint {
    *tag = *tag * 10 + 3;
    BigUint::from(497u32)
}
pub fn modpow_order() -> (u64, BigUint) {
    let mut tag = 0u64;
    let value = mp_base(&mut tag).modpow(&mp_exp(&mut tag), &mp_mod(&mut tag));
    (tag, value)
}

pub fn parse_fallback_zero(text: &str) -> BigUint {
    BigUint::from_str_radix(text, 16).unwrap_or_else(|_| BigUint::parse_bytes(b"0", 16).unwrap())
}
pub fn parse_unwrap(text: &str) -> BigUint {
    BigUint::from_str_radix(text, 16).unwrap()
}
pub fn parse_bytes_probe(bytes: &[u8], radix: u32) -> Option<BigUint> {
    BigUint::parse_bytes(bytes, radix)
}
pub fn radix_text(x: u64, radix: u32) -> String {
    BigUint::from(x).to_str_radix(radix)
}
pub fn bytes_roundtrip(bytes: Vec<u8>) -> Vec<u8> {
    BigUint::from_bytes_le(&bytes).to_bytes_le()
}
pub fn bytes_value(bytes: Vec<u8>) -> BigUint {
    BigUint::from_bytes_le(&bytes)
}
pub fn set_bit_value(x: u64, bit: u64, value: bool) -> BigUint {
    let mut n = BigUint::from(x);
    n.set_bit(bit, value);
    n
}
fn setbit_at(tag: &mut u64) -> u64 {
    *tag = *tag * 10 + 1;
    9
}
fn setbit_flag(tag: &mut u64) -> bool {
    *tag = *tag * 10 + 2;
    true
}
pub fn set_bit_order() -> (u64, BigUint) {
    let mut n = BigUint::from(1u32);
    let mut tag = 0u64;
    n.set_bit(setbit_at(&mut tag), setbit_flag(&mut tag));
    (tag, n)
}
pub fn bitops(x: u64, y: u64) -> (BigUint, BigUint, BigUint) {
    let a = BigUint::from(x);
    let b = BigUint::from(y);
    (&a & &b, &a | &b, &a ^ &b)
}
pub fn bitand_assign_order() -> (u64, BigUint) {
    let mut values = vec![BigUint::from(0xffu32)];
    let mut tag = 0u64;
    values[compound_place(&mut tag)] &= order_right(&mut tag);
    (tag, values[0].clone())
}
pub fn bit_compound_values() -> (BigUint, BigUint, BigUint) {
    let mut a = BigUint::from(0xf0u32);
    a &= BigUint::from(0x3cu32);
    let mut b = BigUint::from(0xf0u32);
    b |= BigUint::from(0x3cu32);
    let mut c = BigUint::from(0xf0u32);
    c ^= BigUint::from(0x3cu32);
    (a, b, c)
}
'''

MAIN = r'''
use bigprobe::*;
fn main() {
    for (a,b) in [(-7i64,3i64),(7,-3),(-7,-3),(7,3),(-100,7)] {
        println!("div {a} {b} {}", signed_div(a,b));
        println!("rem {a} {b} {}", signed_rem(a,b));
        println!("cmp {a} {b} {}", signed_cmp(a,b));
    }
    for x in [-2i32,-1,0,1,2] {
        println!("ufrom {x} {}", uint_from_signed(x).map(|v| v.to_string()).unwrap_or("none".into()));
    }
    let (tag,value)=multiply_order();
    println!("order {tag} {value}");
    println!("product {}", product_biguint(vec![2u32.into(),3u32.into(),5u32.into()]));
    println!("neg {}", negative_literal());
    println!("usub 7 3 {}", uint_sub(7,3));
    println!("udiv 7 3 {}", uint_div(7,3));
    let (ctag,cvalue)=compound_order();
    println!("compound {ctag} {cvalue}");
    println!("bcmp {}", cmp_order());
    println!("eq {}", eq_value());
    let (small,large_none)=conversion_edges();
    println!("conv {small} {large_none}");
    println!("trailing {}", trailing_probe(40));
    println!("tz0 {}", trailing_zero_none());
    println!("shift {}", shift_probe());
    println!("modpow {}", modpow_probe());
    println!("modpow1 {}", modpow_zero_exponent_mod1());
    println!("refreuse {}", reference_reuse());
    let (mtag,mvalue)=modpow_order();
    println!("mporder {mtag} {mvalue}");
    for (label,text) in [(0,"ff"),(1,"zz"),(2,"1_f"),(3,"+ff"),(4,"-0"),(5,"++ff"),(6,""),(7,"1_"),(8,"+"),(9,"+_1")] {
        println!("parse {label} {}", parse_fallback_zero(text));
    }
    println!("parseunwrap {}", parse_unwrap("f_f"));
    println!("parsebytesvalid {}", parse_bytes_probe(b"ab",16).map(|v|v.to_string()).unwrap_or("none".into()));
    println!("parsebytesinvalid {}", parse_bytes_probe(&[0xff,0xfe],1).map(|v|v.to_string()).unwrap_or("none".into()));
    println!("radix0 {}", radix_text(0,16));
    println!("radix255 {}", radix_text(255,16));
    println!("radix36 {}", radix_text(123456789,36));
    for (label,bytes) in [(0,vec![]),(1,vec![0u8]),(2,vec![1,0,0]),(3,vec![1,2,3,0])] {
        println!("bytes {label} {:?}", bytes_roundtrip(bytes));
    }
    for (label,bytes) in [(0,vec![]),(1,vec![1u8,2]),(2,vec![255,255])] {
        println!("bytevalue {label} {}", bytes_value(bytes));
    }
    println!("setbit {}", set_bit_value(511,8,false));
    println!("setbitset {}", set_bit_value(1,9,true));
    let (stag,sn)=set_bit_order();
    println!("setbitorder {stag} {sn}");
    let (band,bor,bxor)=bitops(0xf0,0x3c);
    println!("bitops {band} {bor} {bxor}");
    let (btag,bvalue)=bitand_assign_order();
    println!("bitassign {btag} {bvalue}");
    let (bcand,bcor,bcxor)=bit_compound_values();
    println!("bitcompound {bcand} {bcor} {bcxor}");
}
'''


def environment():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1", "CARGO_NET_OFFLINE": "true"}


def translate(source, out):
    subprocess.run([*CLI, str(source), str(out), "--rustc"], check=True, env=environment())
    return json.loads((out / "translation.json").read_text())


def blood_test(port, db, file):
    return subprocess.run(
        ["blood", "test", "--engine", "native", "--db", str(db), file],
        cwd=port, text=True, capture_output=True, env=environment(),
    )


def big_text_helper():
    return '''priv fn baBigText(s: str) -> std.bigint.BigInt {
    match (try std.bigint.BigInt.parse(s)) { .Ok(v) => v, .Err(_) => { assert false } }
}
'''


def biguint_helper(wrapper):
    return f'''priv fn baUint(n: u64) -> {wrapper} {{
    {wrapper} {{ raw: std.bigint.BigInt.from_u64(n) }}
}}
priv fn baUintRaw(move x: {wrapper}) -> std.bigint.BigInt {{
    (x).raw
}}
'''


def biguint_hex_helper(wrapper):
    return f'''priv fn baUintHex(s: str) -> {wrapper} {{
    let baHexBytes: [u8] = s
    match baBigParseRadix(baHexBytes, 16u64) {{ .Some(v) => {wrapper} {{ raw: v }}, .None => {{ assert false }} }}
}}
'''


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and (ALGORITHMS / "Cargo.toml").exists(),
    "requires Blood, Cargo and the pinned TheAlgorithms clone",
)
class NumBigIntAlgorithms(unittest.TestCase):
    def make_probe(self, root):
        probe = root / "probe"
        (probe / "src").mkdir(parents=True)
        (probe / "Cargo.toml").write_text(
            '[package]\nname="bigprobe"\nversion="0.1.0"\nedition="2021"\n'
            '[lib]\npath="src/lib.rs"\n[dependencies]\nnum-bigint="=0.4.8"\nnum-traits="=0.2.19"\n'
        )
        (probe / "src/lib.rs").write_text(PROBE)
        (probe / "src/main.rs").write_text(MAIN)
        return probe

    def test_signed_operations_order_conversion_and_product_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = self.make_probe(root)
            rows = subprocess.check_output(
                ["cargo", "run", "--offline", "--quiet", "--manifest-path", probe / "Cargo.toml"],
                text=True, env=environment(),
            ).splitlines()
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in ["signed_div", "signed_rem", "signed_cmp", "uint_sub", "uint_div", "uint_from_signed", "multiply_order", "compound_order", "product_biguint", "negative_literal", "identity", "cmp_order", "eq_value", "conversion_edges", "trailing_probe", "trailing_zero_none", "shift_probe", "modpow_probe", "modpow_zero_exponent_mod1", "modpow_zero_modulus", "reference_reuse", "modpow_order", "parse_fallback_zero", "parse_unwrap", "parse_bytes_probe", "radix_text", "bytes_roundtrip", "bytes_value", "set_bit_value", "set_bit_order", "bitand_assign_order", "bit_compound_values"]:
                self.assertIsNone(todos[name], (name, todos[name]))
            self.assertEqual(todos["bitops"], "overloaded binary operation")

            lines = [big_text_helper(), biguint_helper("Ext_num_bigint__BigUint"), 'test "signed bigint operations" {']
            for row in rows:
                p = row.split()
                if p[0] in {"div", "rem"}:
                    lines.append(f'    assert signed_{p[0]}({p[1]}i64, {p[2]}i64) == baBigText("{p[3]}")')
                elif p[0] == "cmp":
                    lines.append(f'    assert signed_cmp({p[1]}i64, {p[2]}i64) == {p[3]}')
                elif p[0] == "ufrom":
                    if p[2] == "none":
                        lines.append(f'    assert (match uint_from_signed({p[1]}i32) {{ .Some(v) => false, .None => true }})')
                    else:
                        lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw((match uint_from_signed({p[1]}i32) {{ .Some(v) => v, .None => {{ assert false }} }}).clone())) == "{p[2]}"')
                elif p[0] == "order":
                    lines += [
                        '    let (tag, ordered) = multiply_order()',
                        f'    assert tag == {p[1]}u64',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(ordered)) == "{p[2]}"',
                    ]
                elif p[0] == "product":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(product_biguint([baUint(2u64), baUint(3u64), baUint(5u64)]))) == "{p[1]}"')
                elif p[0] == "neg":
                    lines.append(f'    assert negative_literal() == baBigText("{p[1]}")')
                elif p[0] == "usub":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(uint_sub({p[1]}u64, {p[2]}u64))) == "{p[3]}"')
                elif p[0] == "udiv":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(uint_div({p[1]}u64, {p[2]}u64))) == "{p[3]}"')
                elif p[0] == "compound":
                    lines += [
                        '    let (ctag, cvalue) = compound_order()',
                        f'    assert ctag == {p[1]}u64',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(cvalue)) == "{p[2]}"',
                    ]
                elif p[0] in {"bcmp", "eq", "tz0"}:
                    function = {"bcmp": "cmp_order", "eq": "eq_value", "tz0": "trailing_zero_none"}[p[0]]
                    lines.append(f'    assert {function}() == {p[1]}')
                elif p[0] == "conv":
                    lines += [
                        '    let (small, large_none) = conversion_edges()',
                        f'    assert small == {p[1]}u64',
                        f'    assert large_none == {p[2]}',
                    ]
                elif p[0] == "trailing":
                    lines.append(f'    assert trailing_probe(40u64) == {p[1]}u64')
                elif p[0] in {"shift", "modpow", "modpow1", "refreuse"}:
                    function = {"shift": "shift_probe", "modpow": "modpow_probe", "modpow1": "modpow_zero_exponent_mod1", "refreuse": "reference_reuse"}[p[0]]
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw({function}())) == "{p[1]}"')
                elif p[0] == "mporder":
                    lines += [
                        '    let (mtag, mvalue) = modpow_order()',
                        f'    assert mtag == {p[1]}u64',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(mvalue)) == "{p[2]}"',
                    ]
                elif p[0] == "parse":
                    inputs = ["ff", "zz", "1_f", "+ff", "-0", "++ff", "", "1_", "+", "+_1"]
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(parse_fallback_zero("{inputs[int(p[1])]}"))) == "{p[2]}"')
                elif p[0] == "parseunwrap":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(parse_unwrap("f_f"))) == "{p[1]}"')
                elif p[0] == "parsebytesvalid":
                    lines.append('    assert std.bigint.BigInt.to_str(baUintRaw((match parse_bytes_probe([97u8, 98u8], 16u32) { .Some(v) => v, .None => { assert false } }).clone())) == "171"')
                elif p[0] == "parsebytesinvalid":
                    lines.append('    assert (match parse_bytes_probe([255u8, 254u8], 1u32) { .Some(_) => false, .None => true })')
                elif p[0] in {"radix0", "radix255", "radix36"}:
                    call = {"radix0": "radix_text(0u64, 16u32)", "radix255": "radix_text(255u64, 16u32)", "radix36": "radix_text(123456789u64, 36u32)"}[p[0]]
                    lines.append(f'    assert {call} == "{p[1]}"')
                elif p[0] == "bytes":
                    inputs = ["[]", "[0u8]", "[1u8, 0u8, 0u8]", "[1u8, 2u8, 3u8, 0u8]"]
                    expected = "".join(p[2:])
                    values = expected[1:-1]
                    literal = "[]" if not values else "[" + ", ".join(part.strip() + "u8" for part in values.split(",")) + "]"
                    lines.append(f'    assert bytes_roundtrip({inputs[int(p[1])]}) == {literal}')
                elif p[0] == "bytevalue":
                    inputs = ["[]", "[1u8, 2u8]", "[255u8, 255u8]"]
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(bytes_value({inputs[int(p[1])]}))) == "{p[2]}"')
                elif p[0] == "setbit":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(set_bit_value(511u64, 8u64, false))) == "{p[1]}"')
                elif p[0] == "setbitset":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(set_bit_value(1u64, 9u64, true))) == "{p[1]}"')
                elif p[0] == "setbitorder":
                    lines += [
                        '    let (stag, sn) = set_bit_order()',
                        f'    assert stag == {p[1]}u64',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(sn)) == "{p[2]}"',
                    ]
                elif p[0] == "bitassign":
                    lines += [
                        '    let (btag, bvalue) = bitand_assign_order()',
                        f'    assert btag == {p[1]}u64',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(bvalue)) == "{p[2]}"',
                    ]
                elif p[0] == "bitcompound":
                    lines += [
                        '    let (bcand, bcor, bcxor) = bit_compound_values()',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(bcand)) == "{p[1]}"',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(bcor)) == "{p[2]}"',
                        f'    assert std.bigint.BigInt.to_str(baUintRaw(bcxor)) == "{p[3]}"',
                    ]
            lines.append('    assert identity<std.bigint.BigInt>(std.bigint.BigInt.from_u64(9u64)) == std.bigint.BigInt.from_u64(9u64)')
            lines.append('    assert std.bigint.BigInt.to_str(baUintRaw(identity<Ext_num_bigint__BigUint>(baUint(9u64)))) == "9"')
            lines.append('}')
            (out / "port.blood").write_text((out / "port.blood").read_text() + "\n" + "\n".join(lines) + "\n")
            result = blood_test(out, root / "test-db", "port.blood")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)
            for name, call in [
                ("underflow", "uint_sub(1u64, 2u64)"),
                ("division by zero", "uint_div(1u64, 0u64)"),
                ("zero modulus", "modpow_zero_modulus()"),
                ("invalid bigint digit", "parse_unwrap(\"zz\")"),
            ]:
                negative = out / f"{name.replace(' ', '_')}_test.blood"
                negative.write_text(f'namespace baport\ntest "{name}" {{ let _ = {call} }}\n')
                failure = blood_test(out, root / ("db-" + name.replace(' ', '-')), negative.name)
                self.assertNotEqual(failure.returncode, 0, name)
                self.assertIn("failed=1", failure.stdout + failure.stderr, name)

    def test_algorithms_bigint_bodies_match_native_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname="bigoracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nthe_algorithms_rust={{path="{ALGORITHMS.as_posix()}",features=["big-math"]}}\n'
                'num-bigint="=0.4.8"\nnum-traits="=0.2.19"\n'
            )
            (oracle / "src/main.rs").write_text(r'''
use the_algorithms_rust::math::{big_miller_rabin, binom, factorial_bigmath};
use num_bigint::BigUint;
use the_algorithms_rust::big_integer::{fast_factorial, Poly1305};
use the_algorithms_rust::ciphers::DiffieHellman;
fn main() {
    for n in [0u32,1,2,6,10,30,50,100] {
        println!("fact {n} {}", factorial_bigmath(n));
    }
    for n in [0usize,1,2,6,10,30,50,100] {
        println!("fast {n} {}", fast_factorial(n));
    }
    for (n,k) in [(5u64,2u64),(10,5),(0,0),(1000,2),(20,10),(7,4),(12,3),(100,50)] {
        println!("binom {n} {k} {}", binom(n,k));
    }
    let bases = [2u64,3,5,7,11,13,17,19,23,29,31,37];
    for n in [1u64,2,3,4,21,2003,2004,3629611793,4014703722618821699] {
        println!("bigmr {n} {}", big_miller_rabin(&BigUint::from(n), &bases));
    }
    let key:[u8;32]=[0x85,0xd6,0xbe,0x78,0x57,0x55,0x6d,0x33,0x7f,0x44,0x52,0xfe,0x42,0xd5,0x06,0xa8,0x01,0x03,0x80,0x8a,0xfb,0x0d,0xb2,0xfd,0x4a,0xbf,0xf6,0xaf,0x41,0x49,0xf5,0x1b];
    let msg:[u8;16]=[67,114,121,112,116,111,103,114,97,112,104,105,99,32,0,0];
    let mut poly=Poly1305::new();
    poly.set_key(&key);
    poly.add_msg(&msg,14);
    println!("poly0 {:?}",poly.get_tag());
    let key2=[7u8;32];
    let msg2=[9u8;16];
    for len in [16u64,15] {
        let mut q=Poly1305::new();
        q.set_key(&key2);
        q.add_msg(&msg2,len);
        println!("poly{len} {:?}",q.get_tag());
    }
    let mut dh=DiffieHellman::new(Some(5));
    let private=dh.get_private_key();
    println!("dhprivate {private}");
    println!("dhvalid2 {}",dh.is_valid_public_key("2"));
    println!("dhvalidbad {}",dh.is_valid_public_key("zz"));
    let public=dh.generate_public_key();
    println!("dhpublic {public}");
    println!("dhvalidpub {}",dh.is_valid_public_key(&public));
    println!("dhvalidupper {}",dh.is_valid_public_key(&public.to_uppercase()));
    println!("dhshared {:?}",dh.generate_shared_key(&public));
}
''')
            rows = subprocess.check_output(
                ["cargo", "run", "--offline", "--quiet", "--manifest-path", oracle / "Cargo.toml"],
                text=True, env=environment(),
            ).splitlines()
            out = root / "algorithms"
            report = translate(ALGORITHMS / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            gained = [
                "big_integer::fast_factorial::fast_factorial",
                "math::bell_numbers::n_choose_r",
                "math::bell_numbers::MemTable::get",
                "math::bell_numbers::MemTable::resize",
                "math::binomial_coefficient::binom",
                "math::factorial::factorial_bigmath",
                "math::miller_rabin::big_miller_rabin",
                "<big_integer::poly1305::Poly1305 as std::default::Default>::default",
                "big_integer::poly1305::Poly1305::new",
                "big_integer::poly1305::Poly1305::clamp_r",
                "big_integer::poly1305::Poly1305::set_key",
                "big_integer::poly1305::Poly1305::add_msg",
                "big_integer::poly1305::Poly1305::get_tag",
                "ciphers::diffie_hellman::DiffieHellman::get_private_key",
                "ciphers::diffie_hellman::DiffieHellman::generate_public_key",
                "ciphers::diffie_hellman::DiffieHellman::is_valid_public_key",
                "ciphers::diffie_hellman::DiffieHellman::generate_shared_key",
            ]
            self.assertEqual(
                todos["ciphers::diffie_hellman::DiffieHellman::new"],
                "method std::collections::HashMap::<K, V, S, A>::contains_key",
            )
            for name in gained:
                self.assertIsNone(todos[name], (name, todos[name]))
            lines = [big_text_helper(), biguint_helper("Ext_math__binomial_coefficient__num_bigint__BigUint"), biguint_hex_helper("Ext_math__binomial_coefficient__num_bigint__BigUint"), 'test "algorithms bigint differential" {']

            def byte_literal(debug):
                values = "".join(debug).strip()[1:-1]
                if not values:
                    return "[]"
                return "[" + ", ".join(part.strip() + "u8" for part in values.split(",")) + "]"

            diffie = {}
            for row in rows:
                parts = row.split()
                if parts[0].startswith("dh"):
                    diffie[parts[0]] = parts[1]
            for row in rows:
                p = row.split()
                if p[0] == "fact":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(factorial_bigmath({p[1]}u32))) == "{p[2]}"')
                elif p[0] == "fast":
                    lines.append(f'    assert std.bigint.BigInt.to_str(baUintRaw(fast_factorial({p[1]}u64))) == "{p[2]}"')
                elif p[0] == "binom":
                    lines.append(f'    assert std.bigint.BigInt.to_str(binom({p[1]}u64, {p[2]}u64)) == "{p[3]}"')
                elif p[0] == "bigmr":
                    lines.append(f'    assert big_miller_rabin(baUint({p[1]}u64), [2u64, 3u64, 5u64, 7u64, 11u64, 13u64, 17u64, 19u64, 23u64, 29u64, 31u64, 37u64]) == {p[2]}u64')
                elif p[0] == "poly0":
                    key = "[133u8, 214u8, 190u8, 120u8, 87u8, 85u8, 109u8, 51u8, 127u8, 68u8, 82u8, 254u8, 66u8, 213u8, 6u8, 168u8, 1u8, 3u8, 128u8, 138u8, 251u8, 13u8, 178u8, 253u8, 74u8, 191u8, 246u8, 175u8, 65u8, 73u8, 245u8, 27u8]"
                    msg = "[67u8, 114u8, 121u8, 112u8, 116u8, 111u8, 103u8, 114u8, 97u8, 112u8, 104u8, 105u8, 99u8, 32u8, 0u8, 0u8]"
                    lines += [
                        f'    let polykey0: [u8; 32] = {key}',
                        f'    let polymsg0: [u8; 16] = {msg}',
                        '    let poly0 = big_integer__poly1305__Poly1305_new()',
                        '    big_integer__poly1305__Poly1305_set_key(mut poly0, polykey0)',
                        '    big_integer__poly1305__Poly1305_add_msg(mut poly0, polymsg0, 14u64)',
                        f'    assert big_integer__poly1305__Poly1305_get_tag(poly0) == {byte_literal(p[1:])}',
                    ]
                elif p[0] in {"poly16", "poly15"}:
                    amount = p[0][4:]
                    lines += [
                        f'    let polykey{amount}: [u8; 32] = [7u8; 32]',
                        f'    let polymsg{amount}: [u8; 16] = [9u8; 16]',
                        f'    let poly{amount} = big_integer__poly1305__Poly1305_new()',
                        f'    big_integer__poly1305__Poly1305_set_key(mut poly{amount}, polykey{amount})',
                        f'    big_integer__poly1305__Poly1305_add_msg(mut poly{amount}, polymsg{amount}, {amount}u64)',
                        f'    assert big_integer__poly1305__Poly1305_get_tag(poly{amount}) == {byte_literal(p[1:])}',
                    ]
            source = (ALGORITHMS / "src/ciphers/diffie_hellman.rs").read_text()
            start = source.index("// 1536-bit")
            chunk = source[start:source.index("m.insert(", start + 10)]
            prime5 = "".join(
                re.sub(r"[^0-9A-Fa-f]", "", part)
                for part in re.findall(r'b"([^"]*)"', chunk, re.S)
            )
            private = diffie["dhprivate"]
            public = diffie["dhpublic"]
            shared = diffie["dhshared"]
            self.assertTrue(shared.startswith('Some("') and shared.endswith('")'), shared)
            shared = shared[6:-2]
            lines += [
                f'    let dh = DiffieHellman {{ prime: baUintHex("{prime5}"), private_key: baUintHex("{private}"), public_key: baUint(0u64), generator: 2u8 }}',
                f'    assert ciphers__diffie_hellman__DiffieHellman_get_private_key(dh) == "{private}"',
                f'    assert ciphers__diffie_hellman__DiffieHellman_is_valid_public_key(dh, "2") == {diffie["dhvalid2"]}',
                f'    assert ciphers__diffie_hellman__DiffieHellman_is_valid_public_key(dh, "zz") == {diffie["dhvalidbad"]}',
                f'    assert ciphers__diffie_hellman__DiffieHellman_generate_public_key(mut dh) == "{public}"',
                f'    assert ciphers__diffie_hellman__DiffieHellman_is_valid_public_key(dh, "{public}") == {diffie["dhvalidpub"]}',
                f'    assert ciphers__diffie_hellman__DiffieHellman_is_valid_public_key(dh, "{public.upper()}") == {diffie["dhvalidupper"]}',
                f'    match ciphers__diffie_hellman__DiffieHellman_generate_shared_key(move dh, "{public}") {{ .Some(v) => assert v == "{shared}", .None => assert false }}',
            ]
            lines += [
                '    assert std.bigint.BigInt.to_str(baUintRaw(n_choose_r(20u32, 10u32))) == "184756"',
                '    assert std.bigint.BigInt.to_str(baUintRaw(n_choose_r(7u32, 9u32))) == "0"',
                '    let table = math__bell_numbers__MemTable_new()',
                '    math__bell_numbers__MemTable_resize(mut table, 4)',
                '    math__bell_numbers__MemTable_set(mut table, 2, baUint(5u64))',
                '    assert std.bigint.BigInt.to_str(baUintRaw((match math__bell_numbers__MemTable_get(table.clone(), 2) { .Some(v) => v, .None => { assert false } }).clone())) == "5"',
                '    assert (match math__bell_numbers__MemTable_get(table.clone(), 3) { .Some(v) => false, .None => true })',
                '}'
            ]
            blood = (out / "port.blood").read_text()
            self.assertIn(
                "pub struct MemTable { buffer: Vec<Ext_math__binomial_coefficient__num_bigint__BigUint> }",
                blood,
            )
            self.assertIn(
                "priv fn math__bell_numbers__MemTable_set(mut this: MemTable, n: u64, move b: Ext_math__binomial_coefficient__num_bigint__BigUint) {\n    this.buffer[n] = b\n}",
                blood,
            )
            self.assertIn(
                "pub struct Ext_math__binomial_coefficient__num_bigint__BigUint { priv raw: std.bigint.BigInt }",
                blood,
            )
            (out / "port.blood").write_text(blood + "\n" + "\n".join(lines) + "\n")
            result = blood_test(out, root / "test-db", "port.blood")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


    def test_same_named_path_crate_is_not_bridged(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            homonym = root / "num-bigint"
            (homonym / "src").mkdir(parents=True)
            (homonym / "Cargo.toml").write_text(
                '[package]\nname="num-bigint"\nversion="0.4.8"\nedition="2021"\n[dependencies]\nnum-traits="=0.2.19"\n'
            )
            (homonym / "src/lib.rs").write_text(r"""
pub struct BigInt;
impl num_traits::FromPrimitive for BigInt {
    fn from_i64(_: i64) -> Option<Self> { Some(Self) }
    fn from_u64(_: u64) -> Option<Self> { Some(Self) }
}
impl std::ops::Div for BigInt {
    type Output = Self;
    fn div(self, _: Self) -> Self { Self }
}
""")
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="homonymprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\n'
                f'num-bigint={{path="{homonym.as_posix()}"}}\nnum-traits="=0.2.19"\n'
            )
            (probe / "src/lib.rs").write_text(r"""
use num_bigint::BigInt;
use num_traits::FromPrimitive;
pub fn signed_div(a: i64, b: i64) -> BigInt {
    BigInt::from_i64(a).unwrap() / BigInt::from_i64(b).unwrap()
}
""")
            report = translate(probe / "Cargo.toml", root / "port")
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            self.assertNotIn("std.bigint.BigInt", (root / "port/port.blood").read_text())

    def test_edited_registry_source_is_not_bridged(self):
        # Keep the shared Cargo cache pristine, including on interruption.
        registry = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cargo = root / "cargo"
            local = cargo / "registry"
            local.mkdir(parents=True)
            for entry in ("index", "cache"):
                (local / entry).symlink_to(registry / entry, target_is_directory=True)
            for package in registry.glob("src/*/num-bigint-0.4.8"):
                private = local / package.relative_to(registry)
                shutil.copytree(package, private)
                with (private / "src/bigint.rs").open("a") as module:
                    module.write("\n// test mutation\n")
            with patch.dict(os.environ, CARGO_HOME=str(cargo)):
                probe = self.make_probe(root)
                report = translate(probe / "Cargo.toml", root / "port")
                todos = {item["rust"]: item.get("todo") for item in report["functions"]}
                self.assertIsNotNone(todos["signed_div"])
                self.assertNotIn("std.bigint.BigInt.from_i64", (root / "port/port.blood").read_text())
