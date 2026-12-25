#[derive(Debug)]
struct W2<T> { value: T }
fn at2<T>(x: T, bad: bool) -> Result<u32, W2<T>> { if bad { Err(W2 { value: x }) } else { Ok(1) } }
fn use_isok<T>(x: T, bad: bool) -> u32 {
  let r = at2(x, bad);
  if r.is_ok() { 10 } else { 20 }
}
fn use_iserr<T: Copy>(x: T, bad: bool) -> u32 {
  let r = at2(x, bad);
  if r.is_err() { 20 } else { 10 }
}
fn use_ok<T>(x: T, bad: bool) -> u32 {
  let r = at2(x, bad);
  match r.ok() { Some(v) => v + 1, None => 0 }
}
fn use_err<T>(x: T, bad: bool) -> u32 {
  let r = at2(x, bad);
  match r.err() { Some(w) => 1, None => 99 }
}
fn use_unwrap<T: std::fmt::Debug>(x: T) -> u32 {
  at2(x, false).unwrap()
}
pub fn probe_isok(seed: u64) -> u32 { use_isok((seed % 7) as u32, seed % 2 == 0) }
pub fn probe_iserr(seed: u64) -> u32 { use_iserr((seed % 7) as u32, seed % 2 == 0) }
pub fn probe_ok(seed: u64) -> u32 { use_ok((seed % 7) as u32, seed % 3 == 0) }
pub fn probe_err(seed: u64) -> u32 { use_err((seed % 7) as u32, seed % 3 == 0) }
pub fn probe_unwrap(seed: u64) -> u32 { use_unwrap((seed % 7) as u32) }

// A concrete-error Result stored in a local: the uniform representation
// makes it a plain std.Result value in every world.
pub fn stored_concrete(seed: u64) -> u32 {
  let r: Result<u32, u32> = if seed % 2 == 0 { Err((seed % 5) as u32) } else { Ok((seed % 7) as u32) };
  match r { Ok(v) => v + 10, Err(e) => e + 20 }
}
fn main() {}
