// Linked to the generated Blood program by test_shared_record_operations.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn record_byte(token: u64, mode: i32, x: u8) -> i32;
}

thread_local! {
    static HOLDERS: RefCell<Option<[Stream; 2]>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
extern "C" fn stream_op(id: u64, kind: i32, value: u64) -> i64 {
    EVENTS.with_borrow_mut(|v| v.push(kind));
    HOLDERS.with_borrow(|holders| {
        let stream = &holders.as_ref().unwrap()[id as usize];
        let log = if matches!(kind, 6 | 7) {
            &stream.misses
        } else {
            &stream.data
        };
        match kind {
            0 => stream.index.get() as i64,
            1 => {
                stream.index.set(value as usize);
                1
            }
            2 => stream.expected.len() as i64,
            3 => stream
                .expected
                .get(value as usize)
                .copied()
                .map_or(-1, i64::from),
            4 | 6 => i64::from(log.try_borrow_mut().is_ok()),
            5 | 7 => {
                let Ok(mut guard) = log.try_borrow_mut() else {
                    return 0;
                };
                assert!(log.try_borrow().is_err());
                guard.push(value as u8);
                1
            }
            8 => stream
                .data
                .try_borrow()
                .map_or(-1, |bytes| bytes.len() as i64),
            9 => i64::from(stream.data.borrow()[value as usize]),
            _ => unreachable!(),
        }
    })
}

fn invoke(s: &mut Stream, port: bool, id: u64, mode: i32, x: u8) -> Option<i32> {
    if !port {
        return catch_unwind(AssertUnwindSafe(|| {
            let result = match mode {
                0 | 1 => s.record(x, 0i32),
                2 => outer(s, x),
                3 => return s.rest() as i32,
                4 => return s.bytes().into_iter().map(i32::from).sum(),
                _ => {
                    checked_push(s, x);
                    return 0;
                }
            };
            i32::from(result.unwrap_or_else(|err| err))
        }))
        .ok();
    }
    // SAFETY: scalar ABI on the entered thread with both holders installed.
    let (v, trap) = unsafe { (record_byte(id, mode, x), blood_last_trap_code()) };
    let events = EVENTS.take();
    if mode == 5 && x == 0 {
        assert_eq!(events, [4]);
    } else if mode < 3 {
        assert_eq!(events.first(), Some(&4));
        if events.len() > 1 {
            assert!(events.starts_with(&[4, 5, 0, 3]));
        }
    }
    (trap == 0).then_some(v)
}

#[derive(Debug, PartialEq)]
struct State(Option<i32>, usize, Vec<u8>, Vec<u8>);

fn run(port: bool, mode: i32, alias: bool) -> Vec<State> {
    let data = Rc::new(RefCell::new(Vec::new()));
    let mut stream = Stream {
        index: Rc::new(Cell::new(0)),
        expected: Rc::new(vec![255, 2, 3, 4]),
        misses: if alias { data.clone() } else { Rc::default() },
        data,
    };
    let peer = stream.clone();
    if port {
        HOLDERS.replace(Some([stream.clone(), peer.clone()]));
    }
    let mut trace = vec![];
    let mut call = |action, x, conflict| {
        let id = (trace.len() % 2) as u64;
        let value = match conflict {
            1 => {
                let _loan = peer.data.borrow();
                invoke(&mut stream, port, id, action, x)
            }
            2 => {
                let _loan = peer.misses.borrow();
                invoke(&mut stream, port, id, action, x)
            }
            3 => {
                let _loan = peer.data.borrow_mut();
                invoke(&mut stream, port, id, action, x)
            }
            _ => invoke(&mut stream, port, id, action, x),
        };
        trace.push(State(
            value,
            peer.index.get(),
            peer.bytes(),
            peer.misses.borrow().clone(),
        ));
    };
    call(mode, 255, 1);
    call(mode, 255, 0);
    call(mode, 9, 2);
    call(mode, 7, 0);
    call(5, 0, 0);
    call(5, 17, 0);
    call(3, 0, 0);
    call(4, 0, 3);
    call(4, 0, 0);
    call(mode, 0, 0);
    call(mode, 1, 0);
    call(mode, 2, 0);
    trace
}

fn main() {
    // SAFETY: balanced thread entry/exit around all calls into Blood.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..3 {
        for alias in [false, true] {
            assert_eq!(run(false, mode, alias), run(true, mode, alias));
        }
    }
    unsafe { blood_thread_leave() };
}
