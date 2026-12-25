use regex::{RegexSet, bytes::RegexSet as BytesRegexSet};

fn main() {
    let strings = RegexSet::new([r"^foo$", r"^bar$"]).unwrap();
    assert!(strings.matches("foo").matched_any());
    assert!(!strings.matches("baz").matched_any());

    let bytes = BytesRegexSet::new([r"^foo$", r"^bar$"]).unwrap();
    assert!(bytes.matches(b"foo").matched_any());
    assert!(!bytes.matches(b"baz").matched_any());
}
