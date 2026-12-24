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

fn prelude() {
    println!("@derive(Copy)\npub struct AffineProbeIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct AffinePairIter {{ values: [i32; 4], at: u32 }}");
    println!("pub struct AffineNonCopyIter {{ values: Vec<u8>, at: u32 }}");
    println!("@derive(Copy)\npub struct AffineUnitFn {{  }}");
    println!("@derive(Copy)\npub struct AffineHasher {{ seed: u64 }}");
    println!("impl BaTrait_Itertools for AffineProbeIter {{  }}");
    println!("impl BaTrait_Itertools for AffineNonCopyIter {{  }}");
    println!("impl BaTrait_std_iter_IntoIterator<i32, AffineProbeIter> for AffineProbeIter {{");
    println!("    fn into_iter(arg0: Self) -> AffineProbeIter {{ arg0 }}");
    println!("}}");
    println!("impl BaTrait_std_iter_IntoIterator<((i32, i32), i32), AffinePairIter> for AffinePairIter {{");
    println!("    fn into_iter(arg0: Self) -> AffinePairIter {{ arg0 }}");
    println!("}}");
    println!("impl BaTrait_std_hash_BuildHasher<AffineHasher> for AffineHasher {{  }}");
    println!("fn affine_probe(first: i32) -> AffineProbeIter {{ AffineProbeIter {{ values: [first, first + 1, first + 2, first + 3], at: 0 }} }}");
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
    println!("    let gm = into_grouping_map_by_with_hasher<AffineProbeIter, i32, i32, AffineUnitFn, AffineHasher, AffineHasher>(move it, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 9 }})");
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
    println!("    let ng = into_grouping_map_by_with_hasher<AffineNonCopyIter, u8, u8, AffineUnitFn, AffineHasher, AffineHasher>(move n2, move AffineUnitFn {{  }}, move AffineHasher {{ seed: 4 }})");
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
        }
        Some("json") => json_affine_constructors(),
        _ => {
            itertools_affine_constructors();
            itertools_copy_iterators();
            json_affine_constructors();
        }
    }
}
