use serde_json::Value;

fn main() {
    let empty: Vec<String> = vec![];
    println!("empty {}", Value::from(empty));
    println!("one {}", Value::from(vec!["xyz".to_string()]));
    println!("two {}", Value::from(vec!["a".to_string(), "bc".to_string()]));
}
