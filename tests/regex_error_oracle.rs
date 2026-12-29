extern crate alloc;

mod error;
use error::Error;
use regex_automata::meta::{BuildError, Regex};
use regex_syntax::hir::{Capture, Hir};

fn convert(err: BuildError) {
    match Error::from_meta_build_error(err) {
        Error::CompiledTooBig(n) => println!("limit {n}"),
        Error::Syntax(s) => println!("message {s:?}"),
    }
}

fn main() {
    for pattern in ["(", "abc(", "é(", "[", "a[", r"\p{Bogus}", r"abc\p{Bogus}"] {
        let err = Regex::new_many(&["ok", pattern]).unwrap_err();
        let pid = err.pattern().unwrap().as_usize();
        let (stage, kind, span) = match err.syntax_error().unwrap() {
            regex_syntax::Error::Parse(e) => ("ast", format!("{:?}", e.kind()), e.span()),
            regex_syntax::Error::Translate(e) => ("hir", format!("{:?}", e.kind()), e.span()),
            _ => panic!(),
        };
        let start = span.start;
        let end = span.end;
        assert_eq!((start.line, end.line), (1, 1));
        println!(
            "syntax {pid} {stage} {kind} {} {} {} {} {pattern:?}",
            start.offset, start.column, end.offset, end.column
        );
        convert(err);
    }
    for n in [0, 1, 17, 256, 1024] {
        let err = Regex::builder()
            .configure(Regex::config().nfa_size_limit(Some(n)))
            .build(r"\w+")
            .unwrap_err();
        assert_eq!(err.size_limit(), Some(n));
        println!("size {n}");
        convert(err);
    }
    for index in [i32::MAX as u32, u32::MAX] {
        let hir = Hir::capture(Capture {
            index,
            name: None,
            sub: Box::new(Hir::literal(b"x".to_vec())),
        });
        let err = Regex::builder().build_from_hir(&hir).unwrap_err();
        assert!(format!("{err:?}").contains("InvalidCaptureIndex"));
        println!("index {index}");
        convert(err);
    }
}
