import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r"""
pub trait Input {}
pub struct State<T, U>(T, U);
impl<T, U> State<T, U> {
    // The trait object's lifetime is bound by the method signature.
    pub fn input(&self) -> Option<&dyn Input> { None }
}
pub struct Rows<B> { pub data: B, pub length: u32 }
impl<B> Rows<B> {
    pub fn read<T>(&self) -> Rows<&[T]> where B: AsRef<[T]> {
        Rows { data: self.data.as_ref(), length: self.length }
    }
    pub fn lend<T>(&mut self) -> Rows<&mut [T]> where B: AsMut<[T]> {
        Rows { data: self.data.as_mut(), length: self.length }
    }
    pub fn slice<T>(&self) -> &[T] where B: AsRef<[T]> { self.data.as_ref() }
    pub fn slice_mut<T>(&mut self) -> &mut [T] where B: AsMut<[T]> { self.data.as_mut() }
    pub fn limit(&self) -> Option<usize> {
        if self.length > 10 { None } else { Some(self.length as usize) }
    }
    pub fn at_limit<T>(&self) -> Option<&T> where B: AsRef<[T]> {
        self.limit().and_then(|index| self.data.as_ref().get(index))
    }
    pub fn prefix<T>(&self) -> Option<&[T]> where B: AsRef<[T]> {
        let n = self.limit()?;
        let part = self.data.as_ref();
        if part.len() < n { return None; }
        Some(&part[..n])
    }
    pub fn prefix_mut<T>(&mut self) -> Option<&mut [T]> where B: AsMut<[T]> {
        let n = self.limit()?;
        let part = self.data.as_mut();
        if part.len() < n { return None; }
        Some(&mut part[..n])
    }
    pub fn offset(&mut self, pos: usize) -> Option<usize> {
        self.length += 1;
        if pos < self.length as usize { Some(pos) } else { None }
    }
    pub fn cell<T>(&mut self, pos: usize) -> Option<&mut T> where B: AsMut<[T]> {
        match self.offset(pos) {
            Some(i) => self.data.as_mut().get_mut(i),
            None => None,
        }
    }
}
pub fn probe(rows: &Rows<Vec<u8>>) -> u8 {
    if let Some(value) = rows.at_limit() { *value } else { 0 }
}
pub fn probe_at(pos: u8) -> u8 {
    let rows = Rows { data: vec![2, 3, 5], length: pos as u32 };
    probe(&rows)
}
pub fn run(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    let r = rows.lend();
    r.data[0] = x;
    rows.read().data[0]
}
pub fn apply(rows: &mut Rows<Vec<u32>>, value: u32) -> usize {
    if let Some(part) = rows.prefix_mut() {
        if !part.is_empty() { part[0] = value; }
    }
    if let Some(part) = rows.prefix() { part.len() } else { 99 }
}
pub fn bounded(n: u32) -> u32 {
    let mut rows = Rows { data: vec![3u32, 7], length: n };
    let size = apply(&mut rows, 13);
    size as u32 * 100 + rows.data[0] + rows.data[1]
}
pub fn raw(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    rows.slice_mut()[0] = x;
    rows.slice()[0]
}
pub fn set<E>(rows: &mut Rows<Vec<E>>, x: E) {
    let view = rows.lend();
    view.data[0] = x;
}
pub fn wrapper(rows: &mut Rows<Vec<u32>>, x: u32) -> u32 {
    set(rows, x);
    rows.read().data[0]
}
pub struct Other { pub data: Vec<u32>, pub calls: u32 }
impl AsMut<[u32]> for Other {
    fn as_mut(&mut self) -> &mut [u32] {
        self.calls += 1;
        &mut self.data[1..]
    }
}
pub fn opaque(rows: &mut Rows<Other>) { rows.lend().data[0] = 9; }
pub fn indirect(rows: &mut Rows<Other>) {
    if let Some(part) = rows.prefix_mut() { part[0] = 10; }
}
pub fn unknown<B: AsMut<[u32]>>(rows: &mut Rows<B>) { rows.slice_mut()[0] = 10; }
pub fn replace<E>(rows: &mut Rows<Vec<E>>, pos: usize, value: E) {
    if let Some(p) = rows.cell(pos) { *p = value; }
}
pub fn update(seed: u32) -> u32 {
    let mut rows = Rows { data: vec![5u32, 6], length: 2 };
    replace(&mut rows, (seed % 4) as usize, 7);
    rows.data[0] * 100 + rows.data[1] * 10 + rows.length
}
pub fn compare(seed: u32) -> u32 {
    let mut rows = Rows { data: vec![2u32, 3], length: 2 };
    let a = run(&mut rows, seed);
    let b = raw(&mut rows, seed ^ 99);
    let c = wrapper(&mut rows, seed ^ 13);
    a ^ b ^ c ^ rows.data[0] ^ rows.data[1]
}

use std::ops::{Deref, DerefMut};
pub trait Unit: Copy { type Elem: Copy; const LIMIT: u32; }
impl Unit for u32 { type Elem = u8; const LIMIT: u32 = 10; }
pub struct Layer<B, P> { inner: Rows<B>, marker: std::marker::PhantomData<P> }
impl<B, P: Unit> Layer<B, P> {
    pub fn size(&self) -> usize { self.inner.length as usize }
    pub fn at(&mut self, pos: usize) -> Option<&mut P::Elem> where B: AsMut<[P::Elem]> {
        if pos >= self.size() { return None; }
        let index = pos + 1;
        self.inner.data.as_mut().get_mut(index)
    }
    pub fn cut(&mut self) -> &mut [P::Elem] where B: AsMut<[P::Elem]> {
        let len = self.size();
        &mut self.inner.data.as_mut()[..len]
    }
    pub fn scan(&self) -> &[P::Elem] where B: AsRef<[P::Elem]> {
        &self.inner.data.as_ref()[..self.size()]
    }
    pub fn storage(&self) -> &B { &self.inner.data }
    pub fn head(&self) -> &[P::Elem] where B: AsRef<[P::Elem]> {
        &self.storage().as_ref()[..self.size()]
    }
    pub fn item(&self, index: usize) -> Option<&P::Elem> where B: AsRef<[P::Elem]> {
        if index >= self.size() { return None; }
        self.storage().as_ref().get(index)
    }
    pub fn guarded_storage(&self) -> &B {
        assert!(self.inner.length != 0);
        &self.inner.data
    }
    pub fn guarded(&self) -> &[P::Elem] where B: AsRef<[P::Elem]> {
        &self.guarded_storage().as_ref()[..self.size()]
    }
}
pub fn held(layer: &Layer<Vec<u8>, u32>, index: u8) -> u8 {
    if let Some(item) = layer.item(index as usize) { return *item; }
    layer.head()[0]
}
pub fn read_item(index: u8) -> u8 {
    let inner = Rows { data: vec![11u8, 23], length: 2 };
    let layer = Layer { inner, marker: std::marker::PhantomData };
    held(&layer, index)
}
pub fn patch(layer: &mut Layer<Vec<u8>, u32>, x: u8, pos: usize) -> u8 {
    if let Some(slot) = layer.at(pos) { *slot = x; }
    layer.inner.data[1]
}
pub fn indexed(x: u8, pos: u8) -> u8 {
    let inner = Rows { data: vec![11u8, 23], length: 2 };
    let mut layer = Layer { inner, marker: std::marker::PhantomData };
    patch(&mut layer, x, pos as usize)
}
pub fn trim(layer: &mut Layer<Vec<u8>, u32>, x: u8) -> usize {
    let part = layer.cut();
    part[0] = x;
    layer.scan().len()
}
pub fn cropped(x: u8) -> u32 {
    let inner = Rows { data: vec![1u8, 2], length: 1 + (x % 2) as u32 };
    let mut layer = Layer { inner, marker: std::marker::PhantomData };
    let length = trim(&mut layer, x);
    (length as u32) * 1000 + layer.inner.data[0] as u32 + layer.inner.data[1] as u32
}
impl<B> Rows<B> {
    pub fn checked<P: Unit>(&mut self) -> Result<Layer<&mut [P::Elem], P>, u32>
    where B: AsMut<[P::Elem]> {
        if self.length > P::LIMIT { return Err(1); }
        let slice = self.data.as_mut();
        if slice.len() < self.length as usize { return Err(2); }
        Ok(Layer {
            inner: Rows { data: slice, length: self.length },
            marker: std::marker::PhantomData,
        })
    }
}
pub fn modify(rows: &mut Rows<Vec<u8>>, x: u8) -> u32 {
    if let Ok(layer) = rows.checked::<u32>() {
        layer.inner.data[0] = x;
        return layer.inner.length;
    }
    33
}
pub fn nested(n: u32) -> u32 {
    let mut rows = Rows { data: vec![3u8, 7], length: n };
    let size = modify(&mut rows, 15);
    size * 100 + rows.data[0] as u32
}
pub struct Frame<P: Format, B> { items: B, count: u32, marker: std::marker::PhantomData<P> }
impl<P: Format, B: Deref<Target = [P::Elem]>> Frame<P, B> {
    fn amount(count: u32) -> Option<usize> {
        if count > 10 { None } else { Some(count as usize) }
    }
    pub fn clip(&mut self) -> &mut [P::Elem] where B: DerefMut {
        let n = Self::amount(self.count).unwrap();
        &mut self.items[..n]
    }
    pub fn advance(&mut self) -> u32 {
        self.count += 1;
        self.count
    }
    pub fn project(&mut self) -> Rows<&mut [P::Elem]> where B: DerefMut {
        let length = self.advance();
        Rows { data: self.items.as_mut(), length }
    }
    pub fn projected(&mut self) -> Layer<&mut [P::Elem], P> where B: DerefMut {
        self.project().validate_mut().expect("invalid count")
    }
    pub fn optional(&mut self) -> Option<Layer<&mut [P::Elem], P>> where B: DerefMut {
        Some(self.projected())
    }
}
impl<B> Rows<B> {
    pub fn validate_mut<P: Format>(mut self) -> Result<Layer<B, P>, u32>
    where B: AsMut<[P::Elem]> {
        if self.data.as_mut().len() < self.length as usize { return Err(2); }
        Ok(Layer {
            inner: Rows { data: self.data, length: self.length },
            marker: std::marker::PhantomData,
        })
    }
}
pub fn chain(src: &mut Frame<u32, Vec<u8>>, x: u8) -> u32 {
    let result = src.projected();
    result.inner.data[0] = x;
    result.inner.length
}
pub fn chained(x: u8) -> u32 {
    let mut src = Frame { items: vec![2u8, 3], count: 0, marker: std::marker::PhantomData };
    let length = chain(&mut src, x);
    1000 * src.count + 500 * length + src.items[0] as u32
}
pub fn optional_write(src: &mut Frame<u32, Vec<u8>>, x: u8) -> u32 {
    if let Some(view) = src.optional() {
        view.inner.data[1] = x;
    }
    1000 * src.count + src.items[1] as u32
}
pub fn optional_call(x: u8) -> u32 {
    let mut src = Frame { items: vec![2u8, 3], count: 0, marker: std::marker::PhantomData };
    optional_write(&mut src, x)
}
pub fn write(src: &mut Frame<u32, Vec<u8>>, x: u8) -> u32 {
    let r = src.project();
    r.data[0] = x;
    r.length
}
pub fn clip_call(src: &mut Frame<u32, Vec<u8>>, x: u8) -> usize {
    let part = src.clip();
    if !part.is_empty() { part[0] = x; }
    part.len()
}
pub trait Restricted {}
impl Restricted for Other {}
impl<B: Restricted> Rows<B> {
    pub fn restricted<T>(&mut self) -> Rows<&mut [T]> where B: AsMut<[T]> {
        Rows { data: self.data.as_mut(), length: self.length }
    }
}

pub trait Format: Copy { type Elem: Copy; fn limit() -> u32; }
impl Format for u32 { type Elem = u8; fn limit() -> u32 { 10 } }
impl<B> Rows<B> {
    pub fn lend_read<P: Format>(&self) -> Result<Layer<&[P::Elem], P>, u32>
    where B: AsRef<[P::Elem]> {
        Rows { data: self.data.as_ref(), length: self.length }.validate()
    }
    pub fn validate<P: Format>(self) -> Result<Layer<B, P>, u32>
    where B: AsRef<[P::Elem]> {
        if self.length > P::limit() { return Err(1); }
        if self.data.as_ref().len() < self.length as usize { return Err(2); }
        Ok(Layer { inner: self, marker: std::marker::PhantomData })
    }
}
pub fn inspect(rows: &Rows<Vec<u8>>) -> u32 {
    if let Ok(layer) = rows.lend_read::<u32>() {
        return layer.inner.data[0] as u32;
    }
    42
}
pub fn reading(n: u32) -> u32 {
    inspect(&Rows { data: vec![7u8, 8], length: n })
}
"""

DIRECT = r"""namespace baport

test "views keep the original storage" {
    let rows = Rows<Vec<u32>> { data: [1u32, 2u32], length: 2u32 }
    let lent = Rows_B__lend<u32>(mut rows)
    lent.data[0] = 7
    assert rows.data[0] == 7
    let read = Rows_B__read<u32>(rows)
    assert read.length == 2
    assert read.data[0] == 7
    let borrowed = Rows_B__lend__std__vec__Vec_u32__u32(mut rows)
    borrowed.data[1] = 8
    assert Rows_B__read__std__vec__Vec_u32__u32(rows).data[1] == 8
    let part = Rows_B__slice_mut<u32>(mut rows)
    part[0] = 11
    assert Rows_B__slice<u32>(rows)[0] == 11
    let concrete = Rows_B__slice_mut__std__vec__Vec_u32__u32(mut rows)
    concrete[1] = 13
    assert Rows_B__slice__std__vec__Vec_u32__u32(rows)[1] == 13
    set<u32>(mut rows, move 17u32)
    assert rows.data[0] == 17
    set__u32(mut rows, 19)
    assert rows.data[0] == 19
    assert run(mut rows, 23) == 23
    assert raw(mut rows, 29) == 29
    assert wrapper(mut rows, 31) == 31
    assert rows.data[0] == 31
    assert rows.data[1] == 13
    let empty = Rows<Vec<u32>> { data: [], length: 0u32 }
    assert Rows_B__lend<u32>(mut empty).data.len() == 0
    assert apply(mut empty, 3) == 0
    let short = Rows<Vec<u32>> { data: [1u32, 2u32], length: 1u32 }
    if Rows_B__prefix_mut<u32>(mut short) is .Some(part) { part[0] = 3u32 }
    if Rows_B__prefix<u32>(short) is .Some(read_part) {
        assert read_part.len() == 1
        assert read_part[0] == 3
    } else { assert false }
    if Rows_B__prefix_mut__std__vec__Vec_u32__u32(mut short) is .Some(segment) { segment[0] = 5u32 }
    if Rows_B__prefix__std__vec__Vec_u32__u32(short) is .Some(prefix) {
        assert prefix[0] == 5
    } else { assert false }
    assert apply(mut short, 9) == 1
    assert short.data[0] == 9
    assert short.data[1] == 2
    assert bounded(0) == 10
    assert bounded(2) == 220
    assert bounded(3) == 9910
    assert bounded(11) == 9910
    if Rows_B__cell<u32>(mut rows, 1u64) is .Some(cell) { cell[0] = 42u32 }
    assert rows.data[1] == 42
    if Rows_B__cell__std__vec__Vec_u32__u32(mut rows, 0u64) is .Some(item) { item[0] = 47u32 }
    assert rows.data[0] == 47
    replace<u32>(mut rows, 0u64, move 51u32)
    replace__u32(mut rows, 1u64, 53u32)
    replace__u32(mut rows, 2u64, 55u32)
    replace__u32(mut rows, 99u64, 56u32)
    assert rows.data[0] == 51
    assert rows.data[1] == 53
    assert rows.length == 8
    assert update(0) == 763
    assert update(3) == 563
    let src = Frame<u32, Vec<u8>> { items: [1u8, 2u8], count: 1, marker: () }
    let limited = Frame_P__B__clip<u8, u32>(mut src)
    assert limited.len() == 1
    limited[0] = 11
    assert src.items[0] == 11
    let bound = Frame_P__B__clip__u32_std__vec__Vec_u8_(mut src)
    bound[0] = 13
    assert src.items[0] == 13
    assert clip_call(mut src, 15) == 1
    assert src.items[0] == 15
    assert src.items[1] == 2
    let first = Frame_P__B__project<u8, u32>(mut src)
    assert first.length == 2
    first.data[0] = 19
    assert src.items[0] == 19
    let second = Frame_P__B__project__u32_std__vec__Vec_u8_(mut src)
    assert second.length == 3
    second.data[0] = 23
    assert src.items[0] == 23
    assert write(mut src, 66) == 4
    assert src.items[0] == 66
    assert src.count == 4
    src.count = 0
    let a = Frame_P__B__projected<u8, u32>(mut src)
    a.inner.data[0] = 21
    assert src.items[0] == 21
    assert src.count == 1
    let b = Frame_P__B__projected__u32_std__vec__Vec_u8_(mut src)
    b.inner.data[0] = 23
    assert src.items[0] == 23
    assert src.count == 2
    src.count = 0
    assert chain(mut src, 42) == 1
    assert src.items[0] == 42
    assert chained(9) == 1509
    src.count = 0
    if Frame_P__B__optional<u8, u32>(mut src) is .Some(view) {
        view.inner.data[1] = 33
    } else { assert false }
    assert src.items[1] == 33
    if Frame_P__B__optional__u32_std__vec__Vec_u8_(mut src) is .Some(view) {
        view.inner.data[1] = 35
    } else { assert false }
    assert src.items[1] == 35
    assert src.count == 2
    src.count = 0
    assert optional_write(mut src, 37) == 1037
    assert optional_call(41) == 1041
    let storage = Rows<Vec<u8>> { data: [9u8, 11u8], length: 1 }
    if Rows_B__at_limit<u8>(storage) is .Some(value) {
        assert value == 11
    } else { assert false }
    if Rows_B__at_limit__std__vec__Vec_u8__u8(storage) is .Some(value) {
        assert value == 11
    } else { assert false }
    assert probe(storage) == 11
    assert probe_at(2) == 5
    assert probe_at(3) == 0
    assert probe_at(11) == 0
    if Rows_B__checked<u8, u32>(mut storage) is .Ok(layer) {
        assert layer.inner.length == 1
        assert layer.inner.data.len() == 2
        layer.inner.data[0] = 21
    } else { assert false }
    assert storage.data[0] == 21
    if Rows_B__checked__std__vec__Vec_u8__u32(mut storage) is .Ok(concrete_layer) {
        concrete_layer.inner.data[1] = 23
    } else { assert false }
    assert storage.data[1] == 23
    assert modify(mut storage, 25u8) == 1
    assert storage.data[0] == 25
    if Rows_B__lend_read<u8, u32>(storage) is .Ok(shared) {
        assert shared.inner.data[0] == 25u8
    } else { assert false }
    if Rows_B__lend_read__std__vec__Vec_u8__u32(storage) is .Ok(concrete) {
        assert concrete.inner.data[1] == 23u8
    } else { assert false }
    assert inspect(storage) == 25u32
    let shared_input = Rows<[u8]> { data: storage.data[..], length: 1 }
    if Rows_B__validate<u8, u32>(move shared_input) is .Ok(accepted) {
        assert accepted.inner.data[0] == 25u8
    } else { assert false }
    storage.length = 3
    if Rows_B__lend_read<u8, u32>(storage) is .Err(short_read) {
        assert short_read == 2u32
    } else { assert false }
    if Rows_B__checked<u8, u32>(mut storage) is .Err(short_error) {
        assert short_error == 2
    } else { assert false }
    storage.length = 11
    if Rows_B__lend_read__std__vec__Vec_u8__u32(storage) is .Err(invalid) {
        assert invalid == 1u32
    } else { assert false }
    if Rows_B__checked__std__vec__Vec_u8__u32(mut storage) is .Err(limit_error) {
        assert limit_error == 1
    } else { assert false }
    assert nested(1) == 115
    assert nested(11) == 3303
    let data = Rows<Vec<u8>> { data: [7u8, 8u8], length: 1 }
    let outer = Layer<Vec<u8>, u32> { inner: data, marker: () }
    let cropped = Layer_B__P__cut<u8, u32>(mut outer)
    assert cropped.len() == 1
    cropped[0] = 11
    assert Layer_B__P__scan<u8, u32>(outer)[0] == 11
    let sliced = Layer_B__P__cut__std__vec__Vec_u8__u32(mut outer)
    sliced[0] = 13
    assert Layer_B__P__scan__std__vec__Vec_u8__u32(outer)[0] == 13
    assert trim(mut outer, 17) == 1
    assert outer.inner.data[0] == 17
    assert outer.inner.data[1] == 8
    assert Layer_B__P__head<u8, u32>(outer).len() == 1
    assert Layer_B__P__head__std__vec__Vec_u8__u32(outer)[0] == 17
    if Layer_B__P__item<u8, u32>(outer, 0) is .Some(item) {
        assert item == 17
    } else { assert false }
    if Layer_B__P__item__std__vec__Vec_u8__u32(outer, 1) is .Some(bad) { assert false }
    assert held(outer, 1) == 17
    assert read_item(1) == 23
    assert read_item(2) == 11
    if Layer_B__P__at<u8, u32>(mut outer, 0) is .Some(slot) {
        slot[0] = 29
    } else { assert false }
    assert outer.inner.data[1] == 29
    if Layer_B__P__at__std__vec__Vec_u8__u32(mut outer, 0) is .Some(slot) {
        slot[0] = 31
    } else { assert false }
    assert outer.inner.data[1] == 31
    assert patch(mut outer, 37, 0) == 37
    assert indexed(41, 0) == 41
    assert indexed(41, 1) == 23
    assert indexed(41, 2) == 23
}
"""

CHAIN_CONFLICT = r"""namespace baport
test "a validated view precludes a new loan" {
    let frame = Frame<u32, Vec<u8>> { items: [1u8, 2u8], count: 0, marker: () }
    let view = Frame_P__B__projected<u8, u32>(mut frame)
    let other = Frame_P__B__project<u8, u32>(mut frame)
    view.inner.data[0] = 7
    other.data[1] = 9
}
"""

SHARED_CONFLICT = r"""namespace baport
test "shared view through move blocks writes" {
    let rows = Rows<Vec<u8>> { data: [1u8, 2u8], length: 2 }
    if Rows_B__lend_read<u8, u32>(rows) is .Ok(view) {
        rows.data[0] = 3u8
        assert view.inner.data[0] == 1u8
    }
}
"""

CONFLICT = r"""namespace baport

test "overlapping mutable loans" {
    let rows = Rows<Vec<u32>> { data: [1u32, 2u32], length: 2u32 }
    let first = Rows_B__lend<u32>(mut rows)
    let second = Rows_B__slice_mut<u32>(mut rows)
    first.data[0] = 7
    second[1] = 9
}
"""

OPTION_CONFLICT = r"""namespace baport

test "optional view precludes a second loan" {
    let rows = Rows<Vec<u32>> { data: [1u32, 2u32], length: 2u32 }
    if Rows_B__prefix_mut<u32>(mut rows) is .Some(first) {
        let second = Rows_B__slice_mut<u32>(mut rows)
        first[0] = 7
        second[1] = 9
    }
}
"""


RESULT_CONFLICT = r"""namespace baport

test "nested view precludes a second loan" {
    let rows = Rows<Vec<u8>> { data: [1u8, 2u8], length: 2u32 }
    if Rows_B__checked<u8, u32>(mut rows) is .Ok(layer) {
        let second = Rows_B__slice_mut<u8>(mut rows)
        layer.inner.data[0] = 7
        second[1] = 9
    }
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class FieldSliceViews(unittest.TestCase):
    def test_lent_slice_and_holder(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "128"],
                           check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({
                "compare", "update", "bounded", "nested", "cropped", "reading", "indexed",
                "chained", "optional_call", "read_item", "probe_at",
            }, set(report["verified_symbols"]))
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {
                "opaque": "unproven slice container",
                "indirect": "unproven slice container",
                "unknown": "unproven slice container",
                "Rows_B__restricted": "escaping borrow",
                "Layer_B__P__guarded": "generic trait operation argument",
            })
            generated = "\n".join(path.read_text() for path in port.glob("*.blood"))
            self.assertIn("State_T__U__input<T, U>", generated)
            self.assertIn("Rows_B__lend<T>(mut this: Rows<Vec<T>>) -> Rows<[T]> from { this }", generated)
            self.assertIn("Rows_B__slice<T>(this: Rows<Vec<T>>) -> [T] from { this }", generated)
            self.assertIn("Rows_B__at_limit<T: Copy>(this: Rows<Vec<T>>) -> Option<T> from { this }", generated)
            self.assertIn("Rows_B__cell<T>(mut this: Rows<Vec<T>>, pos: u64) -> Option<[T]> from { this }", generated)
            self.assertNotIn("this.data.clone()", generated)
            self.assertNotIn(".to_vec()", generated)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])

            direct = port / "direct_test.blood"
            direct.write_text(DIRECT)
            command = ["blood", "test", "--engine", "native", "direct_test.blood"]
            result = subprocess.run(command, cwd=port, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    let mut src = Frame::<u32, _> { items: vec![1u8, 2], count: 2, marker: std::marker::PhantomData };
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = src.projected();
    }));
    assert!(failed.is_err());
    assert_eq!(src.count, 3);
    for count in [0, 1, 3, 11] {
        let result = std::panic::catch_unwind(|| {
            let mut src = Frame { items: vec![1u8, 2], count, marker: std::marker::PhantomData };
            (clip_call(&mut src, 15), src.items[0], src.items[1])
        });
        match count {
            0 => assert_eq!(result.unwrap(), (0, 1, 2)),
            1 => assert_eq!(result.unwrap(), (1, 15, 2)),
            _ => assert!(result.is_err()),
        }
    }
}
""")
            subprocess.run(["rustc", "--edition=2024", oracle, "-o", root / "check"], check=True)
            subprocess.run([root / "check"], check=True, stderr=subprocess.PIPE)
            oracle.write_text(SOURCE + r"""
fn main() {
    let mut rows = Rows { data: vec![1u8, 2], length: 2 };
    if let Ok(view) = rows.lend_read::<u32>() {
        let other = rows.slice_mut::<u8>();
        other[0] = 3;
        assert_eq!(view.inner.data[0], 1);
    }
}
""")
            rejected = subprocess.run(["rustc", "--edition=2024", oracle, "-o", root / "check"],
                                      text=True, capture_output=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("E0502", rejected.stderr)
            for count, reason in [(3, "bounds_check"), (11, "assertion_failed")]:
                direct.write_text(f"""namespace baport
test "invalid length" {{
    let src = Frame<u32, Vec<u8>> {{ items: [1u8, 2u8], count: {count}, marker: () }}
    let part = Frame_P__B__clip<u8, u32>(mut src)
    assert part.len() == {count}
}}
""")
                result = subprocess.run(command, cwd=port, env=env, text=True,
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn(f"blood trap: {reason} in baport:baport.Frame_P__B__clip", result.stdout)

            direct.write_text("""namespace baport
test "invalid view" {
    let src = Frame<u32, Vec<u8>> { items: [1u8, 2u8], count: 2, marker: () }
    let view = Frame_P__B__projected<u8, u32>(mut src)
    assert view.inner.length == 3
}
""")
            result = subprocess.run(command, cwd=port, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("blood trap: assertion_failed in baport:baport.Frame_P__B__projected", result.stdout)
            for conflict in (CONFLICT, OPTION_CONFLICT, RESULT_CONFLICT, SHARED_CONFLICT, CHAIN_CONFLICT):
                direct.write_text(conflict)
                result = subprocess.run(command, cwd=port, env=env, text=True,
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("live_view", result.stdout)
