mod flatline;
#[unsafe(no_mangle)]
pub extern "C" fn flatline(bpm: u8) -> bool { flatline::flatline(bpm) }
