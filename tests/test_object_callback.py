"""A mutable payload can be replaced once and a separate object reborrowed."""

from pathlib import Path
import tempfile
import unittest

from test_key_table import native, translate
from test_typed import installed


SOURCE = """
pub enum Cached { Ready(Vec<u8>), Spent }
pub fn remove(input: &mut Cached) -> Vec<u8> {
    match input {
        Cached::Ready(data) => {
            let old = std::mem::replace(data, Vec::new());
            *input = Cached::Spent;
            old
        }
        Cached::Spent => Vec::new(),
    }
}
pub fn again(input: &mut Cached) -> Vec<u8> {
    match input {
        Cached::Ready(data) => {
            let old = std::mem::replace(data, Vec::new());
            data.push(9);
            *input = Cached::Spent;
            old
        }
        Cached::Spent => Vec::new(),
    }
}

pub trait Device {
    fn read(&mut self) -> Result<u32, u32>;
    fn flags(&self) -> Flags;
}
pub struct Flags { pub retry: bool }
pub struct Slots { pub value: u32 }
pub struct Reader<'a> {
    pub device: &'a mut (dyn Device + 'a),
    pub other: &'a mut (dyn Device + 'a),
    pub slots: &'a mut Slots,
}
pub fn run<'a>(
    n: &mut u32, yes: bool, d: &mut (dyn Device + 'a),
    f: fn(&mut (dyn Device + 'a)) -> Result<u32, u32>,
) -> Result<u32, u32> {
    if yes { f(d) } else { *n += 2; Ok(*n) }
}
pub fn two<'a>(
    n: &mut u32, yes: bool, d: &mut (dyn Device + 'a),
    f: fn(&mut (dyn Device + 'a)) -> Result<u32, u32>,
) -> Result<u32, u32> {
    if yes { f(d) } else { *n += 2; f(d) }
}
impl Reader<'_> {
    pub fn view(&self) -> &Slots { self.slots }
    pub fn same(&mut self) -> Result<u32, u32> {
        run(&mut self.slots.value, self.device.flags().retry, self.device, <dyn Device + '_>::read)
    }
    pub fn different(&mut self) -> Result<u32, u32> {
        run(&mut self.slots.value, self.other.flags().retry, self.device, <dyn Device + '_>::read)
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and rustc")
class ObjectCallback(unittest.TestCase):
    def test_scoped_replacement_and_callback(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            source = path / "lib.rs"
            source.write_text(SOURCE)
            port = path / "port"
            report = translate(source, port)
            funcs = {f["rust"].split("::")[-1]: f for f in report["functions"]}
            for name in ("remove", "run", "same", "view"):
                self.assertIsNone(funcs[name]["todo"], name)
            for name in ("again", "two", "different"):
                self.assertTrue(funcs[name]["todo"], name)
            native(self, port, """
test "shared record" {
    let slots = [Slots { value: 83 }]
    let holder = BaReborrow_Ext_Reader_slots { slots: slots[..] }
    let result = VIEW(holder)
    assert result.len() == 1 && result[0].value == 83
}

test "owner write after payload replacement" {
    let v = Cached.Ready { field0: [17u8, 41u8] }
    let old = remove(mut v)
    assert old.len() == 2 && old[0] == 17 && old[1] == 41
    assert v is .Spent
    assert remove(mut v).len() == 0
}
""".replace("VIEW", funcs["view"]["name"]), 2)
