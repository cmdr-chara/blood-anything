// Linked to the generated Blood program by test_clear_fields.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn reset_fields(token: u64, mode: i32, n: i32) -> i64;
}

struct Probe {
    record: Record,
    events: Vec<i32>,
}

#[unsafe(no_mangle)]
extern "C" fn clear_op(token: u64, kind: i32) -> u64 {
    // Blood calls synchronously with exclusive access to the stack probe.
    let probe = unsafe { &mut *(token as *mut Probe) };
    probe.events.push(kind);
    let bin = &mut probe.record.bin;
    match kind {
        0 => return bin.first.len() as u64,
        2 => return bin.queue.len() as u64,
        _ => {}
    }
    u64::from(
        catch_unwind(AssertUnwindSafe(|| match kind {
            1 => bin.first.clear(),
            3 => bin.queue.clear(),
            4 => bin.table.clear(),
            5 => bin.keys.clear(),
            _ => unreachable!(),
        }))
        .is_ok(),
    )
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: Option<i64>,
    drops: Vec<u8>,
    remaining: Vec<u8>,
    keys: usize,
    owners: usize,
}

fn exercise(port: bool, mode: i32, n: i32, panic_at: u8, conflict: bool, queued: bool) -> Outcome {
    let bytes = Rc::new(RefCell::new(vec![0x80]));
    let item = |id| Item {
        id,
        bytes: bytes.clone(),
        panic_at,
    };
    let mut first = Vec::with_capacity(7);
    first.push(item(1));
    // Only one conflicting destructor may unwind.
    if !conflict {
        first.push(item(2));
    }
    let ptr = first.as_ptr();
    let mut queue = VecDeque::with_capacity(9);
    if queued {
        queue.push_back(item(3));
    }
    let table = HashMap::from([(6, item(4))]);
    let mut probe = Probe {
        record: Record {
            bin: Bin {
                first,
                queue,
                table,
                keys: HashSet::from([5, 8]),
            },
            other: bytes.clone(),
        },
        events: vec![],
    };
    let lock = conflict.then(|| bytes.borrow_mut());
    let result = if port {
        let value = unsafe { reset_fields(&raw mut probe as u64, mode, n) };
        let trapped = unsafe { blood_last_trap_code() } != 0;
        let mut expected = vec![0];
        if n != 5 {
            expected.push(1);
            if !conflict && !matches!(panic_at, 1 | 2) && n != 9 {
                expected.push(2);
                if queued {
                    expected.push(3);
                }
                if !queued || panic_at != 3 {
                    expected.push(4);
                    if panic_at != 4 {
                        expected.extend([5, 0]);
                    }
                }
            }
        }
        assert_eq!(probe.events, expected);
        (!trapped).then_some(value)
    } else {
        let s = &mut probe.record;
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => empty(s, n, 3u8),
            2 => inner(s, n),
            _ => outer(s, n),
        }))
        .ok()
        .map(|r| match r {
            Ok(v) => v as i64,
            Err(e) => i64::from(e) + (1 << 32),
        })
    };
    drop(lock);
    let bin = &mut probe.record.bin;
    assert_eq!(bin.first.as_ptr(), ptr);
    assert!(bin.first.capacity() >= 7 && bin.queue.capacity() >= 9);
    let remaining = bin
        .first
        .iter_mut()
        .chain(&mut bin.queue)
        .chain(bin.table.values_mut())
        .map(|entry| {
            assert!(Rc::ptr_eq(&entry.bytes, &bytes));
            // Suppress any unvisited panic site during fixture teardown.
            entry.panic_at = 0;
            entry.id
        })
        .collect();
    Outcome {
        result,
        drops: bytes.take(),
        remaining,
        keys: bin.keys.len(),
        owners: Rc::strong_count(&bytes),
    }
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for mode in 0..4 {
        for n in [-1, 5, 9] {
            for panic_at in 0..=4 {
                for conflict in [false, true] {
                    for queued in [false, true] {
                        assert_eq!(
                            exercise(true, mode, n, panic_at, conflict, queued),
                            exercise(false, mode, n, panic_at, conflict, queued)
                        );
                    }
                }
            }
        }
    }
    unsafe { blood_thread_leave() }
}
