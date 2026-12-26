use serde_json::Value;
use std::io;

fn main() {
    println!(
        "io_custom {}",
        serde_json::Error::io(io::Error::new(io::ErrorKind::InvalidData, "bad payload"))
    );
    println!(
        "io_kind {}",
        serde_json::Error::io(io::Error::from(io::ErrorKind::NotFound))
    );
    println!(
        "debug {:?}",
        serde_json::Error::io(io::Error::new(io::ErrorKind::InvalidData, "bad payload"))
    );
    for input in ["[", "\"\\q\"", "{"] {
        println!("err {}", serde_json::from_str::<Value>(input).unwrap_err());
    }
}
