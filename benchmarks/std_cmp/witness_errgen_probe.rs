pub struct Err1 { pub code: i32 }
pub trait DeErr: Sized {}
impl DeErr for Err1 {}
pub trait Vis<'a> {
    type Value;
    fn visit_none<E: DeErr>(self) -> Result<Self::Value, E>;
    fn visit_some<E: DeErr, D>(self, d: D) -> Result<Self::Value, E>;
}
pub enum Val { Null, Num(u32) }
impl Val {
    pub fn deopt<'a, V: Vis<'a>>(self, visitor: V) -> Result<V::Value, Err1> {
        match self {
            Val::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }
}
