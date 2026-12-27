use regex::{RegexSet, bytes::RegexSet as BytesRegexSet};

fn iterator_test(
    module: &str,
    matches_type: &str,
    mut iter: impl DoubleEndedIterator<Item = usize> + std::fmt::Debug,
) {
    let prefix = format!("regexset__{module}__SetMatches");
    println!(r#"test "{module} iterator debug tracks both cursors" {{"#);
    println!(
        "    let flags = Ext_regex_automata__PatternSet {{ len: 2u64, which: [false, true, false, true, false] }}"
    );
    println!("    let hits = {matches_type} {{ field0: flags }}");
    println!("    let it = {prefix}_into_iter(move hits)");
    let debug = format!("{prefix}IntoIter_fmt_debug");
    println!(r#"    assert {debug}(it) == "{iter:?}""#);
    let first = iter.next().unwrap();
    println!("    assert {prefix}IntoIter_next(mut it) == Option<u64>.Some({first}u64)");
    println!(r#"    assert {debug}(it) == "{iter:?}""#);
    let last = iter.next_back().unwrap();
    println!("    assert {prefix}IntoIter_next_back(mut it) == Option<u64>.Some({last}u64)");
    println!(r#"    assert {debug}(it) == "{iter:?}""#);
    assert_eq!(iter.next(), None);
    println!("    assert {prefix}IntoIter_next(mut it).is_none()");
    println!(r#"    assert {debug}(it) == "{iter:?}""#);
    println!("}}");
}

fn main() {
    let strings = RegexSet::new([r"^foo$", r"^bar$"]).unwrap();
    assert!(strings.matches("foo").matched_any());
    assert!(!strings.matches("baz").matched_any());

    let bytes = BytesRegexSet::new([r"^foo$", r"^bar$"]).unwrap();
    assert!(bytes.matches(b"foo").matched_any());
    assert!(!bytes.matches(b"baz").matched_any());

    let patterns = ["x", "a", "y", "b", "z"];
    let strings = RegexSet::new(patterns).unwrap();
    let bytes = BytesRegexSet::new(patterns).unwrap();
    iterator_test("string", "SetMatches_2", strings.matches("ab").into_iter());
    iterator_test("bytes", "SetMatches", bytes.matches(b"ab").into_iter());
}
