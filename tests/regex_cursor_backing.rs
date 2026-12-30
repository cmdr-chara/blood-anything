// Called only by the native test to observe two simultaneously live slices.
// Do not read, mutate or retain the buffers through these pointers.
#[unsafe(no_mangle)]
extern "C" fn compare(
    base: *const u8,
    original: usize,
    seen: *const u8,
    size: usize,
    offset: u64,
    end: u64,
) -> u64 {
    u64::from(
        end <= original as u64
            && end.checked_sub(offset) == Some(size as u64)
            && base.wrapping_add(offset as usize) == seen,
    )
}

#[link(name = "cursor", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn backing(mode: u8, x: *const u8, n: usize, lo: u64, hi: u64) -> u64;
}

fn main() {
    let kinds: u8 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut passed = 0;
    let mut traps = 0;
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        blood_thread_enter();
    }
    for mode in 0..=2 * kinds + 2 {
        for s in [
            "",
            "a",
            "abc",
            "éβδ",
            "abcéδé",
            "a very long dynamically constructed string here to check the full backing",
        ] {
            let text = s.to_owned();
            let n = text.len();
            let mut points = vec![0, n, 1.min(n), n / 2, n.saturating_sub(1)];
            points.extend([n + 1, usize::MAX]);
            points.sort_unstable();
            points.dedup();
            for &a in &points {
                for &b in &points {
                    // A dependency item can only hold a valid range.
                    if mode > 2 * kinds && (a > b || b > n) {
                        continue;
                    }
                    if mode == 2 * kinds + 2 && text.get(a..b).is_none() {
                        continue;
                    }
                    let span = regex_automata::Span { start: a, end: b };
                    let expected = std::panic::catch_unwind(|| {
                        if mode < kinds || mode >= 2 * kinds {
                            &text.as_bytes()[span]
                        } else {
                            text.as_str()[span].as_bytes()
                        }
                    });
                    let result = unsafe { backing(mode, text.as_ptr(), n, a as u64, b as u64) };
                    let trap = unsafe { blood_last_trap_code() };
                    if expected.is_err() {
                        assert_ne!(
                            trap, 0,
                            "missing trap, mode {mode}, size {n}, range {a}..{b}"
                        );
                        traps += 1;
                        continue;
                    }
                    assert_eq!(trap, 0, "mode {mode}, size {n}, range {a}..{b}");
                    assert_eq!(result, 1, "mode {mode}, size {n}, range {a}..{b}");
                    passed += 1;
                }
            }
        }
    }
    unsafe {
        blood_thread_leave();
    }
    std::panic::set_hook(previous);
    println!("backing checks {passed}, bounds and UTF-8 traps {traps}");
}
