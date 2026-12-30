use anyhow::{anyhow, bail, ensure, Context, Result};
use std::fmt;

#[derive(Debug)]
pub enum Bad { Empty, Big(u32) }
impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self { Bad::Empty => write!(f, "empty\n\nvalue"), Bad::Big(n) => write!(f, "too big: {}", n) }
    }
}
impl std::error::Error for Bad {}

pub fn check(n: u32) -> std::result::Result<u32, Bad> {
    if n == 0 { return Err(Bad::Empty) }
    if n > 9 { return Err(Bad::Big(n)) }
    Ok(n)
}
pub fn question(n: u32) -> Result<u32> { let v = check(n)?; Ok(v + 1) }
pub fn literal(n: u32) -> Result<u32> { if n == 3 { bail!("three") } Ok(n) }
pub fn formatted(n: u32) -> Result<u32> { if n > 3 { bail!("got {} of {n}", n + 1) } Ok(n) }
pub fn value(n: u32) -> Result<u32> { check(n).map_err(|e| anyhow!(e)) }
pub fn adhoc(text: String, n: u32) -> Result<u32> { if n > 1 { return Err(anyhow!(text)) } Ok(n) }
pub fn context(n: u32) -> Result<u32> { check(n).context("while checking") }
pub fn nested(n: u32) -> Result<u32> { let v = context(n).with_context(|| format!("outer\nof {}", n))?; Ok(v) }
pub fn passed(n: u32) -> Result<u32> { let v = nested(n)?; Ok(v * 2) }
pub fn missing(n: Option<u32>) -> Result<u32> { n.context("no number") }
pub fn missing_lazy(n: Option<u32>) -> Result<u32> { n.ok_or_else(|| anyhow!("none given")) }
pub fn ensured(n: u32) -> Result<u32> { ensure!(n < 5, "n is {}", n); Ok(n) }
pub fn context_error(n: u32) -> Result<u32> { check(n).context(anyhow!("wrapped {}", n)) }
pub fn show(e: &anyhow::Error) -> String { format!("{}", e) }
pub fn report(e: &anyhow::Error) -> String { format!("{:?}", e) }
pub fn is_bad(e: &anyhow::Error) -> bool { e.downcast_ref::<Bad>().is_some() }
pub fn deep(n: u32) -> Result<u32> {
    let v = nested(n).context("top\n\nblank")?;
    Ok(v)
}

// The cause has to appear in the report, so these conversions stay blocked.
#[derive(Debug)]
pub struct Outer { inner: Bad }
impl fmt::Display for Outer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "outer") }
}
impl std::error::Error for Outer {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { Some(&self.inner) }
}
pub fn sourced(n: u32) -> Result<u32> {
    let v = check(n).map_err(|inner| Outer { inner })?;
    Ok(v)
}

#[derive(Debug)]
pub struct Loud;
impl fmt::Display for Loud {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { println!("seen"); write!(f, "loud") }
}
pub fn loud(n: u32) -> Result<u32> { if n > 1 { return Err(anyhow!(Loud)) } Ok(n) }
