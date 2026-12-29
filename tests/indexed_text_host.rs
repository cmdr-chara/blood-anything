// Appended to the indexed Rc<str> fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn invoke_text(token: u64, mode: i32, index: u64) -> i32;
}

struct Read {
    source: Source,
    held: Option<Rc<str>>,
    output: Vec<u8>,
}

// The token points to the stack-local Read for this synchronous invocation.
// Each callback's unique borrow ends before the next callback begins.
#[unsafe(no_mangle)]
extern "C" fn text_get(token: u64, index: u64) -> i32 {
    let r = unsafe { &mut *(token as *mut Read) };
    assert!(r.held.is_none());
    match catch_unwind(AssertUnwindSafe(|| load(&r.source, index as usize))) {
        Ok(Some(value)) => {
            if index == 1 {
                assert!(Rc::ptr_eq(&value, &r.source.text));
                assert_eq!(Rc::strong_count(&value), 3);
            }
            r.held = Some(value);
            1
        }
        Ok(None) => 0,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
extern "C" fn text_byte(token: u64, index: u64) -> i32 {
    let r = unsafe { &mut *(token as *mut Read) };
    let bytes = r.held.as_ref().unwrap().as_bytes();
    if index as usize == bytes.len() {
        drop(r.held.take());
        return -1;
    }
    i32::from(bytes[index as usize])
}

#[unsafe(no_mangle)]
extern "C" fn text_emit(token: u64, byte: u8) {
    let r = unsafe { &mut *(token as *mut Read) };
    assert!(r.held.is_none());
    r.output.push(byte);
}

fn run(native: bool, mode: i32, i: usize, conflict: bool) -> (Option<Option<String>>, Vec<usize>) {
    let text: Rc<str> = Rc::from("a\0界é\u{1f4da}");
    let events = Rc::new(RefCell::new(Vec::new()));
    let source = Source {
        offset: 0,
        text: text.clone(),
        events: events.clone(),
    };
    let guard = conflict.then(|| events.borrow());
    let mut r = Read {
        source,
        held: None,
        output: Vec::new(),
    };
    let result = if native {
        let status = unsafe { invoke_text(&raw mut r as u64, mode, i as u64) };
        assert!(r.held.is_none());
        if unsafe { blood_last_trap_code() } != 0 {
            None
        } else {
            Some(match status {
                0 => None,
                1 => Some(String::from_utf8(r.output).unwrap()),
                _ => unreachable!(),
            })
        }
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => read(&r.source, i, 2u8),
            2 => outer(&r.source, i),
            3 => Some(empty(&r.source, i)),
            4 => Some(alt(&r.source, i)),
            _ => twice(&r.source, i),
        }))
        .ok()
    };
    drop(guard);
    assert_eq!(Rc::strong_count(&text), 2);
    (result, events.take())
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..6 {
        for (i, conflict) in [
            (0, false),
            (1, false),
            (2, false),
            (3, false),
            (67, false),
            (1, true),
        ] {
            assert_eq!(
                run(true, mode, i, conflict),
                run(false, mode, i, conflict),
                "{mode} {i} {conflict}"
            );
        }
    }
    unsafe { blood_thread_leave() };
}
