#[path = "generated/bindings.rs"]
mod bridge;

fn main() {
    assert_eq!(bridge::add(19, 23), Ok(42));
    let mut dst = [0; 3];
    assert_eq!(bridge::copy_bytes(b"abcd", &mut dst), Ok(3));
    assert_eq!(&dst, b"abc");
    assert_eq!(bridge::copy_bytes(&[], &mut []), Ok(0));
}
