// Linked by test_indexed_temporary_conversion.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn read_item(token: u64, mode: i32, i: u64) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn indexed_load(token: u64, index: u64) -> i64 {
    // SAFETY: read_item only receives a shared pointer to the live Source,
    // and its layer calls this operation synchronously on the same thread.
    let source = unsafe { &*(token as *const Source) };
    match catch_unwind(AssertUnwindSafe(|| extract(&source.get(index as usize)))) {
        Err(_) => 9000,
        Ok(None) => 9001,
        Ok(Some(n)) => i64::from(n),
    }
}

fn run(s: &Source, port: bool, mode: i32, i: usize) -> (Option<i32>, Vec<u8>) {
    let value = if port {
        // SAFETY: the host callback can only borrow s during this call.
        let (n, trap) = unsafe {
            (
                read_item(s as *const Source as u64, mode, i as u64),
                blood_last_trap_code(),
            )
        };
        (trap == 0).then_some(n)
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => read(s, i, 2u8),
            2 => outer(s, i),
            3 => wide(s, i) as i32,
            4 => optional(s, i).unwrap_or(88),
            _ => pair(s, i),
        }))
        .ok()
    };
    assert_eq!(Rc::strong_count(&s.data), 1);
    (value, LOG.take())
}

fn main() {
    let s = Source {
        offset: 0,
        data: Rc::new(RefCell::new(vec![0, 255, 17, 0, 88, 1, 128])),
    };
    // SAFETY: balanced thread entry and exit around all Blood operations.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..6 {
        for i in [0, 1, 2, 3, 4, 5] {
            assert_eq!(run(&s, false, mode, i), run(&s, true, mode, i));
        }
        let guard = s.data.borrow_mut();
        assert_eq!(run(&s, false, mode, 1), run(&s, true, mode, 1));
        drop(guard);
        assert_eq!(run(&s, false, mode, 5), run(&s, true, mode, 5));
    }
    unsafe { blood_thread_leave() };
}
