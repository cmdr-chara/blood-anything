// Appended to test_guarded_text_write's Rust source.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn text_write(token: u64, mode: i32, arg: i32);
}

enum Pending<'a> {
    Field(RefMut<'a, String>, String),
    Note(RefMut<'a, Option<String>>, Option<String>),
}

struct Probe<'a> {
    store: &'a Store,
    bytes: Vec<u8>,
    expected: Option<&'a str>,
    op: i32,
    started: bool,
    pending: Option<Pending<'a>>,
}

// The stack probe is exclusive to this synchronous call. The lease
// holds both the owned RHS and the RefMut until the second callback.
#[unsafe(no_mangle)]
extern "C" fn text_byte(token: u64, byte: u8) {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert!(!p.started);
    p.bytes.push(byte);
}

#[unsafe(no_mangle)]
extern "C" fn text_start(token: u64, op: i32, present: bool) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!((p.op, p.started), (op, false));
    p.started = true;
    let value = present.then(|| String::from_utf8(std::mem::take(&mut p.bytes)).unwrap());
    assert_eq!(value.as_deref(), p.expected);
    assert!(p.bytes.is_empty());
    p.pending = match op {
        0 | 1 => p.store.state.try_borrow_mut().ok().map(|state| {
            let field = RefMut::map(state, |s| if op == 0 { &mut s.title } else { &mut s.label });
            Pending::Field(field, value.unwrap())
        }),
        2 => p
            .store
            .note
            .try_borrow_mut()
            .ok()
            .map(|note| Pending::Note(note, value)),
        _ => unreachable!(),
    };
    p.pending.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn text_finish(token: u64) {
    let p = unsafe { &mut *(token as *mut Probe) };
    match p.pending.take().unwrap() {
        Pending::Field(mut field, text) => {
            assert!(p.store.state.try_borrow().is_err());
            *field = text;
        }
        Pending::Note(mut note, text) => {
            assert!(p.store.note.try_borrow().is_err());
            *note = text;
        }
    }
}

fn exercise(
    port: bool,
    mode: i32,
    arg: i32,
    conflict: i32,
) -> (bool, String, String, Option<String>) {
    let store = Store {
        state: RefCell::new(State {
            title: "one".into(),
            label: "two".into(),
        }),
        note: RefCell::new(Some("three".into())),
    };
    let mut source = String::from(if arg == 2 { "界\0β" } else { "" });
    let input = (arg != 0).then_some(source.as_str());
    let reader = (conflict == 1).then(|| store.state.borrow());
    let writer = (conflict == 2).then(|| store.state.borrow_mut());
    let note_reader = (conflict == 3).then(|| store.note.borrow());
    let note_writer = (conflict == 4).then(|| store.note.borrow_mut());
    let trapped = if port {
        let (op, expected) = match mode {
            4 => (1, Some(input.unwrap_or("未\0"))),
            5 => (2, input),
            _ => (0, Some(source.as_str())),
        };
        let mut probe = Probe {
            store: &store,
            bytes: Vec::new(),
            expected,
            op,
            started: false,
            pending: None,
        };
        unsafe { text_write(&raw mut probe as u64, mode, arg) };
        assert!(probe.started && probe.pending.is_none());
        unsafe { blood_last_trap_code() != 0 }
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => title(&store, &source, 7u8),
            2 => inner(&store, &source),
            3 => outer(&store, &source),
            4 => label(&store, input),
            5 => note(&store, input),
            _ => unreachable!(),
        }))
        .is_err()
    };
    drop((reader, writer, note_reader, note_writer));
    source.replace_range(.., "overwritten");
    let state = store.state.borrow_mut();
    let note = store.note.borrow_mut();
    (
        trapped,
        state.title.clone(),
        state.label.clone(),
        note.clone(),
    )
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..6 {
        for arg in 0..3 {
            for conflict in 0..5 {
                assert_eq!(
                    exercise(false, mode, arg, conflict),
                    exercise(true, mode, arg, conflict)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}
