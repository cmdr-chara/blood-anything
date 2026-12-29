// Appended to the temporary decoder fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn invoke0(token: u64) -> i64;
    fn invoke1(token: u64) -> i64;
    fn invoke2(token: u64) -> i64;
    fn invoke3(token: u64) -> i64;
    fn invoke4(token: u64) -> i64;
    fn invoke5(token: u64) -> i64;
}

struct Probe {
    frame: Frame,
    temp: Option<Temp>,
    error: Option<Fault>,
}

// Each token points to the stack probe for this synchronous invocation.
// Trap unwinding drops any temporary still held by the host.
#[unsafe(no_mangle)]
extern "C" fn get_temp(token: u64, index: u64) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert!(p.temp.is_none());
    p.temp = catch_unwind(AssertUnwindSafe(|| p.frame.get(index as usize))).ok();
    p.temp.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn decode_temp(token: u64) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    match catch_unwind(AssertUnwindSafe(|| decode(p.temp.as_ref().unwrap()))) {
        Ok(Ok(Key::Pair(-37, 5))) => 0,
        Ok(Ok(Key::Single(4_000_000_000))) => 1,
        Ok(Ok(Key::Unit)) => 2,
        Ok(Err(e)) => {
            p.error = Some(e);
            3
        }
        Err(_) => -1,
        _ => unreachable!(),
    }
}

#[unsafe(no_mangle)]
extern "C" fn wrong_temp(token: u64, index: u64, label: i32) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert!(p.temp.is_some() && p.error.is_none());
    let name = ["Pair", "Single", "Unit"][label as usize];
    p.error = catch_unwind(AssertUnwindSafe(|| wrong(&p.frame, index as usize, name))).ok();
    p.error.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn drop_temp(token: u64) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    let value = p.temp.take().unwrap();
    // The function has already placed any owned error into its return
    // slot. On a destructor panic, Rust never drops that slot.
    let error = std::mem::ManuallyDrop::new(p.error.take());
    if catch_unwind(AssertUnwindSafe(|| drop(value))).is_err() {
        return false;
    }
    p.error = std::mem::ManuallyDrop::into_inner(error);
    true
}

fn rust(f: &Frame, call: usize) -> Result<i64, Fault> {
    let pair = match call {
        0 | 1 => coord(f, 9, 11u8),
        2 => inner(f, 9),
        3 => outer(f),
        4 => return single(f).map(|v| v as i64),
        _ => return unit(f).map(|_| 42),
    };
    pair.map(|(x, y)| i64::from(x + y))
}

fn run(native: bool, call: usize, mode: u8) -> (Option<i64>, Vec<u8>, usize) {
    let frame = Frame {
        mode,
        pool: Rc::default(),
    };
    let mut probe = Probe {
        frame,
        temp: None,
        error: None,
    };
    let result = if native {
        let invoke = [invoke0, invoke1, invoke2, invoke3, invoke4, invoke5][call];
        let val = unsafe { invoke(&raw mut probe as u64) };
        if unsafe { blood_last_trap_code() } != 0 {
            drop(probe.temp.take());
            None
        } else {
            assert!(probe.temp.is_none());
            Some(if val == -1 {
                Err(probe.error.take().unwrap())
            } else {
                Ok(val)
            })
        }
    } else {
        catch_unwind(AssertUnwindSafe(|| rust(&probe.frame, call))).ok()
    };
    let numeric = result.map(|r| {
        r.unwrap_or_else(|e| {
            assert!(Rc::ptr_eq(&e.pool, &probe.frame.pool));
            i64::from(e.code) + 1000
        })
    });
    assert!(probe.error.is_none());
    let events = probe.frame.pool.borrow().clone();
    (numeric, events, Rc::strong_count(&probe.frame.pool))
}

fn main() {
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
    }
    for call in 0..6 {
        for mode in 0..8 {
            assert_eq!(
                run(true, call, mode),
                run(false, call, mode),
                "call {call} mode {mode}"
            );
        }
    }
    unsafe {
        blood_thread_leave();
    }
}
