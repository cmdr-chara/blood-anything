// Appended to the guard_scope fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn scoped(token: u64, mode: i32, w: f64, n: i32) -> i32;
}

enum Guard<'a> {
    Read(Ref<'a, Frame>),
    Write(RefMut<'a, Frame>),
}

struct Session<'a> {
    panel: &'a Panel,
    live: Option<Guard<'a>>,
    events: Vec<i32>,
}

// The exported function receives a pointer to a stack session valid
// through the synchronous callbacks. Its guards borrow the outer panel.
#[unsafe(no_mangle)]
extern "C" fn lock_frame(token: u64, mode: i32) -> bool {
    let s = unsafe { &mut *(token as *mut Session) };
    assert!(s.live.is_none());
    s.events.push(10 + mode);
    s.live = match mode {
        0 => s.panel.inner.try_borrow().ok().map(Guard::Read),
        1 => s.panel.inner.try_borrow_mut().ok().map(Guard::Write),
        2 => s.panel.other.try_borrow().ok().map(Guard::Read),
        _ => unreachable!(),
    };
    s.live.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn read_frame(ticket: u64, field: i32) -> f64 {
    let s = unsafe { &mut *(ticket as *mut Session) };
    let frame: &Frame = match s.live.as_ref().unwrap() {
        Guard::Read(g) => g,
        Guard::Write(g) => g,
    };
    s.events.push(field);
    match field {
        0 => frame.x as f64,
        1 => frame.y,
        2 => i32::from(frame.update) as f64,
        3 => frame.count as f64,
        _ => unreachable!(),
    }
}

#[unsafe(no_mangle)]
extern "C" fn write_frame(ticket: u64, field: i32, value: f64) {
    let s = unsafe { &mut *(ticket as *mut Session) };
    let Some(Guard::Write(frame)) = s.live.as_mut() else {
        unreachable!()
    };
    assert!(s.panel.inner.try_borrow().is_err());
    s.events.push(4 + field);
    match field {
        0 => frame.x = value as f32,
        1 => frame.y = value,
        2 => frame.update = value != 0.0,
        3 => frame.count = value as i32,
        _ => unreachable!(),
    }
}

#[unsafe(no_mangle)]
extern "C" fn unlock_frame(ticket: u64) {
    let s = unsafe { &mut *(ticket as *mut Session) };
    s.events.push(20);
    drop(s.live.take().unwrap());
}

fn rust(s: &Panel, mode: i32, w: f64, n: i32) -> i32 {
    match mode {
        0 | 1 => resize(s, w, 7u8),
        2 => inner(s, w),
        3 => outer(s, w),
        4 => return partial(s, w, n),
        5 => return over(s, w, n as f64) as i32,
        6 => return other(s) as i32,
        _ => return (dims(s) == (1.5, 7.5)) as i32,
    }
    0
}

fn blood(panel: &Panel, mode: i32, w: f64, n: i32) -> Option<i32> {
    let mut s = Session {
        panel,
        live: None,
        events: Vec::new(),
    };
    let value = unsafe { scoped(&raw mut s as u64, mode, w, n) };
    if unsafe { blood_last_trap_code() } != 0 {
        // A trap may bypass defer. The stack session drops any outstanding guard.
        if s.events.len() > 1 {
            assert_eq!(mode, 4);
            assert_eq!(n, 0);
            assert!(s.events.starts_with(&[11, 5]));
        }
        return None;
    }
    assert!(s.live.is_none());
    let expected = match mode {
        0..=3 if w == 1.5 => vec![11, 0, 0, 5, 4, 20],
        0..=3 => vec![11, 0, 6, 0, 5, 4, 20],
        4 if n < 0 => vec![11, 5, 3, 20],
        4 => vec![11, 5, 7, 3, 20],
        5 if w >= 1.5 => vec![10, 0, 1, 20],
        5 => vec![10, 0, 20],
        6 => vec![12, 2, 20],
        _ => vec![10, 0, 1, 20],
    };
    assert_eq!(s.events, expected);
    Some(value)
}

fn run(
    native: bool,
    mode: i32,
    w: f64,
    n: i32,
    held: i32,
    alias: bool,
) -> (Option<i32>, u32, u64, bool, i32, Vec<u8>) {
    let make = |update| {
        Rc::new(RefCell::new(Frame {
            x: 1.5,
            y: 7.5,
            update,
            count: -9,
            bytes: vec![0, 128, 255],
        }))
    };
    let inner = make(false);
    let other = if alias { inner.clone() } else { make(true) };
    let panel = Panel { inner, other };
    let lock = match held {
        1 => Some(Guard::Read(panel.other.borrow())),
        2 => Some(Guard::Write(panel.other.borrow_mut())),
        _ => None,
    };
    let value = if native {
        blood(&panel, mode, w, n)
    } else {
        catch_unwind(AssertUnwindSafe(|| rust(&panel, mode, w, n))).ok()
    };
    drop(lock);
    drop(panel.other.borrow_mut());
    let f = panel.inner.borrow_mut();
    (
        value,
        f.x.to_bits(),
        f.y.to_bits(),
        f.update,
        f.count,
        f.bytes.clone(),
    )
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..8 {
        for (w, n) in [(-0.0, 0), (1.5, -1), (12345.67891, 8), (-1.5, 7)] {
            for held in 0..3 {
                for alias in [true, false] {
                    assert_eq!(
                        run(true, mode, w, n, held, alias),
                        run(false, mode, w, n, held, alias),
                        "mode {mode} w {w} n {n} held {held} alias {alias}"
                    );
                }
            }
        }
    }
    unsafe { blood_thread_leave() };
}
