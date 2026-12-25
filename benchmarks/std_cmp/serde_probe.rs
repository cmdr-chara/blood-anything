
pub struct SerializeTupleVariant {
    name: String,
    vec: Vec<String>,
}

pub struct SerializeStructVariant {
    name: String,
    map_keys: Vec<String>,
}

pub struct VariantSerializer;

impl VariantSerializer {
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<SerializeTupleVariant, ()> {
        Ok(SerializeTupleVariant {
            name: String::from(variant),
            vec: Vec::with_capacity(len),
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<SerializeStructVariant, ()> {
        Ok(SerializeStructVariant {
            name: String::from(variant),
            map_keys: Vec::new(),
        })
    }
}

fn checksum_str(s: &str) -> u64 {
    let mut total = s.len() as u64;
    for (i, b) in s.bytes().enumerate() {
        total = total.wrapping_mul(31).wrapping_add(b as u64).wrapping_add(i as u64);
    }
    total
}

pub fn tuple_variant_check(seed: u64) -> u64 {
    let len = (seed % 7) as usize;
    let variant: &'static str = if seed % 2 == 0 { "Nested" } else { "Value" };
    let ser = VariantSerializer;
    match ser.serialize_tuple_variant("TestEnum", seed as u32, variant, len) {
        Ok(v) => {
            let mut total = checksum_str(&v.name);
            total = total.wrapping_mul(31).wrapping_add(v.vec.len() as u64);
            total
        }
        Err(_) => 0,
    }
}

pub fn struct_variant_check(seed: u64) -> u64 {
    let len = (seed % 7) as usize;
    let variant: &'static str = if seed % 2 == 0 { "Struct" } else { "Other" };
    let ser = VariantSerializer;
    match ser.serialize_struct_variant("TestEnum", seed as u32, variant, len) {
        Ok(v) => {
            let mut total = checksum_str(&v.name);
            total = total.wrapping_mul(31).wrapping_add(v.map_keys.len() as u64);
            total
        }
        Err(_) => 0,
    }
}
