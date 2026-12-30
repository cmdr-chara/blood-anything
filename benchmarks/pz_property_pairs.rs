//! Print Blood comparisons for borrowed property pairs in Rust sort order.
use pz_world::sprite::{PropertyContainer, PropertyValueMap, TilePropertyAliasMap};

fn main() {
    let names = ["z", "a/B", "λ", "a", "A", "猫"];
    let mut values = PropertyValueMap::default();
    for name in names {
        values.put(name, vec!["old".into(), format!("value-{name}")]);
    }
    let alias = TilePropertyAliasMap::generate(&values, &[]);
    let mut container = PropertyContainer::default();
    let mut entries = Vec::new();
    println!("namespace ba_pz_world");
    println!("test \"sort property pairs after each insertion\" {{");
    println!("    let properties: Vec<TileProperty> = []");
    for property in &alias.properties {
        println!(
            "    properties.push(move TileProperty {{ property_name: {:?}, possible_values: {:?}, id_map: Map.new() }})",
            property.property_name, property.possible_values
        );
    }
    println!("    let alias = TilePropertyAliasMap {{ property_to_id: Map.new(), properties: properties }}");
    for count in 0..=names.len() {
        if count > 0 {
            let name = names[count - 1];
            let value = format!("value-{name}");
            let id = alias.id_from_property_name(name);
            entries.push((id, alias.id_from_property_value(id, &value)));
            container.set_raw(&alias, name, &value);
        }
        let expected = container.property_pairs(&alias);
        println!("    let input{count} = PropertyContainer {{ sprite_flags1: 0, sprite_flags2: 0, entries: {entries:?} }}");
        println!("    let pairs{count} = sprite__properties__PropertyContainer_property_pairs(input{count}, alias)");
        println!("    assert pairs{count}.len() == {}", expected.len());
        for (i, (key, value)) in expected.iter().enumerate() {
            println!("    assert pairs{count}[{i}].0 == {key:?}");
            println!("    assert pairs{count}[{i}].1 == {value:?}");
        }
    }
    println!("}}");
}
