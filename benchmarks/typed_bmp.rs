//! Append the private Bitfield definition and its constructor from the
//! pinned image crate before compiling. See docs/status.md.
fn main() {
    println!("namespace baport");
    for len in 0..=8 {
        println!("test \"BMP length {len}\" {{");
        for shift in 0..=32 - len {
            let expected = Bitfield::from_len_shift(len, shift);
            let (factor, addend) = expected.factor_addend;
            println!(
                "    let b{shift} = codecs__bmp__decoder__Bitfield_from_len_shift({len}, {shift})"
            );
            println!("    assert b{shift}.len == {}", expected.len);
            println!("    assert b{shift}.shift == {}", expected.shift);
            println!("    assert b{shift}.factor_addend.0 == {factor}");
            println!("    assert b{shift}.factor_addend.1 == {addend}");
        }
        println!("}}");
    }
}
