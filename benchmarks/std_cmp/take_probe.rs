struct Node {
    value: u32,
    next: Option<Box<Node>>,
}

struct List {
    head: Option<Box<Node>>,
    len: u32,
}

impl List {
    fn push(&mut self, value: u32) {
        let next = self.head.take();
        self.head = Some(Box::new(Node { value, next }));
        self.len += 1;
    }
}

struct Fields {
    items: Option<Vec<u32>>,
    pair: (Option<String>, u32),
}

pub fn list_take_probe(n: u8) -> u32 {
    let mut list = List { head: None, len: 0 };
    list.push(n as u32);
    list.push(2);
    let taken = list.head.take();
    let value = match taken {
        Some(node) => node.value,
        None => 90,
    };
    value + list.head.is_none() as u32 * 100 + list.len * 1000
}

pub fn field_take_probe(n: u8) -> u32 {
    let mut fields = Fields { items: Some(vec![n as u32, 3]), pair: (Some("ab".to_string()), 7) };
    let items = fields.items.take();
    let again = fields.items.take();
    let text = fields.pair.0.take();
    let mut total = fields.pair.1 + again.is_some() as u32 * 50;
    if let Some(items) = items {
        total += items[0] * 10 + items.len() as u32;
    }
    if let Some(text) = text {
        total += text.len() as u32 * 10000;
    }
    total + fields.pair.0.is_none() as u32 * 100000
}
