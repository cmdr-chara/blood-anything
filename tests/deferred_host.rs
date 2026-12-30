// Appended to the source of test_deferred_virtual_methods.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn queue_job(mode: i32, n: i32, fail: i32) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn submit_job(mode: i32, n: i32, byte: u8) -> bool {
    catch_unwind(|| match mode {
        0 => enqueue(move |t| t.put(n, byte)).unwrap(),
        1 => {
            wrap(move |t| t.mark(n)).unwrap();
        }
        _ => unreachable!(),
    })
    .is_ok()
}

#[unsafe(no_mangle)]
extern "C" fn submit_copy(mode: i32, n: i32, a: u8, b: u8, c: u8) -> bool {
    catch_unwind(|| {
        let mut input = [a, b, c];
        match mode {
            6 => {
                let name = "界\0é".to_string();
                let data = input.to_vec();
                enqueue(move |t| t.send(&name, n, &data)).unwrap();
            }
            7 => {
                let mut data = input.to_vec();
                wrap(move |t| t.change(&mut data)).unwrap();
            }
            8 => {
                let data = input;
                wrap(move |t| t.fixed(&data)).unwrap();
            }
            9 => {
                let data = input.to_vec();
                enqueue(move |t| {
                    t.bytes(&data);
                    Ok(())
                })
                .unwrap();
            }
            10 => enqueue(|t| {
                t.close();
                Ok(())
            })
            .unwrap(),
            _ => unreachable!(),
        }
        input.fill(99);
    })
    .is_ok()
}

struct Device(Rc<RefCell<Vec<(i32, u8)>>>);

impl Target for Device {
    fn send(&mut self, name: &str, key: i32, data: &[u8]) -> Result<(), u8> {
        self.bytes(name.as_bytes());
        self.bytes(data);
        self.put(key, 6)
    }

    fn change(&mut self, data: &mut [u8]) -> Result<i32, u8> {
        self.bytes(data);
        data.reverse();
        self.bytes(data);
        Err(203)
    }

    fn fixed(&mut self, data: &[u8; 3]) -> Result<i32, u8> {
        self.bytes(data);
        Ok(42)
    }

    fn bytes(&mut self, data: &[u8]) {
        self.0
            .borrow_mut()
            .extend(data.iter().map(|&byte| (9, byte)));
    }

    fn close(&mut self) {
        self.0.borrow_mut().push((10, 0));
    }

    fn put(&mut self, key: i32, value: u8) -> Result<(), u8> {
        self.0.borrow_mut().push((key, value));
        assert_ne!(key, -2);
        if key == -1 { Err(201) } else { Ok(()) }
    }

    fn mark(&mut self, key: i32) -> Result<i32, u8> {
        self.0.borrow_mut().push((key, 0));
        assert_ne!(key, -2);
        if key == -1 { Err(202) } else { Ok(99) }
    }
}

#[derive(Debug, PartialEq)]
struct Observation {
    returned: Option<i32>,
    queued: usize,
    drained: bool,
    events: Vec<(i32, u8)>,
    errors: Vec<u8>,
}

fn run(port: bool, mode: i32, n: i32, failure: i32) -> Observation {
    FAIL.set(failure == 1);
    let call = || {
        if port {
            unsafe {
                let value = queue_job(mode, n, i32::from(failure == 3));
                (blood_last_trap_code() == 0).then_some(value)
            }
        } else {
            catch_unwind(|| {
                let mut data = [17u8, 0, 235];
                let result = match mode {
                    0 | 1 => schedule(255, n, 1u8).map(|_| 0),
                    2 => inner(n).map(|_| 0),
                    3 => outer(n).map(|_| 0),
                    4 => mark(n),
                    5 => checked(n),
                    6 => send("界\0é", n, &data).map(|_| 0),
                    7 => change(&mut data),
                    8 => fixed(&data),
                    9 => Ok({
                        bytes(&data);
                        0
                    }),
                    10 => Ok({
                        close();
                        0
                    }),
                    _ => unreachable!(),
                };
                assert_eq!(data, [17, 0, 235]);
                data.fill(99);
                assert_ne!(failure, 3);
                result.unwrap_or_else(i32::from)
            })
            .ok()
        }
    };
    let returned = if failure == 2 {
        JOBS.with_borrow(|_| call())
    } else {
        call()
    };
    FAIL.set(false);
    assert!(RECORD.with_borrow(Vec::is_empty));
    let queued = JOBS.with_borrow(Vec::len);
    // The target is selected only after the translated caller returns.
    // A second insertion also checks that no loan leaked on an unwind.
    schedule(42, 9, 0u8).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut target = Device(events.clone());
    let conflict = (failure == 4).then(|| events.borrow());
    let drained = catch_unwind(AssertUnwindSafe(|| {
        for job in JOBS.take() {
            job(&mut target);
        }
    }))
    .is_ok();
    drop(conflict);
    assert!(JOBS.with_borrow(Vec::is_empty));
    drop(target);
    Observation {
        returned,
        queued,
        drained,
        events: Rc::try_unwrap(events).unwrap().into_inner(),
        errors: RECORD.take(),
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for mode in 0..11 {
        for n in [0, -1, -2, 11, i32::MIN, i32::MAX] {
            for failure in 0..5 {
                let expected = std::thread::spawn(move || run(false, mode, n, failure))
                    .join()
                    .unwrap();
                let observed = std::thread::spawn(move || unsafe {
                    assert_eq!(blood_thread_enter(), 0);
                    let result = run(true, mode, n, failure);
                    blood_thread_leave();
                    result
                })
                .join()
                .unwrap();
                assert_eq!(observed, expected, "mode={mode} n={n} failure={failure}");
            }
        }
    }
}
