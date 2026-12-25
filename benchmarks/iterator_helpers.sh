#!/bin/sh
# Run the Rust oracle for generic iterator witnesses, then append the matching
# Blood witness tests to a generated itertools package and execute them.
# Usage: sh benchmarks/iterator_helpers.sh /path/to/benchclones /path/to/workdir /path/to/generated-itertools
set -eu
src=$1
probe=$2
package=$3
mkdir -p "$probe/src"
cp benchmarks/iterator_oracle.rs "$probe/src/main.rs"
cat > "$probe/Cargo.toml" <<CARGO
[package]
name = "iterator-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
itertools = { path = "$src/itertools" }
CARGO
cargo run --offline --quiet --manifest-path "$probe/Cargo.toml"

# TupleCombination overflow is reachable only through the crate-private,
# unfused constructor. Compile the original sources as one test crate so the
# probe is inside the same crate and can name that constructor.
rm -rf "$probe/itertools-private-src"
cp -a "$src/itertools/src" "$probe/itertools-private-src"
cat >> "$probe/itertools-private-src/tuple_impl.rs" <<'RS'

#[cfg(test)]
mod collect_private_probe {
    use super::TupleCollect;

    #[derive(Clone, Copy, Debug)]
    struct RangeProbe { at: i32, limit: i32 }
    impl RangeProbe {
        fn new() -> Self { Self { at: 10, limit: 30 } }
        fn short() -> Self { Self { at: 10, limit: 11 } }
    }
    impl Iterator for RangeProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= self.limit { return None; }
            let out = self.at;
            self.at += 1;
            Some(out)
        }
    }

    #[test]
    fn collect_private_probe_order() {
        assert_eq!(<(i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11)));
        assert_eq!(<(i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12)));
        assert_eq!(<(i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13)));
        assert_eq!(<(i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16, 17)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16, 17, 18)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16, 17, 18, 19)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21)));
        assert_eq!(<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::short()), None);
    }
}
RS
cat >> "$probe/itertools-private-src/adaptors/coalesce.rs" <<'RS'

#[cfg(test)]
mod constructor_private_probe {
    use super::{coalesce, dedup, dedup_by, dedup_by_key, dedup_by_with_count, dedup_with_count};
    use crate::Itertools;

    #[derive(Clone, Copy, Debug)]
    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= 4 { return None; }
            self.at += 1;
            Some(self.at)
        }
    }

    #[derive(Clone, Copy, Debug)]
    struct Pred { seed: i32 }

    #[test]
    fn constructor_private_probe_states() {
        let c = coalesce(Probe::new(), Pred { seed: 7 });
        assert_eq!(c.iter.at, 0);
        assert!(c.last.is_none());
        assert_eq!(c.f.seed, 7);

        let db = dedup_by(Probe::new(), Pred { seed: 8 });
        assert_eq!(db.iter.at, 0);
        assert!(db.last.is_none());
        assert_eq!(db.f.0.seed, 8);

        let dbk = dedup_by_key(Probe::new(), Pred { seed: 9 });
        assert_eq!(dbk.iter.at, 0);
        assert!(dbk.last.is_none());
        assert_eq!(dbk.f.0.0.seed, 9);

        let dd = dedup(Probe::new());
        assert_eq!(dd.iter.at, 0);
        assert!(dd.last.is_none());

        let dbc = dedup_by_with_count(Probe::new(), Pred { seed: 10 });
        assert_eq!(dbc.iter.at, 0);
        assert!(dbc.last.is_none());
        assert_eq!(dbc.f.0.seed, 10);

        let dwc = dedup_with_count(Probe::new());
        assert_eq!(dwc.iter.at, 0);
        assert!(dwc.last.is_none());

        let c2 = Probe::new().coalesce(|a, _| Ok::<_, (i32, i32)>(a));
        assert_eq!(c2.iter.at, 0);
        assert!(c2.last.is_none());
        let dd2 = Probe::new().dedup();
        assert_eq!(dd2.iter.at, 0);
        assert!(dd2.last.is_none());
        let db2 = Probe::new().dedup_by(|_, _| true);
        assert_eq!(db2.iter.at, 0);
        assert!(db2.last.is_none());
        let dbk2 = Probe::new().dedup_by_key(|x| *x);
        assert_eq!(dbk2.iter.at, 0);
        assert!(dbk2.last.is_none());
        let dwc2 = Probe::new().dedup_with_count();
        assert_eq!(dwc2.iter.at, 0);
        assert!(dwc2.last.is_none());
        let dbc2 = Probe::new().dedup_by_with_count(|_, _| true);
        assert_eq!(dbc2.iter.at, 0);
        assert!(dbc2.last.is_none());
    }
}
RS
cat >> "$probe/itertools-private-src/adaptors/mod.rs" <<'RS'

#[cfg(test)]
mod cartesian_private_probe {
    use super::cartesian_product;

    #[derive(Copy, Debug)]
    struct CloneProbe { at: i32, cloned: i32 }
    impl CloneProbe { fn new() -> Self { Self { at: 0, cloned: 0 } } }
    impl Clone for CloneProbe {
        fn clone(&self) -> Self {
            Self { at: self.at, cloned: self.cloned + 1 }
        }
    }
    impl Iterator for CloneProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(self.at)
        }
    }

    #[test]
    fn cartesian_private_probe_clone_state() {
        let product = cartesian_product(CloneProbe::new(), CloneProbe::new());
        assert!(product.a_cur.is_none());
        assert_eq!(product.a.cloned, 0);
        assert_eq!(product.b.cloned, 1);
        assert_eq!(product.b_orig.cloned, 0);
        assert_eq!(product.b.at, 0);
        assert_eq!(product.b_orig.at, 0);
    }
}
RS
cat >> "$probe/itertools-private-src/kmerge_impl.rs" <<'RS'

#[cfg(test)]
mod headtail_private_probe {
    use super::HeadTail;

    #[derive(Copy, Debug)]
    struct CloneProbe { at: i32, cloned: i32 }
    impl Clone for CloneProbe {
        fn clone(&self) -> Self {
            Self { at: self.at, cloned: self.cloned + 1 }
        }
    }
    impl Iterator for CloneProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(self.at)
        }
    }

    #[derive(Copy, Debug)]
    struct ItemCloneProbe { value: i32, cloned: i32 }
    impl Clone for ItemCloneProbe {
        fn clone(&self) -> Self {
            Self { value: self.value, cloned: self.cloned + 1 }
        }
    }

    #[derive(Copy, Debug)]
    struct ItemProbe { at: i32, cloned: i32 }
    impl Clone for ItemProbe {
        fn clone(&self) -> Self {
            Self { at: self.at, cloned: self.cloned + 1 }
        }
    }
    impl Iterator for ItemProbe {
        type Item = ItemCloneProbe;
        fn next(&mut self) -> Option<ItemCloneProbe> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(ItemCloneProbe { value: self.at, cloned: 0 })
        }
    }

    #[test]
    fn headtail_private_probe_clone_state() {
        let source = HeadTail { head: 9, tail: CloneProbe { at: 0, cloned: 0 } };
        let copied = source.clone();
        assert_eq!(copied.head, 9);
        assert_eq!(copied.tail.at, 0);
        assert_eq!(copied.tail.cloned, 1);
        assert_eq!(source.tail.cloned, 0);

        let with_item = HeadTail {
            head: ItemCloneProbe { value: 4, cloned: 0 },
            tail: ItemProbe { at: 0, cloned: 0 },
        };
        let copied = with_item.clone();
        assert_eq!(copied.head.value, 4);
        assert_eq!(copied.head.cloned, 1);
        assert_eq!(with_item.head.cloned, 0);
        assert_eq!(copied.tail.cloned, 1);
        assert_eq!(with_item.tail.cloned, 0);
    }
}
RS
cat >> "$probe/itertools-private-src/lib.rs" <<'RS'

#[cfg(test)]
mod tuple_private_probe {
    use crate::adaptors::Tuple2Combination;

    #[derive(Clone, Copy, Debug)]
    struct HugeCountProbe;
    impl Iterator for HugeCountProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
        fn count(self) -> usize { usize::MAX }
    }

    #[test]
    fn tuple_count_overflow_panics() {
        let result = std::panic::catch_unwind(|| {
            let tc: Tuple2Combination<HugeCountProbe> = Tuple2Combination::from(HugeCountProbe);
            tc.count()
        });
        assert!(result.is_err());
    }
}
RS
cat >> "$probe/itertools-private-src/adaptors/mod.rs" <<'RS'

#[cfg(test)]
mod free_constructor_private_probe {
    use super::put_back;

    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
    }

    #[test]
    fn put_back_constructor_state() {
        let pb = put_back(Probe::new());
        assert!(pb.top.is_none());
        assert_eq!(pb.iter.at, 0);
    }
}
RS
cat >> "$probe/itertools-private-src/put_back_n_impl.rs" <<'RS'

#[cfg(test)]
mod put_back_n_constructor_private_probe {
    use super::put_back_n;

    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
    }

    #[test]
    fn put_back_n_constructor_state() {
        let pb = put_back_n(Probe::new());
        assert!(pb.top.is_empty());
        assert_eq!(pb.iter.at, 0);
    }
}
RS
cat >> "$probe/itertools-private-src/intersperse.rs" <<'RS'

#[cfg(test)]
mod intersperse_constructor_private_probe {
    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
    }

    #[test]
    fn intersperse_constructor_state() {
        let it = crate::free::intersperse(Probe::new(), 99);
        assert!(it.peek.is_none());
        assert_eq!(it.element.0, 99);
    }
}
RS
cat >> "$probe/itertools-private-src/flatten_ok.rs" <<'RS'

#[cfg(test)]
mod flatten_ok_constructor_private_probe {
    use super::flatten_ok;

    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> { None }
    }

    struct EmptyNested;
    impl Iterator for EmptyNested {
        type Item = Result<Probe, bool>;
        fn next(&mut self) -> Option<Self::Item> { None }
    }

    #[test]
    fn flatten_ok_constructor_state() {
        let it = flatten_ok(EmptyNested);
        assert!(it.inner_front.is_none());
        assert!(it.inner_back.is_none());
        let forwarded = crate::Itertools::flatten_ok(EmptyNested);
        assert!(forwarded.inner_front.is_none());
        assert!(forwarded.inner_back.is_none());
    }
}
RS
either_rlib=$(find "$probe/target/debug" -name 'libeither-*.rlib' | head -n 1)
rustc --edition 2021 --test "$probe/itertools-private-src/lib.rs" \
    --extern either="$either_rlib" \
    --cfg 'feature="use_std"' --cfg 'feature="use_alloc"' \
    -o "$probe/itertools-private-test"
"$probe/itertools-private-test" tuple_count_overflow_panics --quiet
"$probe/itertools-private-test" private_probe --quiet

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/iterator_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && blood test port.blood)

mkdir -p "$probe/panicpackage"
cp "$package/port.blood" "$probe/panicpackage/port.blood"
cp "$package/package.blood" "$probe/panicpackage/package.blood"
cat benchmarks/iterator_panic_tests.append.blood >> "$probe/panicpackage/port.blood"
set +e
(cd "$probe/panicpackage" && blood test 'tuple count overflow' --engine native) > "$probe/tuple-panic.out" 2>&1
panic_status=$?
set -e
if [ "$panic_status" -eq 0 ]; then
    echo "tuple count overflow did not trap" >&2
    exit 1
fi
grep -q 'blood trap:' "$probe/tuple-panic.out"
