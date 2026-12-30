// Appended to test_dynamic_field's Rust source.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn project(token: u64, mode: i32, index: u64) -> u64;
}

thread_local! {
    static EVENTS: RefCell<Vec<u8>> = RefCell::default();
}
fn event(byte: u8) {
    EVENTS.with(|v| v.borrow_mut().push(byte));
}

// The Any view is a field, not the concrete receiver of inspect.
struct Proxy(Target, u8);

impl Dynamic for Proxy {
    fn inspect(&self) -> &dyn Any {
        event(self.1);
        match self.1 {
            1 => &self.1,
            2 => panic!("accessor"),
            _ => &self.0,
        }
    }

    fn tracked(&self) -> &dyn Any {
        unreachable!()
    }
}
impl Drop for Proxy {
    fn drop(&mut self) {
        event(100 + self.1);
        if self.1 == 4 {
            panic!("temporary dropped")
        }
    }
}

fn temporary() -> Atom {
    event(44);
    Atom::Object(Rc::new(Proxy(Target(Rc::default(), 9), 4)))
}

struct Probe<'a> {
    frame: &'a Frame,
    index: usize,
    owned: Option<Atom>,
    projected: Option<*const Target>,
}

// SAFETY: each export receives a unique probe on the stack of exercise.
// Only one lease is active. It pins an owned Atom or borrows from frame
// until the last callback consumes it. No borrow crosses a trap.
#[unsafe(no_mangle)]
extern "C" fn select_atom(token: u64, indexed: i32, index: u64) -> i32 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    catch_unwind(AssertUnwindSafe(|| {
        if indexed == 1 {
            probe.owned = Some(probe.frame.get(index as usize));
        }
        let atom = probe
            .owned
            .as_ref()
            .unwrap_or_else(|| &probe.frame.values[probe.index]);
        if matches!(atom, Atom::Object(_)) {
            1
        } else {
            drop(probe.owned.take());
            0
        }
    }))
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
extern "C" fn cast_atom(token: u64) -> i32 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    let result = catch_unwind(AssertUnwindSafe(|| {
        let atom = probe
            .owned
            .as_ref()
            .unwrap_or_else(|| &probe.frame.values[probe.index]);
        let Atom::Object(object) = atom else {
            unreachable!()
        };
        object
            .inspect()
            .downcast_ref::<Target>()
            .map(std::ptr::from_ref)
    }));
    if let Ok(Some(target)) = result {
        probe.projected = Some(target);
        return 1;
    }
    let released = catch_unwind(AssertUnwindSafe(|| drop(probe.owned.take())));
    if result.is_err() || released.is_err() {
        -1
    } else {
        0
    }
}

#[unsafe(no_mangle)]
extern "C" fn finish_atom(token: u64, scalar: i32) -> u64 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    let target = unsafe { &*probe.projected.take().unwrap() };
    catch_unwind(AssertUnwindSafe(|| {
        if scalar == 1 {
            let code = target.1;
            drop(probe.owned.take());
            code as u64
        } else {
            let handle = target.0.clone();
            drop(probe.owned.take());
            Rc::into_raw(handle) as u64
        }
    }))
    .unwrap_or(0)
}

fn exercise(port: bool, mode: i32) -> (Vec<(bool, u64)>, Vec<u8>, Vec<u8>) {
    EVENTS.with(|v| v.borrow_mut().clear());
    let handle = Rc::new(RefCell::new(vec![255, 0]));
    let object = |i| Atom::Object(Rc::new(Proxy(Target(handle.clone(), 42), i)));
    let frame = Frame {
        count: 4,
        values: vec![object(0), object(1), object(2), Atom::Code(9)],
        make: temporary,
    };
    let mut results = Vec::new();
    for i in [0, 1, 2, 3, 4, 5, 0] {
        let indexed = mode >= 3;
        if i >= frame.count && !indexed {
            continue;
        }
        let guard = handle.borrow_mut();
        let result = if port {
            let mut probe = Probe {
                frame: &frame,
                index: i,
                owned: None,
                projected: None,
            };
            let value = unsafe { project(&raw mut probe as u64, mode, i as u64) };
            assert!(probe.owned.is_none() && probe.projected.is_none());
            if unsafe { blood_last_trap_code() } != 0 {
                Err(())
            } else if mode == 2 || value == 0 {
                Ok((value, None))
            } else {
                Ok((
                    1,
                    Some(unsafe { Rc::from_raw(value as *const RefCell<Vec<u8>>) }),
                ))
            }
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                let rc = match mode {
                    0 => direct(&frame.values[i]),
                    1 => direct_alt(&frame.values[i]),
                    2 => return (code(&frame.values[i]).unwrap_or(0) as u64, None),
                    3 | 4 => lookup(&frame, i, 2u8),
                    _ => outer(&frame, i),
                };
                (u64::from(rc.is_some()), rc)
            }))
            .map_err(|_| ())
        };
        drop(guard);
        match result {
            Err(()) => results.push((false, 0)),
            Ok((value, rc)) => {
                if let Some(rc) = rc {
                    assert!(Rc::ptr_eq(&rc, &handle));
                    assert_eq!(Rc::strong_count(&rc), 5);
                    rc.borrow_mut().push(9);
                }
                results.push((true, value));
            }
        }
        assert_eq!(Rc::strong_count(&handle), 4);
        for atom in &frame.values {
            if let Atom::Object(o) = atom {
                assert_eq!(Rc::strong_count(o), 1);
            }
        }
    }
    drop(frame);
    (
        results,
        Rc::try_unwrap(handle).unwrap().into_inner(),
        EVENTS.with(|v| v.take()),
    )
}
fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..6 {
        assert_eq!(exercise(false, mode), exercise(true, mode));
    }
    unsafe { blood_thread_leave() };
}
