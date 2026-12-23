pub fn sizes(x:i32) -> u64 {
 let mut values: Vec<i32> = Vec::new();
 values.push(x);
 let mut dict: std::collections::HashMap<i32,i32> = std::collections::HashMap::new();
 dict.insert(x, values[0]);
 let mut label: String = String::new();
 label.push_str("item");
 (dict.len() + values.len()+label.len()) as u64
}
