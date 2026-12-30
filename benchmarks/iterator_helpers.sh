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
        assert_eq!(<(i32,) as TupleCollect>::collect_from_iter_no_buf(RangeProbe::new()), Some((10,)));
        assert_eq!(<(i32,) as TupleCollect>::collect_from_iter_no_buf(RangeProbe { at: 10, limit: 10 }), None);
        assert_eq!(<(i32,) as TupleCollect>::collect_from_iter(RangeProbe::new(), &mut []), Some((10,)));
        let mut unary = (7,);
        <(i32,) as TupleCollect>::left_shift_push(&mut unary, 9);
        assert_eq!(unary, (9,));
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

    #[test]
    fn headtail_private_probe_new() {
        let ht = HeadTail::new(10..12).unwrap();
        assert_eq!(ht.head, 10);
        assert_eq!(ht.tail.clone().next(), Some(11));
        assert!(HeadTail::new(10..10).is_none());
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
        fn next(&mut self) -> Option<i32> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(self.at)
        }
    }

    #[test]
    fn put_back_constructor_state() {
        let pb = put_back(Probe::new());
        assert!(pb.top.is_none());
        assert_eq!(pb.iter.at, 0);

        let mut pb = put_back(Probe::new());
        assert_eq!(pb.put_back(9), None);
        let (top, mut iter) = pb.into_parts();
        assert_eq!(top, Some(9));
        assert_eq!(iter.next(), Some(1));
        assert_eq!(iter.next(), Some(2));
        assert_eq!(iter.next(), None);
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

cat >> "$probe/itertools-private-src/tuple_impl.rs" <<'RS'

#[cfg(test)]
mod cycle_clone_private_probe {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CLONES: AtomicUsize = AtomicUsize::new(0);

    #[derive(Debug)]
    struct CloneProbe { at: i32 }
    impl CloneProbe { fn new() -> Self { Self { at: 0 } } }
    impl Clone for CloneProbe {
        fn clone(&self) -> Self {
            CLONES.fetch_add(1, Ordering::SeqCst);
            Self { at: self.at }
        }
    }
    impl Iterator for CloneProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at < 4 {
                let out = self.at;
                self.at += 1;
                Some(out)
            } else {
                None
            }
        }
        fn size_hint(&self) -> (usize, Option<usize>) {
            let left = (4 - self.at) as usize;
            (left, Some(left))
        }
    }
    impl ExactSizeIterator for CloneProbe {}

    #[test]
    fn cycle_clones_exactly_once_and_moves_the_original() {
        let circular = crate::tuple_impl::circular_tuple_windows::<_, (i32, i32)>(CloneProbe::new());
        assert_eq!(CLONES.load(Ordering::SeqCst), 1);
        drop(circular);
    }
}
RS

cat >> "$probe/itertools-private-src/exactly_one_err.rs" <<'RS'

#[cfg(test)]
mod exactly_one_error_private_probe {
    use super::ExactlyOneError;
    use either::Either;

    #[test]
    fn manual_state_lengths_and_count() {
        let left = ExactlyOneError::new(Some(Either::Left([10, 11])), 0..4);
        assert_eq!(left.additional_len(), 2);
        assert_eq!(left.size_hint(), (6, Some(6)));
        assert_eq!(left.count(), 6);

        let right = ExactlyOneError::new(Some(Either::Right(10)), 0..4);
        assert_eq!(right.additional_len(), 1);
        assert_eq!(right.count(), 5);

        let empty = ExactlyOneError::new(None, 0..4);
        assert_eq!(empty.additional_len(), 0);
        assert_eq!(empty.count(), 4);
    }
}
RS

cat >> "$probe/itertools-private-src/groupbylazy.rs" <<'RS'

#[cfg(test)]
mod group_inner_private_probe {
    use super::GroupInner;

    struct Probe { at: i32 }
    impl Probe { fn new() -> Self { Self { at: 0 } } }
    impl Iterator for Probe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(self.at)
        }
    }

    fn key(x: &i32) -> i32 { *x }

    fn make() -> GroupInner<i32, Probe, fn(&i32) -> i32> {
        GroupInner {
            key,
            iter: Probe::new(),
            current_key: None::<i32>,
            current_elt: None::<i32>,
            done: false,
            top_group: 0,
            oldest_buffered_group: 0,
            bottom_group: 0,
            buffer: Vec::new(),
            dropped_group: usize::MAX,
        }
    }

    #[test]
    fn next_element_sets_done() {
        let mut inner = make();
        assert_eq!(inner.next_element(), Some(1));
        assert!(!inner.done);
        assert_eq!(inner.next_element(), Some(2));
        assert!(!inner.done);
        assert_eq!(inner.next_element(), None);
        assert!(inner.done);
    }

    #[test]
    #[allow(deprecated)]
    fn fresh_group_state() {
        use crate::Itertools;
        let direct = super::new_chunks(10..14, 3);
        assert_eq!(direct.inner.borrow().key.size, 3);
        let chunks = (10..14).chunks(2);
        assert_eq!(chunks.index.get(), 0);
        assert_eq!(chunks.inner.borrow().key.size, 2);
        assert!(std::panic::catch_unwind(|| (10..14).chunks(0)).is_err());
        let pairs = (10..14).chunk_by(key);
        assert_eq!(pairs.index.get(), 0);
        assert_eq!(pairs.inner.borrow().iter.start, 10);
        let legacy = (10..14).group_by(key);
        assert!(legacy.inner.borrow().buffer.is_empty());
    }

    #[test]
    fn interleaved_buffered_groups() {
        let mut calls = 0;
        let groups = super::new(10..14, |x: &i32| { calls += 1; *x / 2 });
        let mut state = groups.inner.into_inner();
        assert_eq!(state.step(0), Some(10));
        assert_eq!(state.step(1), Some(12));
        assert_eq!(state.step(2), None);
        assert!(state.done);
        assert_eq!(state.step(1), Some(13));
        assert_eq!(state.step(1), None);
        assert_eq!(state.oldest_buffered_group, 0);
        assert_eq!(state.lookup_buffer(0), Some(11));
        assert_eq!(state.lookup_buffer(0), None);
        assert_eq!((state.bottom_group, state.oldest_buffered_group), (2, 2));
        assert!(state.buffer.is_empty());
        assert_eq!(state.step(0), None);
        assert_eq!(calls, 4);
    }

    #[test]
    fn compact_only_expired_slots() {
        let mut state = make();
        state.buffer = [vec![], vec![], vec![20, 21], vec![], vec![40]]
            .into_iter().map(Vec::into_iter).collect();
        assert_eq!(state.lookup_buffer(0), None);
        assert_eq!((state.bottom_group, state.oldest_buffered_group), (2, 2));
        assert_eq!(state.buffer.len(), 3);
        assert_eq!(state.lookup_buffer(2), Some(20));
        assert_eq!(state.lookup_buffer(4), Some(40));
        assert_eq!(state.lookup_buffer(2), Some(21));
        assert_eq!(state.lookup_buffer(2), None);
        assert_eq!(state.bottom_group, 5);
        assert!(state.buffer.is_empty());
    }

    #[test]
    fn push_next_group_fills_gaps() {
        let mut inner = make();
        inner.push_next_group(vec![1, 2]);
        assert_eq!(inner.buffer.len(), 1);
        assert_eq!(inner.bottom_group, 0);
        assert_eq!(inner.oldest_buffered_group, 0);
        assert_eq!(inner.buffer[0].as_slice(), &[1, 2]);

        let mut gaps = make();
        gaps.top_group = 2;
        gaps.push_next_group(vec![3]);
        assert_eq!(gaps.buffer.len(), 1);
        assert_eq!(gaps.bottom_group, 2);
        assert_eq!(gaps.oldest_buffered_group, 2);
        assert_eq!(gaps.buffer[0].as_slice(), &[3]);

        let mut nonempty = make();
        nonempty.top_group = 2;
        nonempty.buffer.push(vec![9].into_iter());
        nonempty.push_next_group(vec![4]);
        assert_eq!(nonempty.buffer.len(), 3);
        assert_eq!(nonempty.buffer[0].as_slice(), &[9]);
        assert_eq!(nonempty.buffer[1].as_slice(), &[]);
        assert_eq!(nonempty.buffer[2].as_slice(), &[4]);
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
cat >> "$probe/itertools-private-src/groupbylazy.rs" <<'RS'

#[cfg(test)]
mod drop_group_private_probe {
    use super::GroupInner;

    #[test]
    fn drop_group_private_probe_keeps_maximum() {
        let mut inner = GroupInner {
            key: |_x: &i32| 0i32,
            iter: 0i32..0i32,
            current_key: None::<i32>,
            current_elt: None::<i32>,
            done: false,
            top_group: 0,
            oldest_buffered_group: 0,
            bottom_group: 0,
            buffer: Vec::new(),
            dropped_group: !0,
        };
        inner.drop_group(3);
        assert_eq!(inner.dropped_group, 3);
        inner.drop_group(2);
        assert_eq!(inner.dropped_group, 3);
        inner.drop_group(5);
        assert_eq!(inner.dropped_group, 5);
    }
}
RS
cat >> "$probe/itertools-private-src/lazy_buffer.rs" <<'RS'

#[cfg(test)]
mod fuse_private_probe {
    use super::LazyBuffer;

    #[derive(Clone, Copy, Debug)]
    struct UnfusedProbe { calls: usize }
    impl Iterator for UnfusedProbe {
        type Item = i32;
        fn next(&mut self) -> Option<Self::Item> {
            self.calls += 1;
            if self.calls == 1 { None } else if self.calls <= 5 { Some(70 + self.calls as i32) } else { None }
        }
    }

    #[test]
    fn fuse_private_probe_keeps_inner_exhausted() {
        let mut lazy = LazyBuffer::new(UnfusedProbe { calls: 0 });
        assert_eq!(lazy.len(), 0);
        assert!(!lazy.get_next());
        assert!(!lazy.get_next());
        assert_eq!(lazy.len(), 0);
    }

    #[test]
    fn lazy_buffer_private_probe_len_and_size_hint() {
        let mut lazy = LazyBuffer::new(0..4);
        assert_eq!(lazy.len(), 0);
        assert_eq!(lazy.size_hint(), (4, Some(4)));
        assert!(lazy.get_next());
        assert_eq!(lazy.len(), 1);
        assert_eq!(lazy.size_hint(), (4, Some(4)));
    }
}
RS
cat >> "$probe/itertools-private-src/lib.rs" <<'RS'

#[cfg(test)]
mod nested_constructor_private_probe {
    use crate::Itertools;
    use crate::adaptors::positions;
    use crate::flatten_ok::flatten_ok;
    use crate::pad_tail::pad_using;
    use crate::tuple_impl::{circular_tuple_windows, tuples};
    use crate::zip_longest::zip_longest;

    #[test]
    fn nested_constructor_private_probe_states_and_iteration() {
        let pos = positions(0..4, |x| x % 2 == 0);
        assert_eq!(pos.collect::<Vec<_>>(), vec![0, 2]);

        let flat = flatten_ok(std::iter::once(Ok::<_, bool>(vec![1, 2])));
        assert_eq!(flat.collect::<Vec<_>>(), vec![Ok(1), Ok(2)]);

        let padded = pad_using(0..2, 4, |i| i as i32 + 10);
        assert_eq!(padded.collect::<Vec<_>>(), vec![0, 1, 12, 13]);

        let longest = zip_longest(0..2, 10..14);
        assert_eq!(
            longest.collect::<Vec<_>>(),
            vec![
                crate::EitherOrBoth::Both(0, 10),
                crate::EitherOrBoth::Both(1, 11),
                crate::EitherOrBoth::Right(12),
                crate::EitherOrBoth::Right(13),
            ]
        );

        let tuple_source = tuples::<_, (i32, i32)>(0..4);
        assert_eq!(tuple_source.collect::<Vec<_>>(), vec![(0, 1), (2, 3)]);
        let circular = circular_tuple_windows::<_, (i32, i32)>(0..4);
        assert_eq!(circular.collect::<Vec<_>>(), vec![(0, 1), (1, 2), (2, 3), (3, 0)]);
    }
}
RS
cat >> "$probe/itertools-private-src/adaptors/mod.rs" <<'RS'

#[cfg(test)]
mod fused_constructor_private_probe {
    use super::{Tuple2Combination, Tuple3Combination, Tuple4Combination, Tuple5Combination, Tuple6Combination, Tuple7Combination, Tuple8Combination, Tuple9Combination, Tuple10Combination, Tuple11Combination, Tuple12Combination};
    use std::iter::Fuse;

    #[derive(Clone, Copy, Debug)]
    struct ConstructorProbe { at: i32, limit: i32 }
    impl ConstructorProbe { fn new() -> Self { Self { at: 0, limit: 4 } } }
    impl Iterator for ConstructorProbe {
        type Item = i32;
        fn next(&mut self) -> Option<i32> {
            if self.at >= self.limit { return None; }
            self.at += 1;
            Some(self.at)
        }
        fn count(self) -> usize { (self.limit - self.at) as usize }
    }

    #[test]
    fn fused_constructor_private_probe_counts() {
        let combo2 = <Tuple2Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo2.count(), 6);
        let combo3 = <Tuple3Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo3.count(), 4);
        let combo4 = <Tuple4Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo4.count(), 1);
        let combo5 = <Tuple5Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo5.count(), 0);
        let combo6 = <Tuple6Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo6.count(), 0);
        let combo7 = <Tuple7Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo7.count(), 0);
        let combo8 = <Tuple8Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo8.count(), 0);
        let combo9 = <Tuple9Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo9.count(), 0);
        let combo10 = <Tuple10Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo10.count(), 0);
        let combo11 = <Tuple11Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo11.count(), 0);
        let combo12 = <Tuple12Combination<Fuse<ConstructorProbe>> as From<ConstructorProbe>>::from(ConstructorProbe::new());
        assert_eq!(combo12.count(), 0);
    }
}
RS

cat >> "$probe/itertools-private-src/lazy_buffer.rs" <<'RS'

#[cfg(test)]
mod lazy_private_probe {
    use super::LazyBuffer;

    #[test]
    fn lazy_private_probe_count() {
        assert_eq!(LazyBuffer::new(10..13).count(), 3);
        let mut prefilled = LazyBuffer::new(10..12);
        prefilled.buffer.push(8);
        prefilled.buffer.push(9);
        assert_eq!(prefilled.count(), 4);
    }

    #[test]
    fn lazy_private_probe_get_at_exact() {
        let mut pool = LazyBuffer::new(10..13);
        pool.buffer.push(10);
        pool.buffer.push(11);
        pool.buffer.push(12);
        assert_eq!(pool.get_at(&[1usize, 2]), vec![11, 12]);
    }
}
RS
cat >> "$probe/itertools-private-src/combinations.rs" <<'RS'

#[cfg(test)]
mod combinations_private_probe {
    use super::{combinations, remaining_for, CombinationsGeneric, PoolIndex};
    use crate::lazy_buffer::LazyBuffer;
    use crate::Itertools;

    #[test]
    fn combinations_private_probe_new() {
        let c = CombinationsGeneric::new(10..13, vec![0usize, 2]);
        assert!(c.first);
        assert_eq!(c.indices, vec![0, 2]);
        assert_eq!(c.pool.len(), 0);
        assert_eq!(c.n(), 0);
    }

    #[test]
    fn combinations_private_probe_exact_counts() {
        assert_eq!(remaining_for(3, true, &[0, 1]), Some(3));
        assert_eq!(remaining_for(4, true, &[0, 1]), Some(6));
        assert_eq!(remaining_for(4, false, &[0, 1]), Some(5));
        assert_eq!(remaining_for(4, false, &[1, 2]), Some(2));
        assert_eq!(remaining_for(1, true, &[0, 1]), Some(0));
        let wide: Vec<usize> = (0..30).collect();
        assert_eq!(remaining_for(100, false, &wide), None);

        let c = combinations(10..14, 2);
        assert!(c.first);
        assert_eq!(c.indices, vec![0, 1]);
        assert_eq!(c.pool.len(), 0);
        assert_eq!(c.size_hint(), (6, Some(6)));
        assert_eq!(combinations(10..14, 2).count(), 6);
        assert_eq!(combinations(10..14, 2).n_and_count(), (4, 6));

        let cm = (10..14).combinations(2);
        assert!(cm.first);
        assert_eq!(cm.indices, vec![0, 1]);
    }

    #[test]
    fn combinations_private_probe_exact_extract() {
        let mut pool = LazyBuffer::new(10..13);
        assert!(pool.get_next());
        assert!(pool.get_next());
        assert!(pool.get_next());
        let indices = vec![0usize, 2];
        assert_eq!(<Vec<usize> as PoolIndex<i32>>::extract_item(&indices, &pool), vec![10, 12]);
        let boxed: Box<[usize]> = vec![0usize, 2].into_boxed_slice();
        assert_eq!(<Box<[usize]> as PoolIndex<i32>>::extract_item(&boxed, &pool), vec![10, 12]);
    }

    #[derive(Debug)]
    struct ExtractItemProbe { value: i32, cloned: i32 }
    impl Clone for ExtractItemProbe {
        fn clone(&self) -> Self {
            Self { value: self.value, cloned: self.cloned + 1 }
        }
    }
    struct ExtractIteratorProbe { at: i32 }
    impl Iterator for ExtractIteratorProbe {
        type Item = ExtractItemProbe;
        fn next(&mut self) -> Option<ExtractItemProbe> {
            if self.at >= 2 { return None; }
            self.at += 1;
            Some(ExtractItemProbe { value: self.at, cloned: 0 })
        }
    }

    #[test]
    fn combinations_private_probe_extract_clone_order() {
        let mut pool = LazyBuffer::new(ExtractIteratorProbe { at: 0 });
        assert!(pool.get_next());
        assert!(pool.get_next());
        let out = <Vec<usize> as PoolIndex<ExtractItemProbe>>::extract_item(&vec![1usize, 0], &pool);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].value, out[0].cloned), (2, 1));
        assert_eq!((out[1].value, out[1].cloned), (1, 1));
    }
}
RS
cat >> "$probe/itertools-private-src/combinations_with_replacement.rs" <<'RS'

#[cfg(test)]
mod replacement_private_probe {
    use super::CombinationsWithReplacementGeneric;

    #[test]
    fn replacement_private_probe_new() {
        let c = CombinationsWithReplacementGeneric::new(10..13, vec![0usize, 2]);
        assert!(c.first);
        assert_eq!(c.indices, vec![0, 2]);
        assert_eq!(c.pool.len(), 0);
    }

    #[test]
    fn replacement_private_probe_constructor_exact() {
        let c = super::combinations_with_replacement(10..14, 2);
        assert!(c.first);
        assert_eq!(&*c.indices, &[0, 0]);
        assert_eq!(c.pool.len(), 0);
        let cm = crate::Itertools::combinations_with_replacement(10..14, 2);
        assert!(cm.first);
        assert_eq!(&*cm.indices, &[0, 0]);
    }
}
RS

cat >> "$probe/itertools-private-src/permutations.rs" <<'RS'

#[cfg(test)]
mod permutations_private_probe {
    use super::{permutations, PermutationState};
    use crate::Itertools;

    #[test]
    fn permutations_private_probe_exact() {
        let p = permutations(10..14, 2);
        assert!(matches!(p.state, PermutationState::Start { k: 2 }));
        assert_eq!(p.vals.len(), 0);
        assert_eq!(p.size_hint(), (12, Some(12)));
        assert_eq!(permutations(10..14, 2).count(), 12);
        let pm = (10..14).permutations(2);
        assert!(matches!(pm.state, PermutationState::Start { k: 2 }));
    }

    #[test]
    fn permutation_state_size_hint_exact() {
        assert_eq!(PermutationState::Start { k: 2 }.size_hint_for(4), (12, Some(12)));
        assert_eq!(PermutationState::Start { k: 5 }.size_hint_for(4), (0, Some(0)));
        assert_eq!(PermutationState::Buffered { k: 2, min_n: 3 }.size_hint_for(4), (10, Some(10)));
        let loaded = PermutationState::Loaded {
            indices: vec![0usize, 1, 2, 3].into_boxed_slice(),
            cycles: vec![2usize, 1].into_boxed_slice(),
        };
        assert_eq!(loaded.size_hint_for(4), (7, Some(7)));
        assert_eq!(PermutationState::End.size_hint_for(4), (0, Some(0)));
        assert_eq!(PermutationState::Start { k: 50 }.size_hint_for(100), (usize::MAX, None));
    }
}
RS
cat >> "$probe/itertools-private-src/powerset.rs" <<'RS'

#[cfg(test)]
mod powerset_private_probe {
    use super::{powerset, remaining_for};
    use crate::Itertools;

    #[test]
    fn powerset_private_probe_exact() {
        let p = powerset(10..14);
        assert_eq!(p.combs.k(), 0);
        assert_eq!(p.combs.n(), 0);
        let pm = (10..14).powerset();
        assert_eq!(pm.combs.k(), 0);
        assert_eq!(pm.combs.n(), 0);
        assert_eq!(remaining_for(3, 0), Some(7));
        assert_eq!(remaining_for(4, 1), Some(11));
        assert_eq!(remaining_for(2, 2), Some(0));
        assert_eq!(remaining_for(100, 0), None);
    }
}
RS

either_rlib=$(find "$probe/target/debug" -name 'libeither-*.rlib' | head -n 1)
# Nightly can leave only a metadata stub in the rlib.
set -- --extern either="$either_rlib"
either_metadata="${either_rlib%.rlib}.rmeta"
if [ -f "$either_metadata" ]; then
    set -- "$@" --extern either="$either_metadata"
fi
rustc --edition 2021 --test "$probe/itertools-private-src/lib.rs" \
    "$@" \
    --cfg 'feature="use_std"' --cfg 'feature="use_alloc"' \
    -o "$probe/itertools-private-test"
"$probe/itertools-private-test" tuple_count_overflow_panics --quiet
"$probe/itertools-private-test" private_probe --quiet

mkdir -p "$probe/package"
cp "$package/port.blood" "$probe/package/port.blood"
cp "$package/package.blood" "$probe/package/package.blood"
cat benchmarks/iterator_tests.append.blood >> "$probe/package/port.blood"
(cd "$probe/package" && BLOOD_NO_VERDICT_CACHE=1 blood test port.blood --engine native --db "$probe/iterator.db")

mkdir -p "$probe/panicpackage"
cp "$package/port.blood" "$probe/panicpackage/port.blood"
cp "$package/package.blood" "$probe/panicpackage/package.blood"
cat benchmarks/iterator_panic_tests.append.blood >> "$probe/panicpackage/port.blood"
for panic_test in 'tuple count overflow' 'inclusive range index start zero end max panics'; do
    panic_log="$probe/panic-$(printf '%s' "$panic_test" | tr ' ' '-').out"
    set +e
    rm -rf "$probe/panic.db"
    (cd "$probe/panicpackage" && BLOOD_NO_VERDICT_CACHE=1 blood test "$panic_test" --engine native --db "$probe/panic.db") > "$panic_log" 2>&1
    panic_status=$?
    set -e
    if [ "$panic_status" -eq 0 ]; then
        echo "$panic_test did not trap" >&2
        exit 1
    fi
    grep -q 'blood trap:' "$panic_log"
done
