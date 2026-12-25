use serde_core::de::Deserialize;
use std::io::{self, Read};

struct Source {
    bytes: &'static [u8],
    at: usize,
}

impl Source {
    fn new(bytes: &'static [u8]) -> Self {
        Self { bytes, at: 0 }
    }
}

impl Read for Source {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let left = self.bytes.len() - self.at;
        let n = left.min(out.len());
        out[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn main() {
    let mut de = serde_json::Deserializer::from_reader(Source::new(b"true"));
    assert!(matches!(bool::deserialize(&mut de), Ok(true)));

    let mut empty = serde_json::Deserializer::from_reader(Source::new(b""));
    let error = bool::deserialize(&mut empty).unwrap_err();
    assert_eq!(error.line(), 1);
    assert_eq!(error.column(), 0);
}
