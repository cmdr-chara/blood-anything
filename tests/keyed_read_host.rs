// Linked by test_keyed_variant_reads.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn keyed_call(token: u64, mode: i32, code: i32) -> i32;
}

struct Fixture {
    store: Store,
    key: Vec<u8>,
    output: String,
}

// The provider borrows the fixture only inside these synchronous callbacks.
#[unsafe(no_mangle)]
extern "C" fn key_byte(token: u64, byte: u8) {
    let f = unsafe { &mut *(token as *mut Fixture) };
    f.key.push(byte);
}

#[unsafe(no_mangle)]
extern "C" fn word_byte(token: u64, index: u64) -> u8 {
    let f = unsafe { &*(token as *const Fixture) };
    f.output.as_bytes()[index as usize]
}

// The two negative sentinels are outside the fixture's finite numeric range.
#[unsafe(no_mangle)]
extern "C" fn keyed_read(token: u64, mode: i32) -> f64 {
    let f = unsafe { &mut *(token as *mut Fixture) };
    let key = std::str::from_utf8(&f.key).unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| match mode {
        0 => match f.store.fetch(&Entry::key(key)) {
            Entry::Number(x) => Some(x),
            _ => None,
        },
        1 => match f.store.plain(key) {
            Entry::Flag(b) => Some(f64::from(b)),
            _ => None,
        },
        2 => match f.store.fetch(&Entry::key(key)) {
            Entry::Word(s) => {
                f.output = s.to_string();
                Some(f.output.len() as f64)
            }
            _ => None,
        },
        3 => match f.store.plain(key) {
            Entry::Number(x) => Some(x),
            _ => None,
        },
        _ => unreachable!(),
    }));
    match result {
        Ok(Some(n)) => n,
        Ok(None) => -3000.,
        Err(_) => -4000.,
    }
}

fn run(port: bool, mode: i32, code: u8, held: bool) -> (Option<i32>, Vec<u8>, Vec<u8>) {
    let data = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = Fixture {
        store: Store(data.clone()),
        key: Vec::new(),
        output: String::new(),
    };
    let key = if code == 0 {
        String::new()
    } else {
        format!("{}\0Δ", char::from(code))
    };
    let guard = held.then(|| data.borrow());
    let value = if port {
        let result = unsafe { keyed_call(&raw mut fixture as u64, mode, code.into()) };
        assert_eq!(fixture.key, key.as_bytes());
        (unsafe { blood_last_trap_code() } == 0).then_some(result)
    } else {
        let s = &fixture.store;
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => number(s, &key, 9u8),
            2 => middle(s, &key),
            3 => outer(s, &key),
            4 => i32::from(flag(s, &key)),
            5 => word(s, &key).map_or(-1, |w| {
                assert_eq!(w, "Δ\0");
                w.len() as i32
            }),
            6 => plain(s, &key) as i32,
            _ => {
                let n = outer(s, &key);
                assert!(n != -76);
                n
            }
        }))
        .ok()
    };
    drop(guard);
    assert_eq!(Rc::strong_count(&data), 2);
    (value, data.take(), LOG.take())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..8 {
        for code in [0, 1, 4, 5, 6, 7, 8, 9, 10, 13, 100] {
            assert_eq!(
                run(false, mode, code, false),
                run(true, mode, code, false),
                "{mode}/{code}"
            );
        }
        assert_eq!(run(false, mode, 1, true), run(true, mode, 1, true));
    }
    unsafe { blood_thread_leave() };
}
