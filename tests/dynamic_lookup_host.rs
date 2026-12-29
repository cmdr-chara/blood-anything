// Appended to test_dynamic_lookup's Rust source.
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn project(token: u64, mode: i32) -> i32;
}

struct Proxy {
    target: Target,
    case: u8,
    calls: Cell<u8>,
    events: Handle,
}

impl Dynamic for Proxy {
    fn inspect(&self) -> &dyn Any {
        let n = self.calls.get() + 1;
        self.calls.set(n);
        self.events.borrow_mut().push(n);
        match (self.case, n) {
            (1, 1) | (2, 2) => &self.case,
            (3, 1) | (4, 2) => panic!("inspect"),
            _ => &self.target,
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.events.borrow_mut().push(90);
        if self.case == 5 {
            panic!("drop after projection")
        }
    }
}

#[derive(Default)]
struct Probe {
    frame: Frame,
    object: Option<Rc<dyn Dynamic>>,
    target: Option<*const Target>,
    output: Option<Handle>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            error: Rc::default(),
            object: RefCell::default(),
        }
    }
}

// SAFETY: project receives a pointer to a live Probe for each synchronous
// invocation. No Rust borrow of the probe survives across callbacks. Only
// the object owned by the active lease pins the projected field.
#[unsafe(no_mangle)]
extern "C" fn find_atom(token: u64) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    catch_unwind(AssertUnwindSafe(|| match find::<Target>(&p.frame) {
        Ok(o) => {
            p.object = Some(o);
            1
        }
        Err(e) => {
            p.output = Some(e.0);
            0
        }
    }))
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
extern "C" fn cast_atom(token: u64) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    catch_unwind(AssertUnwindSafe(|| {
        let object = p.object.take().unwrap();
        let target = object.inspect().downcast_ref::<Target>().unwrap();
        p.target = Some(std::ptr::from_ref(target));
        p.object = Some(object);
        1
    }))
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
extern "C" fn finish_atom(token: u64, scalar: i32) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    catch_unwind(AssertUnwindSafe(|| {
        // Move the clone into the return place before the implicit drop,
        // just as in apply. An explicit drop before returning the clone
        // changes the strong count on unwind.
        fn project_field(p: &mut Probe, scalar: i32) -> (i32, Option<Handle>) {
            let _object = p.object.take().unwrap();
            let target = unsafe { &*p.target.take().unwrap() };
            if scalar == 0 {
                (1, Some(target.0.clone()))
            } else {
                (target.1, None)
            }
        }
        let (status, handle) = project_field(p, scalar);
        p.output = handle;
        status
    }))
    .unwrap_or(0)
}

fn exercise(port: bool, mode: i32) -> (Vec<i32>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut p = Probe::default();
    let handle = Rc::new(RefCell::new(vec![255, 0]));
    let events = Rc::new(RefCell::new(vec![]));
    let mut results = Vec::new();
    for case in [0, 1, 2, 3, 4, 0, 5] {
        *p.frame.object.borrow_mut() = Some(Rc::new(Proxy {
            target: Target(handle.clone(), -137),
            case,
            calls: Cell::new(0),
            events: events.clone(),
        }));
        let guard = handle.borrow_mut();
        let status = if port {
            let status = unsafe { project(&raw mut p as u64, mode) };
            if unsafe { blood_last_trap_code() } != 0 {
                -1
            } else {
                status
            }
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                let res = match mode {
                    0 | 1 => take(&p.frame, 42u8),
                    2 => middle(&p.frame),
                    3 => outer(&p.frame),
                    _ => {
                        return number(&p.frame).unwrap_or_else(|e| {
                            p.output = Some(e.0);
                            0
                        });
                    }
                };
                match res {
                    Ok(h) => {
                        p.output = Some(h);
                        1
                    }
                    Err(e) => {
                        p.output = Some(e.0);
                        0
                    }
                }
            }))
            .unwrap_or(-1)
        };
        drop(guard);
        assert!(p.object.is_none() && p.target.is_none() && p.frame.object.borrow().is_none());
        if let Some(h) = p.output.take() {
            assert!(status == 0 || status == 1);
            assert!(Rc::ptr_eq(
                &h,
                if status == 0 { &p.frame.error } else { &handle }
            ));
            assert_eq!(Rc::strong_count(&h), 2);
            h.borrow_mut().push(case);
        } else {
            assert!(status == -1 || status == -137);
        }
        let count = Rc::strong_count(&handle);
        assert_eq!(count, 1 + usize::from(case == 5 && mode != 4));
        events.borrow_mut().push(count as u8);
        assert_eq!(Rc::strong_count(&p.frame.error), 1);
        results.push(status);
    }
    (results, handle.take(), p.frame.error.take(), events.take())
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..=4 {
        assert_eq!(exercise(false, mode), exercise(true, mode));
    }
    unsafe { blood_thread_leave() };
}
