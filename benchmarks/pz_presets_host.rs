//! Direct alias and conflict comparisons for the pz_presets_host.sh probe.
use pz_inventory::device::DevicePresetsRef;
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;

#[link(name = "preset", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn ba_set_max(acquired: i32, old: i32, next: i32) -> i32;
}

fn set(presets: &DevicePresetsRef, next: i32) -> Result<(), i32> {
    let guard = presets.owner().try_borrow_mut();
    let old = guard.as_ref().map_or(0, |g| g.max_presets);
    // SAFETY: only i32 values cross the ABI. The same thread enters and
    // leaves the runtime, and the guard stays alive through writeback.
    let (value, trap) = unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let value = ba_set_max(i32::from(guard.is_ok()), old, next);
        let trap = blood_last_trap_code();
        blood_thread_leave();
        (value, trap)
    };
    if trap != 0 {
        return Err(trap);
    }
    guard
        .expect("Blood accepted a conflicting loan")
        .max_presets = value;
    Ok(())
}

fn main() {
    let native = DevicePresetsRef::default();
    let port = DevicePresetsRef::default();
    port.add_preset("shared", 42);
    let list = port.list();
    let entry = port.entry(0).unwrap();
    let alias = port.clone();
    for n in [i32::MIN, -155, -1, 0, 1, 10, 42, i32::MAX] {
        native.set_max_presets(n);
        set(&alias, n).unwrap();
        assert_eq!(native.max_presets(), port.max_presets());
        assert!(Rc::ptr_eq(port.owner(), alias.owner()));
        assert!(Rc::ptr_eq(&port.list(), &list));
        assert!(Rc::ptr_eq(&alias.entry(0).unwrap(), &entry));
        assert_eq!(Rc::strong_count(port.owner()), 2);
    }

    let conflict = || {
        let hook = panic::take_hook();
        panic::set_hook(Box::new(|_| {}));
        let result = panic::catch_unwind(AssertUnwindSafe(|| native.set_max_presets(0)));
        panic::set_hook(hook);
        assert!(result.is_err());
        set(&alias, 0).unwrap_err()
    };
    let read_trap = {
        let actual = port.owner().borrow();
        let expected = native.owner().borrow();
        let trap = conflict();
        assert_eq!(actual.max_presets, expected.max_presets);
        trap
    };
    {
        let actual = port.owner().borrow_mut();
        let expected = native.owner().borrow_mut();
        assert_eq!(conflict(), read_trap);
        assert_eq!(actual.max_presets, expected.max_presets);
    }
    set(&port, 77).unwrap();
    assert_eq!(alias.max_presets(), 77);
    println!(
        "8 writes matched, identities preserved, both conflicts trapped ({read_trap}), recovery passed"
    );
}
