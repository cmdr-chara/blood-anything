//! Run as a Cargo example against the pinned chess-tui workspace.
use chess_tui::utils::{
    convert_position_into_notation, get_int_from_char, normalize_lowercase_to_san,
};

fn main() {
    println!("namespace ba_chess_tui");
    for from in 0..64 {
        println!("test \"notation from {from}\" {{");
        for to in 0..64 {
            let position = format!("{}{}{}{}", from / 8, from % 8, to / 8, to % 8);
            let expected = convert_position_into_notation(&position);
            println!("    assert convert_position_into_notation({position:?}) == {expected:?}");
        }
        println!("}}");
    }
    println!("test \"character conversion\" {{");
    for ch in "abcdefgh12345678z0é".chars() {
        let expected = get_int_from_char(Some(ch));
        let scalar = u32::from(ch);
        println!("    assert get_int_from_char(.Some({scalar})) == {expected}u8");
    }
    let absent = get_int_from_char(None);
    println!("    assert get_int_from_char(.None) == {absent}u8");
    println!("}}");
    println!("test \"notation normalization\" {{");
    for san in [
        "", "  ", "b4", "e4", "nf3", "0-0", "o-o-O", " c8=q+ ", "bxf7#", "é4",
    ] {
        let expected = normalize_lowercase_to_san(san);
        println!("    assert normalize_lowercase_to_san({san:?}) == {expected:?}");
    }
    println!("}}");
}
