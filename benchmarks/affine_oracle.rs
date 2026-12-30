//! Runtime oracle for affine generic constructors in itertools and serde_json.
//! Run as a small Cargo binary depending on the pinned crates; its stdout is a
//! Blood test file appended to the generated packages.

use itertools::Itertools;

#[derive(Clone, Copy, Debug)]
struct ProbeIter {
    values: [i32; 4],
    at: usize,
}

impl Iterator for ProbeIter {
    type Item = i32;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

#[derive(Clone, Copy, Debug)]
struct DoubleProbeIter {
    values: [i32; 4],
    front: usize,
    back: usize,
}

impl Iterator for DoubleProbeIter {
    type Item = i32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        let value = self.values[self.front];
        self.front += 1;
        Some(value)
    }
}

impl DoubleEndedIterator for DoubleProbeIter {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back -= 1;
        Some(self.values[self.back])
    }
}

fn double_probe(values: [i32; 4], front: usize, back: usize) -> DoubleProbeIter {
    DoubleProbeIter {
        values,
        front,
        back,
    }
}

#[derive(Clone, Debug)]
struct NonCopyProbe {
    values: Vec<u8>,
    at: usize,
}

impl Iterator for NonCopyProbe {
    type Item = u8;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

fn noncopy_probe(first: u8) -> NonCopyProbe {
    NonCopyProbe {
        values: vec![first, first + 1, first + 2],
        at: 0,
    }
}

fn probe(first: i32) -> ProbeIter {
    ProbeIter {
        values: [first, first + 1, first + 2, first + 3],
        at: 0,
    }
}

fn probe_values(values: [i32; 4], at: usize) -> ProbeIter {
    ProbeIter { values, at }
}

#[derive(Clone, Copy, Debug)]
struct U8ProbeIter {
    values: [u8; 4],
    at: usize,
}

impl Iterator for U8ProbeIter {
    type Item = u8;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

fn u8_probe(values: [u8; 4], at: usize) -> U8ProbeIter {
    U8ProbeIter { values, at }
}

fn prelude() {
    println!("namespace baport\n");
    println!("@derive(Copy)\npub struct AffineProbeIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct AffinePairIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct AffineU8Iter {{ values: [u8; 4], at: u32 }}");
    println!(
        "@derive(Copy)\npub struct AffineDoubleIter {{ values: [i32; 4], front: u32, back: u32 }}"
    );
    println!("@derive(Copy)\npub struct AffineLongIter {{ values: [i32; 16], at: u32 }}");
    println!("pub struct AffineToken {{ value: u32 }}");
    println!("@derive(Copy)\npub struct AffineMakeIter {{ at: u32 }}");
    println!("pub struct AffineNonCopyIter {{ values: Vec<u8>, at: u32 }}");
    println!("@derive(Copy)\npub struct AffineUnitFn {{  }}");
    println!("@derive(Copy)\npub struct AffineHasher {{ seed: u64 }}");
    for name in ["AffineProbeIter", "AffinePairIter", "AffineU8Iter", "AffineDoubleIter", "AffineLongIter", "AffineMakeIter", "AffineUnitFn", "AffineHasher"] {
        println!("impl BaTrait_std_clone_Clone for {name} {{ fn clone_op(arg0: Self) -> Self {{ arg0 }} }}");
    }
    println!("impl BaTrait_Itertools<i32> for AffineProbeIter {{  }}");
    for (name, item, left) in [
        ("AffineProbeIter", "i32", "4u32 - arg0.at"),
        ("AffineU8Iter", "u8", "4u32 - arg0.at"),
        ("AffinePairIter", "((i32, i32), i32)", "0u32"),
        ("AffineDoubleIter", "i32", "arg0.back - arg0.front"),
        ("AffineLongIter", "i32", "16u32 - arg0.at"),
        ("AffineMakeIter", "AffineToken", "16u32 - arg0.at"),
    ] {
        iterator_witness(name, item, left);
    }
    println!("impl BaTrait_Itertools<u8> for AffineNonCopyIter {{  }}");
    println!("fn affine_probe_max(move arg0: AffineProbeIter) -> Option<i32> {{");
    println!("    let best = 0\n    let seen = false");
    println!("    while arg0.at < 4 {{");
    println!("        let v = arg0.values[arg0.at]\n        arg0.at = arg0.at + 1");
    println!("        if !seen || v > best {{ best = v\n            seen = true\n        }}");
    println!("    }}");
    println!("    if seen {{ Option<i32>.Some(best) }} else {{ Option<i32>.None }}\n}}");
    println!("fn affine_probe_min(move arg0: AffineProbeIter) -> Option<i32> {{");
    println!("    let best = 0\n    let seen = false");
    println!("    while arg0.at < 4 {{");
    println!("        let v = arg0.values[arg0.at]\n        arg0.at = arg0.at + 1");
    println!("        if !seen || v < best {{ best = v\n            seen = true\n        }}");
    println!("    }}");
    println!("    if seen {{ Option<i32>.Some(best) }} else {{ Option<i32>.None }}\n}}");
    println!("impl BaTrait_std_iter_IntoIterator<i32, AffineProbeIter> for AffineProbeIter {{");
    println!("    fn into_iter(move arg0: Self) -> AffineProbeIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineProbeIter) -> Ext_std__iter__Enumerate<AffineProbeIter> {{");
    println!(
        "        Ext_std__iter__Enumerate<AffineProbeIter> {{ iter: arg0, count: 0 }}\n    }}"
    );
    println!("    fn into_iter_fuse(move arg0: AffineProbeIter) -> Ext_std__iter__Fuse<AffineProbeIter> {{");
    println!("        Ext_std__iter__Fuse<AffineProbeIter> {{ iter: Option<AffineProbeIter>.Some(arg0) }}\n    }}");
    into_iter_intersperse_witness("AffineProbeIter", "i32");
    println!("    fn into_iter_max(move arg0: AffineProbeIter) -> Option<i32> {{ affine_probe_max(move arg0) }}");
    println!("    fn into_iter_min(move arg0: AffineProbeIter) -> Option<i32> {{ affine_probe_min(move arg0) }}");
    println!("    fn into_iter_rev(move arg0: AffineProbeIter) -> Ext_std__iter__Rev<AffineProbeIter> {{");
    println!("        Ext_std__iter__Rev<AffineProbeIter> {{ iter: arg0 }}\n    }}");
    println!(
        "{}",
        r##"    fn into_iter_next(mut arg0: AffineProbeIter) -> Option<i32> {"##
    );
    println!(
        "{}",
        r##"        if arg0.at < 4 { let value = arg0.values[arg0.at]"##
    );
    println!("{}", r##"            arg0.at = arg0.at + 1"##);
    println!("{}", r##"            Option<i32>.Some(value)"##);
    println!("{}", r##"        } else { Option<i32>.None }"##);
    println!("{}", r##"    }"##);
    println!("}}");
    println!("impl BaTrait_std_iter_IntoIterator<((i32, i32), i32), AffinePairIter> for AffinePairIter {{");
    println!("    fn into_iter(move arg0: Self) -> AffinePairIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffinePairIter) -> Ext_std__iter__Enumerate<AffinePairIter> {{");
    println!("        Ext_std__iter__Enumerate<AffinePairIter> {{ iter: arg0, count: 0 }}\n    }}");
    println!("    fn into_iter_fuse(move arg0: AffinePairIter) -> Ext_std__iter__Fuse<AffinePairIter> {{");
    println!("        Ext_std__iter__Fuse<AffinePairIter> {{ iter: Option<AffinePairIter>.Some(arg0) }}\n    }}");
    into_iter_intersperse_witness("AffinePairIter", "((i32, i32), i32)");
    println!("    fn into_iter_max(move _arg0: AffinePairIter) -> Option<((i32, i32), i32)> {{ assert false }}");
    println!("    fn into_iter_min(move _arg0: AffinePairIter) -> Option<((i32, i32), i32)> {{ assert false }}");
    println!(
        "    fn into_iter_rev(move arg0: AffinePairIter) -> Ext_std__iter__Rev<AffinePairIter> {{"
    );
    println!("        Ext_std__iter__Rev<AffinePairIter> {{ iter: arg0 }}\n    }}");
    println!(
        "{}",
        r##"    fn into_iter_next(mut _arg0: AffinePairIter) -> Option<((i32, i32), i32)> { Option<((i32, i32), i32)>.None }"##
    );
    println!("}}");
    println!("impl BaTrait_std_iter_IntoIterator<i32, AffineDoubleIter> for AffineDoubleIter {{");
    println!("    fn into_iter(move arg0: Self) -> AffineDoubleIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineDoubleIter) -> Ext_std__iter__Enumerate<AffineDoubleIter> {{");
    println!(
        "        Ext_std__iter__Enumerate<AffineDoubleIter> {{ iter: arg0, count: 0 }}\n    }}"
    );
    println!("    fn into_iter_fuse(move arg0: AffineDoubleIter) -> Ext_std__iter__Fuse<AffineDoubleIter> {{");
    println!("        Ext_std__iter__Fuse<AffineDoubleIter> {{ iter: Option<AffineDoubleIter>.Some(arg0) }}\n    }}");
    into_iter_intersperse_witness("AffineDoubleIter", "i32");
    println!(
        "    fn into_iter_max(move _arg0: AffineDoubleIter) -> Option<i32> {{ assert false }}"
    );
    println!(
        "    fn into_iter_min(move _arg0: AffineDoubleIter) -> Option<i32> {{ assert false }}"
    );
    println!("    fn into_iter_rev(move arg0: AffineDoubleIter) -> Ext_std__iter__Rev<AffineDoubleIter> {{");
    println!("        Ext_std__iter__Rev<AffineDoubleIter> {{ iter: arg0 }}\n    }}");
    println!(
        "{}",
        r##"    fn into_iter_next(mut arg0: AffineDoubleIter) -> Option<i32> {"##
    );
    println!(
        "{}",
        r##"        if arg0.front < arg0.back { let value = arg0.values[arg0.front]"##
    );
    println!("{}", r##"            arg0.front = arg0.front + 1"##);
    println!("{}", r##"            Option<i32>.Some(value)"##);
    println!("{}", r##"        } else { Option<i32>.None }"##);
    println!("{}", r##"    }"##);
    println!("}}");
    println!("fn affine_u8_max(move arg0: AffineU8Iter) -> Option<u8> {{");
    println!("    let best = 0\n    let seen = false");
    println!("    while arg0.at < 4 {{");
    println!("        let v = arg0.values[arg0.at]\n        arg0.at = arg0.at + 1");
    println!("        if !seen || v > best {{ best = v\n            seen = true\n        }}");
    println!("    }}");
    println!("    if seen {{ Option<u8>.Some(best) }} else {{ Option<u8>.None }}\n}}");
    println!("fn affine_u8_min(move arg0: AffineU8Iter) -> Option<u8> {{");
    println!("    let best = 0\n    let seen = false");
    println!("    while arg0.at < 4 {{");
    println!("        let v = arg0.values[arg0.at]\n        arg0.at = arg0.at + 1");
    println!("        if !seen || v < best {{ best = v\n            seen = true\n        }}");
    println!("    }}");
    println!("    if seen {{ Option<u8>.Some(best) }} else {{ Option<u8>.None }}\n}}");
    println!("impl BaTrait_std_iter_IntoIterator<u8, AffineU8Iter> for AffineU8Iter {{");
    println!("    fn into_iter(move arg0: Self) -> AffineU8Iter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineU8Iter) -> Ext_std__iter__Enumerate<AffineU8Iter> {{");
    println!("        Ext_std__iter__Enumerate<AffineU8Iter> {{ iter: arg0, count: 0 }}\n    }}");
    println!(
        "    fn into_iter_fuse(move arg0: AffineU8Iter) -> Ext_std__iter__Fuse<AffineU8Iter> {{"
    );
    println!("        Ext_std__iter__Fuse<AffineU8Iter> {{ iter: Option<AffineU8Iter>.Some(arg0) }}\n    }}");
    into_iter_intersperse_witness("AffineU8Iter", "u8");
    println!("    fn into_iter_max(move arg0: AffineU8Iter) -> Option<u8> {{ affine_u8_max(move arg0) }}");
    println!("    fn into_iter_min(move arg0: AffineU8Iter) -> Option<u8> {{ affine_u8_min(move arg0) }}");
    println!(
        "    fn into_iter_rev(move arg0: AffineU8Iter) -> Ext_std__iter__Rev<AffineU8Iter> {{"
    );
    println!("        Ext_std__iter__Rev<AffineU8Iter> {{ iter: arg0 }}\n    }}");
    println!(
        "{}",
        r##"    fn into_iter_next(mut arg0: AffineU8Iter) -> Option<u8> {"##
    );
    println!(
        "{}",
        r##"        if arg0.at < 4 { let value = arg0.values[arg0.at]"##
    );
    println!("{}", r##"            arg0.at = arg0.at + 1"##);
    println!("{}", r##"            Option<u8>.Some(value)"##);
    println!("{}", r##"        } else { Option<u8>.None }"##);
    println!("{}", r##"    }"##);
    println!("}}");
    println!(
        "{}",
        r##"impl BaTrait_std_iter_IntoIterator<i32, AffineLongIter> for AffineLongIter {"##
    );
    println!(
        "{}",
        r##"    fn into_iter(move arg0: Self) -> AffineLongIter { arg0 }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_enumerate(move arg0: AffineLongIter) -> Ext_std__iter__Enumerate<AffineLongIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Enumerate<AffineLongIter> { iter: arg0, count: 0 }"##
    );
    println!("{}", r##"    }"##);
    println!(
        "{}",
        r##"    fn into_iter_fuse(move arg0: AffineLongIter) -> Ext_std__iter__Fuse<AffineLongIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Fuse<AffineLongIter> { iter: Option<AffineLongIter>.Some(arg0) }"##
    );
    println!("{}", r##"    }"##);
    into_iter_intersperse_witness("AffineLongIter", "i32");
    println!(
        "{}",
        r##"    fn into_iter_max(move _arg0: AffineLongIter) -> Option<i32> { assert false }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_min(move _arg0: AffineLongIter) -> Option<i32> { assert false }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_next(mut arg0: AffineLongIter) -> Option<i32> {"##
    );
    println!(
        "{}",
        r##"        if arg0.at < 16 { let value = arg0.values[arg0.at]"##
    );
    println!("{}", r##"            arg0.at = arg0.at + 1"##);
    println!("{}", r##"            Option<i32>.Some(value)"##);
    println!("{}", r##"        } else { Option<i32>.None }"##);
    println!("{}", r##"    }"##);
    println!(
        "{}",
        r##"    fn into_iter_rev(move arg0: AffineLongIter) -> Ext_std__iter__Rev<AffineLongIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Rev<AffineLongIter> { iter: arg0 }"##
    );
    println!("{}", r##"    }"##);
    println!("{}", r##"}"##);
    println!(
        "{}",
        r##"impl BaTrait_std_iter_IntoIterator<AffineToken, AffineMakeIter> for AffineMakeIter {"##
    );
    println!(
        "{}",
        r##"    fn into_iter(move arg0: Self) -> AffineMakeIter { arg0 }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_enumerate(move arg0: AffineMakeIter) -> Ext_std__iter__Enumerate<AffineMakeIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Enumerate<AffineMakeIter> { iter: arg0, count: 0 }"##
    );
    println!("{}", r##"    }"##);
    println!(
        "{}",
        r##"    fn into_iter_fuse(move arg0: AffineMakeIter) -> Ext_std__iter__Fuse<AffineMakeIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Fuse<AffineMakeIter> { iter: Option<AffineMakeIter>.Some(arg0) }"##
    );
    println!("{}", r##"    }"##);
    into_iter_intersperse_witness("AffineMakeIter", "AffineToken");
    println!(
        "{}",
        r##"    fn into_iter_max(move _arg0: AffineMakeIter) -> Option<AffineToken> { assert false }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_min(move _arg0: AffineMakeIter) -> Option<AffineToken> { assert false }"##
    );
    println!(
        "{}",
        r##"    fn into_iter_next(mut arg0: AffineMakeIter) -> Option<AffineToken> {"##
    );
    println!("{}", r##"        if arg0.at < 16 { let value = arg0.at"##);
    println!("{}", r##"            arg0.at = arg0.at + 1"##);
    println!(
        "{}",
        r##"            Option<AffineToken>.Some(AffineToken { value: value })"##
    );
    println!("{}", r##"        } else { Option<AffineToken>.None }"##);
    println!("{}", r##"    }"##);
    println!(
        "{}",
        r##"    fn into_iter_rev(move arg0: AffineMakeIter) -> Ext_std__iter__Rev<AffineMakeIter> {"##
    );
    println!(
        "{}",
        r##"        Ext_std__iter__Rev<AffineMakeIter> { iter: arg0 }"##
    );
    println!("{}", r##"    }"##);
    println!("{}", r##"}"##);
    println!("impl BaTrait_std_hash_BuildHasher<AffineHasher> for AffineHasher {{  }}");
    println!("fn affine_probe(first: i32) -> AffineProbeIter {{ AffineProbeIter {{ values: [first, first + 1, first + 2, first + 3], at: 0 }} }}");
    println!("fn affine_probe_values(values: [i32; 4], at: u32) -> AffineProbeIter {{ AffineProbeIter {{ values: values, at: at }} }}");
    println!("fn affine_u8_values(values: [u8; 4], at: u32) -> AffineU8Iter {{ AffineU8Iter {{ values: values, at: at }} }}");
    println!("fn affine_double_values(values: [i32; 4], front: u32, back: u32) -> AffineDoubleIter {{ AffineDoubleIter {{ values: values, front: front, back: back }} }}");
    println!("fn affine_long_values(values: [i32; 16], at: u32) -> AffineLongIter {{ AffineLongIter {{ values: values, at: at }} }}");
    println!("fn affine_pair_probe(first: i32) -> AffinePairIter {{ AffinePairIter {{ values: [first, first + 1, first + 2, first + 3], at: 0 }} }}");
    println!("fn affine_noncopy(first: u8) -> AffineNonCopyIter {{ AffineNonCopyIter {{ values: [first, first + 1, first + 2], at: 0 }} }}");
}

pub fn itertools_affine_constructors() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::BuildHasherDefault;

    prelude();
    let mut mapped = probe(3).map_into::<i64>();
    assert_eq!(mapped.next(), Some(3i64));
    let mut oked = probe(4).map(Ok::<i32, bool>).map_ok(|x| x as i64 + 1);
    assert_eq!(oked.next(), Some(Ok(5i64)));
    let mut updated = probe(5).update(|x| *x += 1);
    assert_eq!(updated.next(), Some(6));
    let mut nc_mapped = noncopy_probe(7).map_into::<u64>();
    assert_eq!(nc_mapped.next(), Some(7u64));
    let mut nc_updated = noncopy_probe(8).update(|x| *x += 2);
    assert_eq!(nc_updated.next(), Some(10));
    let nc_grouping = noncopy_probe(9).into_grouping_map_by_with_hasher(
        |x| x % 2,
        BuildHasherDefault::<DefaultHasher>::default(),
    );
    drop(nc_grouping);
    let grouping = probe(6).into_grouping_map_by_with_hasher(
        |x| x % 2,
        BuildHasherDefault::<DefaultHasher>::default(),
    );
    drop(grouping);
    let circular = vec![1, 2, 3]
        .into_iter()
        .circular_tuple_windows::<(i32, i32)>();
    assert_eq!(circular.size_hint(), (3, Some(3)));
    drop(circular);

    println!("test \"affine itertools constructors\" {{");
    println!("    let it = affine_probe(3)");
    println!("    let mi = map_into<AffineProbeIter, i64>(move it)");
    println!("    assert mi.iter.values[0] == 3 && mi.iter.at == 0");
    println!("    let mi2 = map_into_2<i32, AffineProbeIter, i64>(move it)");
    println!("    assert mi2.iter.values[3] == 6");
    println!("    let mo = map_ok<AffineProbeIter, AffineUnitFn, i32, i64, bool>(move it, move AffineUnitFn {{  }})");
    println!("    assert mo.iter.values[0] == 3");
    println!("    let mo2 = map_ok_2<i32, AffineProbeIter, AffineUnitFn, i32, i64, bool>(move it, move AffineUnitFn {{  }})");
    println!("    assert mo2.iter.values[3] == 6");
    println!(
        "    let up = update<AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})"
    );
    println!("    assert up.iter.values[0] == 3");
    println!(
        "    let up2 = update_2<i32, AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})"
    );
    println!("    assert up2.iter.values[3] == 6");
    println!("    let mf = new_map_for_grouping<i32, AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})");
    println!("    assert mf.iter.values[0] == 3");
    println!("    let gm = into_grouping_map_by_with_hasher<i32, AffineProbeIter, i32, i32, AffineUnitFn, AffineHasher>(move it, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 9 }})");
    println!("    assert gm.iter.iter.values[0] == 3 && gm.hash_builder.seed == 9");
    println!("    let n0 = affine_noncopy(7)");
    println!("    let nm = map_into<AffineNonCopyIter, u64>(move n0)");
    println!("    assert nm.iter.values[0] == 7 && nm.iter.at == 0");
    println!("    let n1 = affine_noncopy(8)");
    println!(
        "    let nu = update<AffineNonCopyIter, AffineUnitFn>(move n1, move AffineUnitFn {{  }})"
    );
    println!("    assert nu.iter.values[1] == 9");
    println!("    let n2 = affine_noncopy(9)");
    println!("    let ng = into_grouping_map_by_with_hasher<u8, AffineNonCopyIter, u8, u8, AffineUnitFn, AffineHasher>(move n2, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 4 }})");
    println!("    assert ng.iter.iter.values[2] == 11 && ng.hash_builder.seed == 4");
    println!("}}");

    println!("test \"circular tuple windows size hint\" {{");
    println!("    let it = affine_probe(2)");
    println!("    let cyc = Ext_std__iter__Cycle<AffineProbeIter> {{ orig: it, iter: it }}");
    println!("    let tw = TupleWindows<Ext_std__iter__Cycle<AffineProbeIter>, (i32, i32)> {{ iter: cyc, last: Option<(i32, i32)>.None }}");
    println!(
        "    let ct = CircularTupleWindows<AffineProbeIter, (i32, i32)> {{ iter: tw, len: 3 }}"
    );
    println!("    let sh = tuple_impl__CircularTupleWindows_I__T__size_hint<AffineProbeIter, (i32, i32)>(ct)");
    println!("    assert sh.0 == 3 && match sh.1 {{ .Some(x) => x == 3, .None => false }}");
    println!("}}");
}

fn tuple_impl_name(n: usize, suffix: &str) -> String {
    let mut name = String::new();
    for _ in 0..n {
        name.push_str("_A_");
    }
    name.push_str(suffix);
    name
}

fn blood_long_input(len: usize) -> String {
    let start = 16 - len;
    let values: Vec<String> = (0..16)
        .map(|index| {
            if index >= start && index < start + len {
                (index - start + 1).to_string()
            } else {
                "0".to_string()
            }
        })
        .collect();
    format!("affine_long_values([{}], {})", values.join(", "), start)
}

fn print_tuple_assert(result: &str, n: usize) {
    let fields: Vec<String> = (0..n)
        .map(|index| format!("t.{index} == {}", index + 1))
        .collect();
    println!(
        "    assert match {} {{ .Some(t) => {}, .None => false }}",
        result,
        fields.join(" && ")
    );
}

fn print_tuple_collect_test(n: usize) {
    let collect = tuple_impl_name(n, "_collect_from_iter");
    let no_buf = tuple_impl_name(n, "_collect_from_iter_no_buf");
    let args = "<i32, AffineLongIter, AffineLongIter>";
    println!("test \"tuple collect arity {n}\" {{");
    println!("    let completebuf = [Option<i32>.None; {}]", n - 1);
    println!("    let completeinput = {}", blood_long_input(n));
    println!("    let complete = {collect}{args}(move completeinput, mut completebuf)");
    print_tuple_assert("complete", n);
    println!("    let extrabuf = [Option<i32>.None; {}]", n - 1);
    println!("    let extrainput = {}", blood_long_input(n + 1));
    println!("    let extra = {collect}{args}(move extrainput, mut extrabuf)");
    print_tuple_assert("extra", n);
    println!("    let shortbuf = [Option<i32>.None; {}]", n - 1);
    println!("    let shortinput = {}", blood_long_input(n - 1));
    println!("    let incomplete = {collect}{args}(move shortinput, mut shortbuf)");
    println!("    assert incomplete.is_none()");
    for index in 0..(n - 1) {
        println!(
            "    assert match shortbuf[{index}] {{ .Some(v) => v == {}, .None => false }}",
            index + 1
        );
    }
    println!("    let emptybuf = [Option<i32>.None; {}]", n - 1);
    println!("    let emptyinput = {}", blood_long_input(0));
    println!("    let empty = {collect}{args}(move emptyinput, mut emptybuf)");
    println!("    assert empty.is_none()");
    for index in 0..(n - 1) {
        println!("    assert emptybuf[{index}].is_none()");
    }
    println!("    let nbinput = {}", blood_long_input(n));
    println!("    let nb = {no_buf}{args}(move nbinput)");
    print_tuple_assert("nb", n);
    println!("    let nbshortinput = {}", blood_long_input(n - 1));
    println!("    let nbshort = {no_buf}{args}(move nbshortinput)");
    println!("    assert nbshort.is_none()");
    println!("    let nbemptyinput = {}", blood_long_input(0));
    println!("    let nbempty = {no_buf}{args}(move nbemptyinput)");
    println!("    assert nbempty.is_none()");
    println!("}}");
}

macro_rules! compare_tuple_collect {
    ($n:expr, ($($ty:ty),+), ($($value:expr),+)) => {{
        use itertools::Itertools;
        let complete: Vec<i32> = vec![$($value),+];
        let mut complete_tuples = complete.clone().into_iter().tuples::<($($ty),+)>();
        assert_eq!(complete_tuples.next(), Some(($($value),+)));
        let mut extra_input = complete.clone();
        extra_input.push(99);
        let mut extra_tuples = extra_input.into_iter().tuples::<($($ty),+)>();
        assert_eq!(extra_tuples.next(), Some(($($value),+)));
        let short: Vec<i32> = complete[..complete.len() - 1].to_vec();
        let mut short_tuples = short.clone().into_iter().tuples::<($($ty),+)>();
        assert_eq!(short_tuples.next(), None);
        let buffered: Vec<i32> = short_tuples.into_buffer().collect();
        assert_eq!(buffered, short);
        let empty: Vec<i32> = Vec::new();
        let mut empty_tuples = empty.into_iter().tuples::<($($ty),+)>();
        assert_eq!(empty_tuples.next(), None);
        assert_eq!(empty_tuples.into_buffer().count(), 0);
        let mut windows = complete.clone().into_iter().tuple_windows::<($($ty),+)>();
        assert_eq!(windows.next(), Some(($($value),+)));
        let mut short_windows = short.into_iter().tuple_windows::<($($ty),+)>();
        assert_eq!(short_windows.next(), None);
        print_tuple_collect_test($n);
    }};
}

pub fn itertools_tuple_collect() {
    compare_tuple_collect!(2, (i32, i32), (1, 2));
    compare_tuple_collect!(3, (i32, i32, i32), (1, 2, 3));
    compare_tuple_collect!(4, (i32, i32, i32, i32), (1, 2, 3, 4));
    compare_tuple_collect!(5, (i32, i32, i32, i32, i32), (1, 2, 3, 4, 5));
    compare_tuple_collect!(6, (i32, i32, i32, i32, i32, i32), (1, 2, 3, 4, 5, 6));
    compare_tuple_collect!(
        7,
        (i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7)
    );
    compare_tuple_collect!(
        8,
        (i32, i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7, 8)
    );
    compare_tuple_collect!(
        9,
        (i32, i32, i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7, 8, 9)
    );
    compare_tuple_collect!(
        10,
        (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7, 8, 9, 10)
    );
    compare_tuple_collect!(
        11,
        (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)
    );
    compare_tuple_collect!(
        12,
        (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
        (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12)
    );

    #[derive(Debug, PartialEq)]
    struct Token(u32);
    struct MakeIter(u32);
    impl Iterator for MakeIter {
        type Item = Token;
        fn next(&mut self) -> Option<Token> {
            (self.0 < 16).then(|| {
                let value = Token(self.0);
                self.0 += 1;
                value
            })
        }
    }
    {
        use itertools::Itertools;
        let mut complete_tuples = MakeIter(14).tuples::<(Token, Token)>();
        assert_eq!(complete_tuples.next(), Some((Token(14), Token(15))));
        let mut short_tuples = MakeIter(15).tuples::<(Token, Token)>();
        assert_eq!(short_tuples.next(), None);
        assert_eq!(short_tuples.into_buffer().next(), Some(Token(15)));
        println!("test \"tuple collect affine arity 2\" {{");
        println!("    let completebuf = [Option<AffineToken>.None; 1]");
        println!("    let completeinput = AffineMakeIter {{ at: 14 }}");
        println!("    let complete = _A__A__collect_from_iter<AffineToken, AffineMakeIter, AffineMakeIter>(move completeinput, mut completebuf)");
        println!("    assert match complete {{ .Some(t) => t.0.value == 14 && t.1.value == 15, .None => false }}");
        println!("    let shortbuf = [Option<AffineToken>.None; 1]");
        println!("    let shortinput = AffineMakeIter {{ at: 15 }}");
        println!("    let incomplete = _A__A__collect_from_iter<AffineToken, AffineMakeIter, AffineMakeIter>(move shortinput, mut shortbuf)");
        println!("    assert incomplete.is_none() && match shortbuf[0] {{ .Some(v) => v.value == 15, .None => false }}");
        println!("    let nbinput = AffineMakeIter {{ at: 14 }}");
        println!("    let nb = _A__A__collect_from_iter_no_buf<AffineToken, AffineMakeIter, AffineMakeIter>(move nbinput)");
        println!("    assert match nb {{ .Some(t) => t.0.value == 14 && t.1.value == 15, .None => false }}");
        println!("    let nbshortinput = AffineMakeIter {{ at: 15 }}");
        println!("    let nbshort = _A__A__collect_from_iter_no_buf<AffineToken, AffineMakeIter, AffineMakeIter>(move nbshortinput)");
        println!("    assert nbshort.is_none()");
        println!("}}");
    }
}
pub fn itertools_copy_iterators() {
    let a = probe(10);
    let b = probe(20);
    let mut zip = a.zip_eq(b);
    assert_eq!(zip.next(), Some((10, 20)));
    let mut inter = a.interleave_shortest(b);
    assert_eq!(inter.next(), Some(10));
    let mut cons = itertools::cons_tuples(vec![((1i32, 2i32), 3i32)]);
    assert_eq!(cons.next(), Some((1, 2, 3)));
    let z2 = itertools::Zip::from((probe(30), probe(40)));
    let z3 = itertools::Zip::from((probe(30), probe(40), probe(50)));
    let z4 = itertools::Zip::from((probe(30), probe(40), probe(50), probe(60)));
    let z5 = itertools::Zip::from((probe(30), probe(40), probe(50), probe(60), probe(70)));
    let z6 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
    ));
    let z7 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
    ));
    let z8 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
        probe(100),
    ));
    let z9 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
        probe(100),
        probe(110),
    ));
    let z10 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
        probe(100),
        probe(110),
        probe(120),
    ));
    let z11 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
        probe(100),
        probe(110),
        probe(120),
        probe(130),
    ));
    let z12 = itertools::Zip::from((
        probe(30),
        probe(40),
        probe(50),
        probe(60),
        probe(70),
        probe(80),
        probe(90),
        probe(100),
        probe(110),
        probe(120),
        probe(130),
        probe(140),
    ));
    for z in [
        format!("{z2:?}"),
        format!("{z3:?}"),
        format!("{z4:?}"),
        format!("{z5:?}"),
        format!("{z6:?}"),
        format!("{z7:?}"),
        format!("{z8:?}"),
        format!("{z9:?}"),
        format!("{z10:?}"),
        format!("{z11:?}"),
        format!("{z12:?}"),
    ] {
        assert!(z.contains("values: [30"));
    }

    println!("test \"copy-restricted iterator constructors\" {{");
    println!("    let a = affine_probe(10)");
    println!("    let b = affine_probe(20)");
    println!("    let zq = zip_eq<i32, AffineProbeIter, AffineProbeIter, i32, AffineProbeIter, AffineProbeIter>(move a, move b)");
    println!("    assert zq.a.values[0] == 10 && zq.b.values[0] == 20");
    println!("    let il = interleave_shortest_2<i32, AffineProbeIter, AffineProbeIter, AffineProbeIter>(move a, move b)");
    println!("    assert il.i.values[0] == 10 && il.j.values[0] == 20 && !il.next_coming_from_j");
    println!("    let cp = affine_pair_probe(10)\n    let ct = cons_tuples<((i32, i32), i32), AffinePairIter, AffinePairIter>(move cp)");
    println!("    assert ct.iter.values[0] == 10");
    println!("}}");

    let names = [
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter___from",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____bae7c9a31f57e35ced",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba49b6022f7b202576",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba4f25766459a4b454",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba7b6270895d4eac9d",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____bae35368d2c9f4c3dd",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba827180f927dd9d8a",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____badd49577ae3ba2e24",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____bafb5f3bef9775d571",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba10e8c163be0b5a25",
        "ziptuple__Zip___A_as_std__iter__IntoIterator___IntoIter___B_as_std__iter__IntoIterator___IntoIter____ba3d4a314697a0ee96",
    ];
    println!("test \"ziptuple from impls\" {{");
    for (index, name) in names.into_iter().enumerate() {
        let arity = index + 2;
        let generics = std::iter::repeat("i32, AffineProbeIter, AffineProbeIter")
            .take(arity)
            .collect::<Vec<_>>()
            .join(", ");
        let values = (0..arity)
            .map(|n| format!("affine_probe({})", 30 + 10 * n))
            .collect::<Vec<_>>()
            .join(", ");
        println!("    let z{arity} = {name}<{generics}>(({values},))");
        println!("    assert z{arity}.t.0.values[0] == 30");
    }
    println!("}}");
}

pub fn itertools_free_functions() {
    let full_values = [7, 2, 9, 4];
    assert_eq!(itertools::max(probe_values(full_values, 0)), Some(9));
    assert_eq!(itertools::min(probe_values(full_values, 0)), Some(2));
    assert_eq!(itertools::max(probe_values(full_values, 2)), Some(9));
    assert_eq!(itertools::min(probe_values(full_values, 2)), Some(4));
    assert_eq!(itertools::max(probe_values(full_values, 3)), Some(4));
    assert_eq!(itertools::min(probe_values(full_values, 3)), Some(4));
    assert_eq!(itertools::max(probe_values(full_values, 4)), None);
    assert_eq!(itertools::min(probe_values(full_values, 4)), None);
    assert_eq!(itertools::max(probe_values([5, 9, 9, 1], 0)), Some(9));
    assert_eq!(itertools::min(probe_values([5, 1, 1, 9], 0)), Some(1));

    println!("test \"itertools free max min edge cases\" {{");
    println!("    let full = affine_probe_values([7, 2, 9, 4], 0)");
    println!("    assert match max<i32, AffineProbeIter, AffineProbeIter>(move full) {{ .Some(v) => v == 9, .None => false }}");
    println!("    assert match min<i32, AffineProbeIter, AffineProbeIter>(move full) {{ .Some(v) => v == 2, .None => false }}");
    println!("    let tail = affine_probe_values([7, 2, 9, 4], 2)");
    println!("    assert match max<i32, AffineProbeIter, AffineProbeIter>(move tail) {{ .Some(v) => v == 9, .None => false }}");
    println!("    assert match min<i32, AffineProbeIter, AffineProbeIter>(move tail) {{ .Some(v) => v == 4, .None => false }}");
    println!("    let one = affine_probe_values([7, 2, 9, 4], 3)");
    println!("    assert match max<i32, AffineProbeIter, AffineProbeIter>(move one) {{ .Some(v) => v == 4, .None => false }}");
    println!("    assert match min<i32, AffineProbeIter, AffineProbeIter>(move one) {{ .Some(v) => v == 4, .None => false }}");
    println!("    let empty = affine_probe_values([7, 2, 9, 4], 4)");
    println!("    assert match max<i32, AffineProbeIter, AffineProbeIter>(move empty) {{ .Some(_) => false, .None => true }}");
    println!("    assert match min<i32, AffineProbeIter, AffineProbeIter>(move empty) {{ .Some(_) => false, .None => true }}");
    println!("    let ties_max = affine_probe_values([5, 9, 9, 1], 0)");
    println!("    assert match max<i32, AffineProbeIter, AffineProbeIter>(move ties_max) {{ .Some(v) => v == 9, .None => false }}");
    println!("    let ties_min = affine_probe_values([5, 1, 1, 9], 0)");
    println!("    assert match min<i32, AffineProbeIter, AffineProbeIter>(move ties_min) {{ .Some(v) => v == 1, .None => false }}");
    println!("}}");

    assert_eq!(itertools::max(u8_probe([9, 3, 250, 1], 0)), Some(250));
    assert_eq!(itertools::min(u8_probe([9, 3, 250, 1], 0)), Some(1));
    assert_eq!(itertools::max(u8_probe([9, 3, 250, 1], 4)), None);
    assert_eq!(itertools::min(u8_probe([9, 3, 250, 1], 4)), None);
    println!("test \"itertools free max min u8\" {{");
    println!("    let values = affine_u8_values([9, 3, 250, 1], 0)");
    println!("    assert match max<u8, AffineU8Iter, AffineU8Iter>(move values) {{ .Some(v) => v == 250, .None => false }}");
    println!("    assert match min<u8, AffineU8Iter, AffineU8Iter>(move values) {{ .Some(v) => v == 1, .None => false }}");
    println!("    let empty = affine_u8_values([9, 3, 250, 1], 4)");
    println!("    assert match max<u8, AffineU8Iter, AffineU8Iter>(move empty) {{ .Some(_) => false, .None => true }}");
    println!("    assert match min<u8, AffineU8Iter, AffineU8Iter>(move empty) {{ .Some(_) => false, .None => true }}");
    println!("}}");

    let enumerated = itertools::enumerate(probe_values([5, 6, 7, 8], 1));
    assert_eq!(
        format!("{enumerated:?}"),
        "Enumerate { iter: ProbeIter { values: [5, 6, 7, 8], at: 1 }, count: 0 }"
    );
    let reversed = itertools::rev(double_probe([5, 6, 7, 8], 1, 3));
    assert_eq!(
        format!("{reversed:?}"),
        "Rev { iter: DoubleProbeIter { values: [5, 6, 7, 8], front: 1, back: 3 } }"
    );
    let interleaved = itertools::interleave(
        probe_values([10, 11, 12, 13], 1),
        probe_values([20, 21, 22, 23], 2),
    );
    assert_eq!(
        format!("{interleaved:?}"),
        "Interleave { i: Fuse { iter: Some(ProbeIter { values: [10, 11, 12, 13], at: 1 }) }, j: Fuse { iter: Some(ProbeIter { values: [20, 21, 22, 23], at: 2 }) }, next_coming_from_j: false }"
    );
    let enumerated_u8 = itertools::enumerate(u8_probe([9, 3, 250, 1], 2));
    assert_eq!(
        format!("{enumerated_u8:?}"),
        "Enumerate { iter: U8ProbeIter { values: [9, 3, 250, 1], at: 2 }, count: 0 }"
    );
    let mixed_interleaved = itertools::interleave(
        probe_values([30, 31, 32, 33], 1),
        double_probe([40, 41, 42, 43], 2, 4),
    );
    assert_eq!(
        format!("{mixed_interleaved:?}"),
        "Interleave { i: Fuse { iter: Some(ProbeIter { values: [30, 31, 32, 33], at: 1 }) }, j: Fuse { iter: Some(DoubleProbeIter { values: [40, 41, 42, 43], front: 2, back: 4 }) }, next_coming_from_j: false }"
    );

    println!("test \"itertools free lazy constructors\" {{");
    println!("    let input = affine_probe_values([5, 6, 7, 8], 1)");
    println!("    let en = enumerate<i32, AffineProbeIter, AffineProbeIter>(move input)");
    println!("    assert en.count == 0 && en.iter.at == 1 && en.iter.values[0] == 5 && en.iter.values[3] == 8");
    println!("    let revinput = affine_double_values([5, 6, 7, 8], 1, 3)");
    println!("    let rv = rev<i32, AffineDoubleIter, AffineDoubleIter>(move revinput)");
    println!("    assert rv.iter.front == 1 && rv.iter.back == 3 && rv.iter.values[0] == 5 && rv.iter.values[3] == 8");
    println!("    let left = affine_probe_values([10, 11, 12, 13], 1)");
    println!("    let right = affine_probe_values([20, 21, 22, 23], 2)");
    println!("    let il = interleave<i32, AffineProbeIter, AffineProbeIter, AffineProbeIter, AffineProbeIter>(move left, move right)");
    println!("    assert !il.next_coming_from_j");
    println!("    assert match il.i.iter {{ .Some(v) => v.at == 1 && v.values[0] == 10, .None => false }}");
    println!("    assert match il.j.iter {{ .Some(v) => v.at == 2 && v.values[0] == 20, .None => false }}");
    println!("    let inputu8 = affine_u8_values([9, 3, 250, 1], 2)");
    println!("    let enu8 = enumerate<u8, AffineU8Iter, AffineU8Iter>(move inputu8)");
    println!("    assert enu8.count == 0 && enu8.iter.at == 2 && enu8.iter.values[0] == 9 && enu8.iter.values[2] == 250");
    println!("    let mixedleft = affine_probe_values([30, 31, 32, 33], 1)");
    println!("    let mixedright = affine_double_values([40, 41, 42, 43], 2, 4)");
    println!("    let mixed = interleave<i32, AffineProbeIter, AffineProbeIter, AffineDoubleIter, AffineDoubleIter>(move mixedleft, move mixedright)");
    println!("    assert !mixed.next_coming_from_j");
    println!("    assert match mixed.i.iter {{ .Some(v) => v.at == 1 && v.values[0] == 30, .None => false }}");
    println!("    assert match mixed.j.iter {{ .Some(v) => v.front == 2 && v.back == 4 && v.values[0] == 40, .None => false }}");
    println!("}}");
}

mod copied_io_read {
    // Exact small methods copied from serde_json src/read.rs and src/iter.rs;
    // the real types are private, so the oracle instantiates this extraction.
    use std::io::{Bytes, Read};

    pub struct Position {
        pub line: usize,
        pub column: usize,
    }

    pub struct LineColIterator<I> {
        pub iter: I,
        pub line: usize,
        pub col: usize,
        pub start_of_line: usize,
    }

    impl<I> LineColIterator<I> {
        pub fn new(iter: I) -> LineColIterator<I> {
            LineColIterator {
                iter,
                line: 1,
                col: 0,
                start_of_line: 0,
            }
        }

        pub fn line(&self) -> usize {
            self.line
        }

        pub fn col(&self) -> usize {
            self.col
        }

        pub fn byte_offset(&self) -> usize {
            self.start_of_line + self.col
        }
    }

    pub struct IoRead<R: Read> {
        pub iter: LineColIterator<Bytes<R>>,
        pub ch: Option<u8>,
    }

    impl<R: Read> IoRead<R> {
        pub fn new(reader: R) -> Self {
            IoRead {
                iter: LineColIterator::new(reader.bytes()),
                ch: None,
            }
        }

        pub fn discard(&mut self) {
            self.ch = None;
        }

        pub fn position(&self) -> Position {
            Position {
                line: self.iter.line(),
                column: self.iter.col(),
            }
        }

        pub fn peek_position(&self) -> Position {
            self.position()
        }

        pub fn byte_offset(&self) -> usize {
            match self.ch {
                Some(_) => self.iter.byte_offset() - 1,
                None => self.iter.byte_offset(),
            }
        }

        pub fn set_failed(&mut self, failed: &mut bool) {
            *failed = true;
        }
    }
}

pub fn json_affine_constructors() {
    println!("namespace baport\n");
    let writer: Vec<u8> = Vec::new();
    let serializer = serde_json::Serializer::new(writer);
    drop(serializer);
    let backing = std::io::Cursor::new(Vec::<u8>::new());
    let backing_bytes = std::io::Read::bytes(backing);
    let mut io = copied_io_read::IoRead {
        iter: copied_io_read::LineColIterator {
            iter: backing_bytes,
            line: 3,
            col: 7,
            start_of_line: 20,
        },
        ch: Some(b'a'),
    };
    assert_eq!(io.position().line, 3);
    assert_eq!(io.position().column, 7);
    assert_eq!(io.peek_position().line, 3);
    assert_eq!(io.byte_offset(), 26);
    let mut failed = false;
    io.set_failed(&mut failed);
    assert!(failed);
    io.discard();
    assert_eq!(io.ch, None);
    assert_eq!(io.byte_offset(), 27);
    let mut constructed = copied_io_read::IoRead::new(std::io::Cursor::new(vec![1, 2]));
    assert_eq!(constructed.iter.line, 1);
    assert_eq!(constructed.iter.col, 0);
    assert_eq!(constructed.iter.start_of_line, 0);
    assert_eq!(constructed.ch, None);
    assert_eq!(constructed.iter.iter.next().unwrap().unwrap(), 1);
    println!("{}", r#"impl BaTrait_alloc_io_Read for Vec<u8> {"#);
    println!(
        "{}",
        r#"    fn bytes(move arg0: Self) -> Ext_alloc__io__Bytes<Self> { Ext_alloc__io__Bytes<Self> { inner: arg0 } }"#
    );
    println!("{}", r#"}"#);
    println!("{}", r#"test "json IoRead new constructor" {"#);
    println!(
        "{}",
        r#"    let io = read__IoRead_R__new<Vec<u8>>(move [1, 2])"#
    );
    println!(
        "{}",
        r#"    assert io.iter.line == 1 && io.iter.col == 0 && io.iter.start_of_line == 0"#
    );
    println!(
        "{}",
        r#"    assert io.ch.is_none() && io.iter.iter.inner.len() == 2 && io.iter.iter.inner[0] == 1"#
    );
    println!("}}");
    println!(
        "{}",
        r#"test "json deserializer from reader constructor" {"#
    );
    println!(
        "{}",
        r#"    let de = de__Deserializer_read__IoRead_R___from_reader<Vec<u8>>(move [3, 4, 5])"#
    );
    println!(
        "{}",
        r#"    assert de.remaining_depth == 128 && de.scratch.len() == 0"#
    );
    println!(
        "{}",
        r#"    assert de.read.iter.line == 1 && de.read.iter.col == 0 && de.read.iter.start_of_line == 0"#
    );
    println!(
        "{}",
        r#"    assert de.read.ch.is_none() && de.read.iter.iter.inner.len() == 3 && de.read.iter.iter.inner[2] == 5"#
    );
    println!("}}");
    println!(
        "impl BaTrait_core_io_Write for Vec<u8> {{\n    fn write_all(mut s: Self, bytes: [u8]) -> std.Result<(), BaError1> {{\n        for b in bytes {{ s.push(b) }}\n        .Ok(())\n    }}\n}}"
    );
    println!("test \"json serializer constructor\" {{");
    println!("    let ser = ser__Serializer_W__new<Vec<u8>>(move [])");
    println!("    assert ser.writer.len() == 0");
    println!("}}");
    println!("test \"json IoRead position methods\" {{");
    println!("    let bytes = Ext_alloc__io__Bytes<Vec<u8>> {{ inner: [] }}");
    println!("    let lines = LineColIterator<Ext_alloc__io__Bytes<Vec<u8>>> {{ iter: bytes, line: 3, col: 7, start_of_line: 20 }}");
    println!("    let io = IoRead<Vec<u8>> {{ iter: lines, ch: Option<u8>.Some(97) }}");
    println!("    let pos = read__IoRead_R__position<Vec<u8>>(io)");
    println!("    assert pos.line == 3 && pos.column == 7");
    println!("    let peek = read__IoRead_R__peek_position<Vec<u8>>(io)");
    println!("    assert peek.line == 3 && peek.column == 7");
    println!("    assert read__IoRead_R__byte_offset<Vec<u8>>(io) == 26");
    println!("    let failed = false");
    println!("    read__IoRead_R__set_failed<Vec<u8>>(mut io, mut failed)");
    println!("    assert failed");
    println!("    read__IoRead_R__discard<Vec<u8>>(mut io)");
    println!(
        "{}",
        r#"    assert io.ch.is_none() && read__IoRead_R__byte_offset<Vec<u8>>(io) == 27"#
    );
    println!("}}");
}

// Compare the remaining constructors, tuple shifts and small consuming methods.
fn itertools_merged() {
    let probe = |at: usize| probe_values([5, 6, 7, 8], at);
    println!("impl BaTrait_std_iter_ExactSizeIterator for AffineProbeIter {{ fn len(arg0: Self) -> u64 {{ (4u32 - arg0.at).to_u64() }} }}");
    println!("impl BaTrait_adaptors_HasCombination<Tuple2Combination<AffineProbeIter, i32>> for (i32, i32) {{");
    println!("    fn combination_count(move arg0: Tuple2Combination<AffineProbeIter, i32>) -> u64 {{ adaptors__Tuple2Combination_I__count<AffineProbeIter, i32>(move arg0) }}");
    println!("    fn combination_size_hint(arg0: Tuple2Combination<AffineProbeIter, i32>) -> (u64, Option<u64>) {{ adaptors__Tuple2Combination_I__size_hint<AffineProbeIter, i32>(arg0) }}\n}}");

    println!("test \"tuple combinations through the trait\" {{");
    for at in 0..=4 {
        let count = probe(at).tuple_combinations::<(i32, i32)>().count();
        for (name, call) in [
            ("h", "size_hint<AffineProbeIter, Tuple2Combination<AffineProbeIter, i32>, (i32, i32)>("),
            ("n", "count<AffineProbeIter, Tuple2Combination<AffineProbeIter, i32>, (i32, i32)>(move "),
        ] {
            println!("    let {name}c{at} = TupleCombinations<AffineProbeIter, (i32, i32), Tuple2Combination<AffineProbeIter, i32>> {{ iter: adaptors__Tuple2Combination_I__from<i32, AffineProbeIter>(affine_probe_values([5, 6, 7, 8], {at})), _mi: () }}");
            println!("    let {name}{at} = adaptors__TupleCombinations_I__T__{call}{name}c{at})");
        }
        // The Blood probe reports exact hints, unlike this file's Rust probe.
        let (low, high) = (at..4).tuple_combinations::<(usize, usize)>().size_hint();
        println!("    assert h{at}.0 == {low} && h{at}.1 is .Some(high{at}) && high{at} == {}", high.unwrap());
        println!("    assert n{at} == {count}");
    }
    println!("}}");

    println!("test \"exactly one and at most one\" {{");
    for at in 0..=4 {
        let input = format!("affine_probe_values([5, 6, 7, 8], {at})");
        let one = match probe(at).exactly_one() {
            Ok(value) => format!(".Ok(v) => v == {value}, .Err(_) => false"),
            Err(rest) => {
                let rest: Vec<i32> = rest.collect();
                match rest[..] {
                    [] => ".Ok(_) => false, .Err(e) => e.first_two.is_none() && e.inner.at == 4".into(),
                    [a, b, ..] => format!(".Ok(_) => false, .Err(e) => (match e.first_two {{ .Some(.Left {{ field0: f }}) => f[0] == {a} && f[1] == {b}, _ => false }}) && e.inner.at == {}", at + 2),
                    _ => unreachable!(),
                }
            }
        };
        println!("    assert match exactly_one<i32, AffineProbeIter>(move {input}) {{ {one} }}");
        let most = match probe(at).at_most_one() {
            Ok(Some(value)) => format!(".Ok(.Some(v)) => v == {value}, _ => false"),
            Ok(None) => ".Ok(.None) => true, _ => false".into(),
            Err(rest) => {
                let rest: Vec<i32> = rest.collect();
                format!(".Err(e) => (match e.first_two {{ .Some(.Left {{ field0: f }}) => f[0] == {} && f[1] == {}, _ => false }}) && e.inner.at == {}, _ => false", rest[0], rest[1], at + 2)
            }
        };
        println!("    assert match at_most_one<i32, AffineProbeIter>(move {input}) {{ {most} }}");
    }
    println!("}}");

    println!("test \"tuple left shifts\" {{");
    macro_rules! shift {
        ($($n:literal: $t:ty),*) => {$({
            let start: Vec<i32> = (1..=$n).collect();
            let shifted = (1..=$n + 1).tuple_windows::<$t>().nth(1).unwrap();
            let name = tuple_impl_name($n, "_left_shift_push");
            println!("    let t{0}: ({2}) = ({1})", $n, start.iter().map(i32::to_string).collect::<Vec<_>>().join(", "), vec!["i32"; $n].join(", "));
            println!("    {name}<i32>(mut t{}, {})", $n, $n + 1);
            let shifted = format!("{shifted:?}");
            for (at, value) in shifted.trim_matches(['(', ')']).split(", ").enumerate() {
                println!("    assert t{}.{at} == {value}", $n);
            }
        })*};
    }
    shift!(2: (i32, i32), 3: (i32, i32, i32), 4: (i32, i32, i32, i32), 5: (i32, i32, i32, i32, i32),
        6: (i32, i32, i32, i32, i32, i32), 7: (i32, i32, i32, i32, i32, i32, i32),
        8: (i32, i32, i32, i32, i32, i32, i32, i32), 9: (i32, i32, i32, i32, i32, i32, i32, i32, i32),
        10: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
        11: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
        12: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32));
    println!("}}");

    println!("test \"iterator range indexing\" {{");
    for (n, at) in [(0usize, 0usize), (2, 1), (9, 3)] {
        assert_eq!(probe(at).get(n..).collect::<Vec<_>>(), probe(at).skip(n).collect::<Vec<_>>());
        assert_eq!(probe(at).get(..n).collect::<Vec<_>>(), probe(at).take(n).collect::<Vec<_>>());
        assert_eq!(probe(at).get(..=n).collect::<Vec<_>>(), probe(at).take(n + 1).collect::<Vec<_>>());
        let input = format!("move affine_probe_values([5, 6, 7, 8], {at})");
        for (name, field, count) in [("RangeFrom", "start", n), ("RangeTo", "end", n), ("RangeToInclusive", "end", n + 1)] {
            println!("    let {name}{n} = std__ops__{name}_usize__index<i32, AffineProbeIter>({}Ext_std__ops__{name}<u64> {{ {field}: {n} }}, {input})", if field == "start" { "move " } else { "" });
            println!("    assert {name}{n}.n == {count} && {name}{n}.iter.at == {at}");
        }
    }
    println!("}}");

    println!("test \"remaining lazy constructors\" {{");
    let input = "affine_probe_values([5, 6, 7, 8], 1)";
    let probe_debug = "ProbeIter { values: [5, 6, 7, 8], at: 1 }";
    let fused = format!("Fuse {{ iter: Some({probe_debug}) }}");
    println!("    let u = AffineUnitFn {{ }}");
    for (case, name) in ["pad_using", "pad_using_2"].into_iter().enumerate() {
        assert_eq!(format!("{:?}", probe(1).pad_using(9, |x| x as i32)), format!("PadUsing {{ iter: {fused}, elements_from_next: 0, elements_from_next_back: 0, elements_required: 9 }}"));
        println!("    let p{case} = {name}<i32, AffineProbeIter, AffineUnitFn>(move {input}, 9, move AffineUnitFn {{ }})");
        println!("    assert p{case}.elements_from_next == 0 && p{case}.elements_from_next_back == 0 && p{case}.elements_required == 9 && (match p{case}.iter.iter {{ .Some(v) => v.at == 1, .None => false }})");
    }
    for (case, name) in ["positions", "positions_2"].into_iter().enumerate() {
        assert_eq!(probe(1).positions(|x| x > 6).collect::<Vec<_>>(), [1, 2]);
        println!("    let q{case} = {name}<i32, AffineProbeIter, AffineUnitFn>(move {input}, move AffineUnitFn {{ }})");
        println!("    assert q{case}.iter.count == 0 && q{case}.iter.iter.at == 1");
    }
    assert_eq!(format!("{:?}", probe(1).zip_longest(probe(1))), format!("ZipLongest {{ a: {fused}, b: {fused} }}"));
    for (case, (name, types)) in [("zip_longest", "i32, AffineProbeIter, i32, AffineProbeIter"), ("zip_longest_2", "i32, AffineProbeIter, i32, AffineProbeIter, AffineProbeIter")].into_iter().enumerate() {
        println!("    let z{case} = {name}<{types}>(move {input}, move affine_probe_values([5, 6, 7, 8], 2))");
        println!("    assert (match z{case}.a.iter {{ .Some(v) => v.at == 1, .None => false }}) && (match z{case}.b.iter {{ .Some(v) => v.at == 2, .None => false }})");
    }
    assert_eq!(probe(1).intersperse(0).collect::<Vec<_>>(), [6, 0, 7, 0, 8]);
    for (case, name) in ["intersperse_2", "intersperse_3"].into_iter().enumerate() {
        println!("    let i{case} = {name}<i32, AffineProbeIter>(move {input}, 77)");
        println!("    assert i{case}.peek.is_none() && i{case}.element.field0 == 77 && (match i{case}.iter.iter {{ .Some(v) => v.at == 1, .None => false }})");
    }
    for (case, name) in ["intersperse_with_2", "intersperse_with_3"].into_iter().enumerate() {
        println!("    let w{case} = {name}<i32, AffineProbeIter, u8>(move {input}, 7)");
        println!("    assert w{case}.peek.is_none() && w{case}.element == 7 && (match w{case}.iter.iter {{ .Some(v) => v.at == 1, .None => false }})");
    }
    println!("    let l = lazy_buffer__LazyBuffer_I__new<i32, AffineProbeIter>(move {input})");
    println!("    assert l.buffer.len() == 0 && (match l.it.iter {{ .Some(v) => v.at == 1, .None => false }})");
    println!("}}");

    println!("test \"heap heads and transposed results\" {{");
    let mut tail = probe(1);
    let mut head = 40;
    println!("    let h = HeadTail<AffineProbeIter, i32> {{ head: 40, tail: affine_probe_values([5, 6, 7, 8], 1) }}");
    for _ in 0..4 {
        let expected = tail.next().map(|next| std::mem::replace(&mut head, next));
        let arm = expected.map_or(".None => true, .Some(_) => false".into(), |v| format!(".Some(v) => v == {v}, .None => false"));
        println!("    assert match kmerge_impl__HeadTail_I__next<i32, AffineProbeIter>(mut h) {{ {arm} }}");
        println!("    assert h.head == {head} && h.tail.at == {}", tail.at);
    }
    for (input, arm) in [
        (Ok(Some(3)), ".Some(.Ok(v)) => v == 3, _ => false"),
        (Ok(None), ".None => true, _ => false"),
        (Err(true), ".Some(.Err(e)) => e, _ => false"),
    ] {
        let expected: Option<Result<i32, bool>> = Result::<Option<i32>, bool>::transpose(input);
        assert_eq!(expected, match input { Ok(Some(v)) => Some(Ok(v)), Ok(None) => None, Err(e) => Some(Err(e)) });
        let blood = match input { Ok(Some(v)) => format!("Ok(Option<i32>.Some({v}))"), Ok(None) => "Ok(Option<i32>.None)".into(), Err(e) => format!("Err({e})") };
        println!("    assert match transpose_result<i32, bool>(move std.Result<Option<i32>, bool>.{blood}) {{ {arm} }}");
    }
    println!("}}");

    println!("test \"circular tuple windows constructors\" {{");
    for at in [0usize, 1, 3] {
        let len = 4 - at;
        assert_eq!((at..4).circular_tuple_windows::<(usize, usize)>().count(), len);
        for (case, name) in ["circular_tuple_windows", "circular_tuple_windows_2"].into_iter().enumerate() {
            println!("    let c{case}{at} = {name}<i32, AffineProbeIter, (i32, i32)>(move affine_probe_values([5, 6, 7, 8], {at}))");
            println!("    assert c{case}{at}.len == {len} && c{case}{at}.iter.last.is_none() && c{case}{at}.iter.iter.orig.at == {at} && c{case}{at}.iter.iter.iter.at == {at}");
        }
    }
    println!("}}");
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("itertools") => {
            itertools_affine_constructors();
            itertools_tuple_collect();
            itertools_copy_iterators();
            itertools_free_functions();
            itertools_merged();
        }
        Some("json") => json_affine_constructors(),
        _ => {
            itertools_affine_constructors();
            itertools_tuple_collect();
            itertools_copy_iterators();
            itertools_free_functions();
            itertools_merged();
            json_affine_constructors();
        }
    }
}

fn into_iter_intersperse_witness(name: &str, item: &str) {
    println!("    fn into_iter_join(mut arg0: {name}, sep: str) -> str {{ assert false }}");
    println!("    fn into_iter_intersperse(move arg0: {name}, move arg1: {item}) -> IntersperseWith<{name}, IntersperseElementSimple<{item}>, {item}> {{");
    println!("        IntersperseWith<{name}, IntersperseElementSimple<{item}>, {item}> {{ peek: Option<Option<{item}>>.None, iter: Ext_std__iter__Fuse<{name}> {{ iter: Option<{name}>.Some(arg0) }}, element: IntersperseElementSimple<{item}> {{ field0: arg1 }} }}
    }}");
}

// A Blood iterator witness over a Copy probe that owns its `at` cursor.
fn iterator_witness(name: &str, item: &str, left: &str) {
    println!("impl BaTrait_std_iter_Iterator<{item}> for {name} {{");
    let equality = match item {
        "AffineToken" => "a.value == b.value",
        "((i32, i32), i32)" => "a.0.0 == b.0.0 && a.0.1 == b.0.1 && a.1 == b.1",
        _ => "a == b",
    };
    println!("    fn item_eq(a: {item}, b: {item}) -> bool {{ {equality} }}");
    println!("    fn item_ne(a: {item}, b: {item}) -> bool {{ !({equality}) }}");
    println!("    fn next(mut arg0: Self) -> Option<{item}> {{ BaTrait_std_iter_IntoIterator.into_iter_next<{name}>(mut arg0) }}");
    println!("    fn count(move arg0: Self) -> u64 {{ BaTrait_std_iter_Iterator.size_hint(arg0).0 }}");
    println!("    fn nth(mut arg0: Self, move arg1: u64) -> Option<{item}> {{");
    println!("        let left: u64 = arg1");
    println!("        while left > 0 {{ if BaTrait_std_iter_Iterator.next(mut arg0).is_none() {{ return .None }}; left -= 1 }}");
    println!("        BaTrait_std_iter_Iterator.next(mut arg0)\n    }}");
    println!("    fn size_hint(arg0: Self) -> (u64, Option<u64>) {{ let left: u64 = ({left}).to_u64(); (left, Option<u64>.Some(left)) }}");
    println!("    fn cycle(move arg0: Self) -> Ext_std__iter__Cycle<{name}> {{ Ext_std__iter__Cycle<{name}> {{ orig: arg0, iter: arg0 }} }}");
    println!("    fn enumerate(move arg0: Self) -> Ext_std__iter__Enumerate<{name}> {{ Ext_std__iter__Enumerate<{name}> {{ iter: arg0, count: 0u64 }} }}");
    println!("    fn fuse(move arg0: Self) -> Ext_std__iter__Fuse<{name}> {{ Ext_std__iter__Fuse<{name}> {{ iter: Option<{name}>.Some(arg0) }} }}");
    if item == "AffineToken" {
        println!("    fn item_clone(arg0: {item}) -> {item} {{ AffineToken {{ value: arg0.value }} }}");
    } else {
        println!("    fn item_clone(arg0: {item}) -> {item} {{ arg0 }}");
    }
    println!("    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<{item}> {{");
    println!("        let out: Vec<{item}> = []");
    println!("        while true {{");
    println!("            match BaTrait_std_iter_Iterator.next(mut arg0) {{ .Some(v) => out.push(v), .None => break }}");
    println!("        }}");
    println!("        out");
    println!("    }}");
    println!("    fn skip(move arg0: Self, arg1: u64) -> Ext_std__iter__Skip<{name}> {{ Ext_std__iter__Skip<{name}> {{ iter: arg0, n: arg1 }} }}");
    println!("    fn take(move arg0: Self, arg1: u64) -> Ext_std__iter__Take<{name}> {{ Ext_std__iter__Take<{name}> {{ iter: arg0, n: arg1 }} }}\n}}");
}
