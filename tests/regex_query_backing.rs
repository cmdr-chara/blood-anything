use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
static CALLED: AtomicUsize = AtomicUsize::new(0);
static METADATA: AtomicUsize = AtomicUsize::new(0);
static SIZED: AtomicUsize = AtomicUsize::new(0);
static OFFSET: AtomicUsize = AtomicUsize::new(0);
static EARLY: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
extern "C" fn sizing() -> u64 {
    let first = SIZED.fetch_add(1, Relaxed) == 0;
    u64::from(first && CALLED.load(Relaxed) == 0)
}

#[unsafe(no_mangle)]
extern "C" fn metadata_seen() -> u64 {
    let first = METADATA.fetch_add(1, Relaxed) == 0;
    u64::from(first && SIZED.load(Relaxed) == 1 && CALLED.load(Relaxed) == 1)
}

#[unsafe(no_mangle)]
extern "C" fn compare(
    base: *const u8,
    length: usize,
    seen: *const u8,
    got: usize,
    start: u64,
    end: u64,
    earliest: bool,
) -> u64 {
    CALLED.fetch_add(1, Relaxed);
    u64::from(
        base == seen
            && length == got
            && end == length as u64
            && OFFSET.load(Relaxed) == start as usize
            && EARLY.load(Relaxed) == earliest as usize,
    )
}

#[unsafe(no_mangle)]
extern "C" fn same(
    base: *const u8,
    n: usize,
    seen: *const u8,
    m: usize,
    start: u64,
    end: u64,
) -> u64 {
    u64::from(
        start <= end
            && end <= n as u64
            && end - start == m as u64
            && seen == base.wrapping_add(start as usize),
    )
}

#[link(name = "query", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn inspect_flags(
        mode: u8,
        x: *const u8,
        n: usize,
        start: u64,
        dst: *mut bool,
        length: usize,
    ) -> bool;
    fn inspect_locations(mode: u8, x: *const u8, n: usize, start: u64) -> u64;
    fn inspect_retained(direct: bool, x: *const u8, n: usize, start: u64) -> u64;
    fn inspect_text(direct: bool, x: *const u8, n: usize, start: u64) -> u64;
    fn inspect_match(direct: bool, x: *const u8, n: usize, start: u64) -> u64;
    fn inspect_query(mode: u8, x: *const u8, n: usize, start: u64) -> bool;
}

fn main() {
    let re = regex::Regex::new("a+").unwrap();
    let bytes = regex::bytes::Regex::new("a+").unwrap();
    let set = regex::RegexSet::new(["a+", "b$"]).unwrap();
    let bset = regex::bytes::RegexSet::new(["a+", "b$"]).unwrap();
    let (mut valid, mut traps) = (0, 0);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        blood_thread_enter();
    }
    for mode in 0..8 {
        EARLY.store(matches!(mode, 1 | 3 | 4) as usize, Relaxed);
        for text in [
            "",
            "a",
            "abc",
            "éβδ",
            "abcéδé",
            "a long dynamically allocated string passed to the wrapper and the witness",
        ] {
            let text = text.to_owned();
            let x = text.as_bytes();
            for start in (0..=x.len() + 3).chain([usize::MAX]) {
                CALLED.store(0, Relaxed);
                SIZED.store(0, Relaxed);
                OFFSET.store(start, Relaxed);
                let expected = std::panic::catch_unwind(|| match mode {
                    0 => bytes.is_match_at(x, start),
                    1 => bytes.shortest_match_at(x, start).is_some(),
                    2 => bset.is_match_at(x, start),
                    3 => re.is_match_at(&text, start),
                    4 => re.shortest_match_at(&text, start).is_some(),
                    5 => set.is_match_at(&text, start),
                    6 => bset.matches_at(x, start).matched_any(),
                    _ => set.matches_at(&text, start).matched_any(),
                });
                let actual = unsafe { inspect_query(mode, x.as_ptr(), x.len(), start as u64) };
                let trap = unsafe { blood_last_trap_code() };
                assert_eq!(
                    SIZED.load(Relaxed),
                    usize::from(mode >= 6 && expected.is_ok()),
                    "unexpected capacity dispatch for mode {mode}, start {start}"
                );
                assert_eq!(
                    CALLED.load(Relaxed),
                    usize::from(expected.is_ok()),
                    "mode {mode}, len {}, start {start}",
                    x.len()
                );
                assert_eq!(
                    trap != 0,
                    expected.is_err(),
                    "mode {mode}, len {}, start {start}",
                    x.len()
                );
                if let Ok(hit) = expected {
                    assert_eq!(actual, hit);
                    valid += 1
                } else {
                    traps += 1
                }
            }
        }
    }
    let (mut calls, mut bounds, mut partial, mut invalid) = (0, 0, 0, 0);
    EARLY.store(0, Relaxed);
    for mode in 0..4 {
        for text in ["", "a", "aaab", "abc", "b", "aβb", "βaβ", "β", "xxab"] {
            let data = text.as_bytes();
            for start in (0..=data.len() + 2).chain([usize::MAX]) {
                for length in 0..=3 {
                    for preset in 0..4 {
                        let initial = [true, preset & 1 != 0, preset & 2 != 0, false, true];
                        let mut expected = initial;
                        let mut actual = initial;
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let dst = &mut expected[1..1 + length];
                            match mode {
                                0 => bset.matches_read_at(dst, data, start),
                                1 => bset.read_matches_at(dst, data, start),
                                2 => set.matches_read_at(dst, text, start),
                                _ => set.read_matches_at(dst, text, start),
                            }
                        }));
                        CALLED.store(0, Relaxed);
                        SIZED.store(0, Relaxed);
                        OFFSET.store(start, Relaxed);
                        let flag = unsafe {
                            inspect_flags(
                                mode,
                                data.as_ptr(),
                                data.len(),
                                start as u64,
                                actual[1..].as_mut_ptr(),
                                length,
                            )
                        };
                        let trap = unsafe { blood_last_trap_code() };
                        let input_ok = start <= data.len() + 1;
                        assert_eq!(SIZED.load(Relaxed), 1);
                        assert_eq!(CALLED.load(Relaxed), usize::from(input_ok));
                        assert_eq!(
                            result.is_err(),
                            trap != 0,
                            "mode {mode}, text {text}, start {start}, length {length}"
                        );
                        assert_eq!(
                            actual, expected,
                            "mode {mode}, text {text}, start {start}, length {length}"
                        );
                        if let Ok(any) = result {
                            assert_eq!(any, flag);
                        } else if input_ok {
                            bounds += 1;
                            partial += usize::from(expected != initial);
                        } else {
                            invalid += 1;
                        }
                        calls += 1;
                    }
                }
            }
        }
    }
    assert!(partial > 0);
    println!(
        "query flags {calls}, invalid ranges {invalid}, short destinations {bounds}, partial writes {partial}"
    );
    let enclosed = regex::bytes::Regex::new("(a+)").unwrap();
    let (mut calls, mut matched, mut match_traps) = (0, 0, 0);
    for text in [
        "",
        "a",
        "aaab",
        "baaabaa",
        "éaaaβ",
        "aaaabbbbb and then aaa and a much longer dynamically allocated haystack",
    ] {
        let input = text.to_owned();
        let x = input.as_bytes();
        for offset in (0..=x.len() + 3).chain([usize::MAX]) {
            for direct in [false, true] {
                if direct && offset != 0 {
                    continue;
                }
                let result = std::panic::catch_unwind(|| {
                    if direct {
                        bytes.find(x)
                    } else {
                        bytes.find_at(x, offset)
                    }
                });
                OFFSET.store(offset, Relaxed);
                let observed = unsafe { inspect_text(direct, x.as_ptr(), x.len(), offset as u64) };
                assert_eq!(unsafe { blood_last_trap_code() } != 0, result.is_err());
                if let Ok(found) = &result {
                    assert_eq!(observed, found.map_or(0, |m| 1 + m.start() as u64 * 1024 + m.end() as u64));
                }
                let actual = unsafe { inspect_match(direct, x.as_ptr(), x.len(), offset as u64) };
                let trap = unsafe { blood_last_trap_code() };
                assert_eq!(
                    trap != 0,
                    result.is_err(),
                    "len {}, offset {offset}",
                    x.len()
                );
                match result {
                    Ok(Some(m)) => {
                        assert_eq!(actual, 1 + (m.start() as u64) * 1024 + m.end() as u64);
                        assert_eq!(m.as_bytes().as_ptr(), x.as_ptr().wrapping_add(m.start()));
                        matched += 1;
                    }
                    Ok(None) => assert_eq!(actual, 0),
                    _ => match_traps += 1,
                }
                let groups = std::panic::catch_unwind(|| {
                    if direct {
                        enclosed.captures(x)
                    } else {
                        enclosed.captures_at(x, offset)
                    }
                });
                OFFSET.store(offset, Relaxed);
                EARLY.store(0, Relaxed);
                CALLED.store(0, Relaxed);
                SIZED.store(0, Relaxed);
                METADATA.store(0, Relaxed);
                let observed =
                    unsafe { inspect_retained(direct, x.as_ptr(), x.len(), offset as u64) };
                let failure = unsafe { blood_last_trap_code() };
                assert_eq!(failure != 0, groups.is_err(), "offset {offset}");
                assert_eq!(groups.is_err(), trap != 0);
                assert_eq!(SIZED.load(Relaxed), usize::from(groups.is_ok()));
                assert_eq!(CALLED.load(Relaxed), usize::from(groups.is_ok()));
                assert_eq!(
                    METADATA.load(Relaxed),
                    usize::from(matches!(groups, Ok(Some(_))))
                );
                for mode in if direct { 2..3 } else { 0..2 } {
                    let mut dst = enclosed.capture_locations();
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match mode {
                            0 => enclosed.captures_read_at(&mut dst, x, offset),
                            1 => enclosed.read_captures_at(&mut dst, x, offset),
                            _ => enclosed.captures_read(&mut dst, x),
                        }
                    }));
                    CALLED.store(0, Relaxed);
                    let read = unsafe { inspect_locations(mode, x.as_ptr(), x.len(), offset as u64) };
                    assert_eq!(unsafe { blood_last_trap_code() } != 0, result.is_err());
                    assert_eq!(CALLED.load(Relaxed), usize::from(result.is_ok()));
                    if let Ok(found) = result {
                        assert_eq!(read, found.map_or(0, |m| 1 + m.start() as u64 * 1024 + m.end() as u64));
                    }
                }
                if let Ok(captures) = groups {
                    let expected = captures.map_or(0, |c| {
                        let m = c.get(0).unwrap();
                        assert_eq!(c.get(1), Some(m));
                        assert_eq!(m.as_bytes().as_ptr(), x.as_ptr().wrapping_add(m.start()));
                        1 + m.start() as u64 * 1024 + m.end() as u64
                    });
                    assert_eq!(observed, expected);
                    assert_eq!(observed, actual);
                }
                calls += 1;
            }
        }
    }
    assert!(matched > 0);
    println!(
        "find and retained captures checks {calls} each, matches with backing {matched}, traps {match_traps}"
    );
    unsafe {
        blood_thread_leave();
    }
    std::panic::set_hook(previous);
    println!("query backing checks {valid}, traps before dispatch {traps}");
}
