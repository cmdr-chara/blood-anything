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
    println!("@derive(Copy)\npub struct AffineProbeIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct AffinePairIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct AffineU8Iter {{ values: [u8; 4], at: u32 }}");
    println!(
        "@derive(Copy)\npub struct AffineDoubleIter {{ values: [i32; 4], front: u32, back: u32 }}"
    );
    println!("pub struct AffineNonCopyIter {{ values: Vec<u8>, at: u32 }}");
    println!("@derive(Copy)\npub struct AffineUnitFn {{  }}");
    println!("@derive(Copy)\npub struct AffineHasher {{ seed: u64 }}");
    println!("impl BaTrait_Itertools for AffineProbeIter {{  }}");
    println!("impl BaTrait_Itertools for AffineNonCopyIter {{  }}");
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
    println!("    fn into_iter(arg0: Self) -> AffineProbeIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineProbeIter) -> Ext_std__iter__Enumerate<AffineProbeIter> {{");
    println!(
        "        Ext_std__iter__Enumerate<AffineProbeIter> {{ iter: arg0, count: 0 }}\n    }}"
    );
    println!("    fn into_iter_fuse(move arg0: AffineProbeIter) -> Ext_std__iter__Fuse<AffineProbeIter> {{");
    println!("        Ext_std__iter__Fuse<AffineProbeIter> {{ iter: Option<AffineProbeIter>.Some(arg0) }}\n    }}");
    println!("    fn into_iter_max(move arg0: AffineProbeIter) -> Option<i32> {{ affine_probe_max(move arg0) }}");
    println!("    fn into_iter_min(move arg0: AffineProbeIter) -> Option<i32> {{ affine_probe_min(move arg0) }}");
    println!("    fn into_iter_rev(move arg0: AffineProbeIter) -> Ext_std__iter__Rev<AffineProbeIter> {{");
    println!("        Ext_std__iter__Rev<AffineProbeIter> {{ iter: arg0 }}\n    }}");
    println!("}}");
    println!("impl BaTrait_std_iter_IntoIterator<((i32, i32), i32), AffinePairIter> for AffinePairIter {{");
    println!("    fn into_iter(arg0: Self) -> AffinePairIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffinePairIter) -> Ext_std__iter__Enumerate<AffinePairIter> {{");
    println!("        Ext_std__iter__Enumerate<AffinePairIter> {{ iter: arg0, count: 0 }}\n    }}");
    println!("    fn into_iter_fuse(move arg0: AffinePairIter) -> Ext_std__iter__Fuse<AffinePairIter> {{");
    println!("        Ext_std__iter__Fuse<AffinePairIter> {{ iter: Option<AffinePairIter>.Some(arg0) }}\n    }}");
    println!("    fn into_iter_max(move _arg0: AffinePairIter) -> Option<((i32, i32), i32)> {{ assert false }}");
    println!("    fn into_iter_min(move _arg0: AffinePairIter) -> Option<((i32, i32), i32)> {{ assert false }}");
    println!(
        "    fn into_iter_rev(move arg0: AffinePairIter) -> Ext_std__iter__Rev<AffinePairIter> {{"
    );
    println!("        Ext_std__iter__Rev<AffinePairIter> {{ iter: arg0 }}\n    }}");
    println!("}}");
    println!("impl BaTrait_std_iter_IntoIterator<i32, AffineDoubleIter> for AffineDoubleIter {{");
    println!("    fn into_iter(arg0: Self) -> AffineDoubleIter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineDoubleIter) -> Ext_std__iter__Enumerate<AffineDoubleIter> {{");
    println!(
        "        Ext_std__iter__Enumerate<AffineDoubleIter> {{ iter: arg0, count: 0 }}\n    }}"
    );
    println!("    fn into_iter_fuse(move arg0: AffineDoubleIter) -> Ext_std__iter__Fuse<AffineDoubleIter> {{");
    println!("        Ext_std__iter__Fuse<AffineDoubleIter> {{ iter: Option<AffineDoubleIter>.Some(arg0) }}\n    }}");
    println!(
        "    fn into_iter_max(move _arg0: AffineDoubleIter) -> Option<i32> {{ assert false }}"
    );
    println!(
        "    fn into_iter_min(move _arg0: AffineDoubleIter) -> Option<i32> {{ assert false }}"
    );
    println!("    fn into_iter_rev(move arg0: AffineDoubleIter) -> Ext_std__iter__Rev<AffineDoubleIter> {{");
    println!("        Ext_std__iter__Rev<AffineDoubleIter> {{ iter: arg0 }}\n    }}");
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
    println!("    fn into_iter(arg0: Self) -> AffineU8Iter {{ arg0 }}");
    println!("    fn into_iter_enumerate(move arg0: AffineU8Iter) -> Ext_std__iter__Enumerate<AffineU8Iter> {{");
    println!("        Ext_std__iter__Enumerate<AffineU8Iter> {{ iter: arg0, count: 0 }}\n    }}");
    println!(
        "    fn into_iter_fuse(move arg0: AffineU8Iter) -> Ext_std__iter__Fuse<AffineU8Iter> {{"
    );
    println!("        Ext_std__iter__Fuse<AffineU8Iter> {{ iter: Option<AffineU8Iter>.Some(arg0) }}\n    }}");
    println!("    fn into_iter_max(move arg0: AffineU8Iter) -> Option<u8> {{ affine_u8_max(move arg0) }}");
    println!("    fn into_iter_min(move arg0: AffineU8Iter) -> Option<u8> {{ affine_u8_min(move arg0) }}");
    println!(
        "    fn into_iter_rev(move arg0: AffineU8Iter) -> Ext_std__iter__Rev<AffineU8Iter> {{"
    );
    println!("        Ext_std__iter__Rev<AffineU8Iter> {{ iter: arg0 }}\n    }}");
    println!("}}");
    println!("impl BaTrait_std_hash_BuildHasher<AffineHasher> for AffineHasher {{  }}");
    println!("fn affine_probe(first: i32) -> AffineProbeIter {{ AffineProbeIter {{ values: [first, first + 1, first + 2, first + 3], at: 0 }} }}");
    println!("fn affine_probe_values(values: [i32; 4], at: u32) -> AffineProbeIter {{ AffineProbeIter {{ values: values, at: at }} }}");
    println!("fn affine_u8_values(values: [u8; 4], at: u32) -> AffineU8Iter {{ AffineU8Iter {{ values: values, at: at }} }}");
    println!("fn affine_double_values(values: [i32; 4], front: u32, back: u32) -> AffineDoubleIter {{ AffineDoubleIter {{ values: values, front: front, back: back }} }}");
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
    println!("    let mi2 = map_into_2<AffineProbeIter, i64>(move it)");
    println!("    assert mi2.iter.values[3] == 6");
    println!("    let mo = map_ok<AffineProbeIter, AffineUnitFn, i32, i64, bool>(move it, move AffineUnitFn {{  }})");
    println!("    assert mo.iter.values[0] == 3");
    println!("    let mo2 = map_ok_2<AffineProbeIter, AffineUnitFn, i32, i64, bool>(move it, move AffineUnitFn {{  }})");
    println!("    assert mo2.iter.values[3] == 6");
    println!(
        "    let up = update<AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})"
    );
    println!("    assert up.iter.values[0] == 3");
    println!(
        "    let up2 = update_2<AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})"
    );
    println!("    assert up2.iter.values[3] == 6");
    println!("    let mf = new_map_for_grouping<i32, AffineProbeIter, AffineUnitFn>(move it, move AffineUnitFn {{  }})");
    println!("    assert mf.iter.values[0] == 3");
    println!("    let gm = into_grouping_map_by_with_hasher<AffineProbeIter, i32, i32, AffineUnitFn, AffineHasher>(move it, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 9 }})");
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
    println!("    let ng = into_grouping_map_by_with_hasher<AffineNonCopyIter, u8, u8, AffineUnitFn, AffineHasher>(move n2, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 4 }})");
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
    println!("    let il = interleave_shortest_2<AffineProbeIter, i32, AffineProbeIter, AffineProbeIter>(move a, move b)");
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
    println!("    let il = interleave<i32, AffineProbeIter, AffineProbeIter, i32, AffineProbeIter, AffineProbeIter>(move left, move right)");
    println!("    assert !il.next_coming_from_j");
    println!("    assert match il.i.iter {{ .Some(v) => v.at == 1 && v.values[0] == 10, .None => false }}");
    println!("    assert match il.j.iter {{ .Some(v) => v.at == 2 && v.values[0] == 20, .None => false }}");
    println!("    let inputu8 = affine_u8_values([9, 3, 250, 1], 2)");
    println!("    let enu8 = enumerate<u8, AffineU8Iter, AffineU8Iter>(move inputu8)");
    println!("    assert enu8.count == 0 && enu8.iter.at == 2 && enu8.iter.values[0] == 9 && enu8.iter.values[2] == 250");
    println!("    let mixedleft = affine_probe_values([30, 31, 32, 33], 1)");
    println!("    let mixedright = affine_double_values([40, 41, 42, 43], 2, 4)");
    println!("    let mixed = interleave<i32, AffineProbeIter, AffineProbeIter, i32, AffineDoubleIter, AffineDoubleIter>(move mixedleft, move mixedright)");
    println!("    assert !mixed.next_coming_from_j");
    println!("    assert match mixed.i.iter {{ .Some(v) => v.at == 1 && v.values[0] == 30, .None => false }}");
    println!("    assert match mixed.j.iter {{ .Some(v) => v.front == 2 && v.back == 4 && v.values[0] == 40, .None => false }}");
    println!("}}");
}

mod copied_io_read {
    // Exact small methods copied from serde_json src/read.rs and src/iter.rs;
    // the real types are private, so the oracle instantiates this extraction.
    pub struct Position {
        pub line: usize,
        pub column: usize,
    }

    pub struct LineColIterator {
        pub line: usize,
        pub col: usize,
        pub start_of_line: usize,
    }

    impl LineColIterator {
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

    pub struct IoRead {
        pub iter: LineColIterator,
        pub ch: Option<u8>,
    }

    impl IoRead {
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
    let writer: Vec<u8> = Vec::new();
    let serializer = serde_json::Serializer::new(writer);
    drop(serializer);
    let mut io = copied_io_read::IoRead {
        iter: copied_io_read::LineColIterator {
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
    println!("impl BaTrait_core_io_Write for Vec<u8> {{  }}");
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
    println!("    assert io.ch.is_none() && read__IoRead_R__byte_offset<Vec<u8>>(io) == 27");
    println!("}}");
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("itertools") => {
            itertools_affine_constructors();
            itertools_copy_iterators();
            itertools_free_functions();
        }
        Some("json") => json_affine_constructors(),
        _ => {
            itertools_affine_constructors();
            itertools_copy_iterators();
            itertools_free_functions();
            json_affine_constructors();
        }
    }
}
