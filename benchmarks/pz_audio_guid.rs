//! Rust-oracle proofs for the audio GUID text parser.
use std::fmt::Write;
use std::path::Path;

include!("guid_parse_extracted.rs");

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', "$$")
}

fn blood_array(bytes: &[u8; 16]) -> String {
    let mut out = String::from("[");
    for (index, byte) in bytes.iter().enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        write!(out, "{byte}u8").unwrap();
    }
    out.push(']');
    out
}

pub(super) fn generate(output: &Path) -> std::io::Result<()> {
    let cases = [
        "{00112233-4455-6677-8899-aabbccddeeff}",
        "00112233-4455-6677-8899-aabbccddeeff",
        "{{00112233-4455-6677-8899-aabbccddeeff}}",
        "00112233445566778899aabbccddeeff",
        "00-112233445566778899aabbccddeeff",
        "{FFEEDDCC-BBAA-9988-7766-554433221100}",
        "{00112233-4455-6677-8899-aabbccddeef}",
        "{00112233-4455-6677-8899-aabbccddeeff00}",
        "{00112233-4455-6677-8899-aabbccddeefg}",
        "",
        "{}",
        " {00112233-4455-6677-8899-aabbccddeeff}",
        "{00112233-4455-6677-8899-aabbccddeeff} ",
        "{00112233-4455-6677-8899-aabbccddeefé}",
        // The length is exactly 32 bytes but the first pair splits a scalar.
        "0é12233445566778899aabbccddeeff",
    ];
    let mut tests = String::from("namespace ba_pz_audio\ntest \"audio guid parser\" {\n");
    for input in cases {
        match Guid::parse(input) {
            Some(guid) => writeln!(
                tests,
                "    assert match reader__Guid_parse({}) {{ .Some(g) => g.field0 == {}, .None => false }}",
                q(input),
                blood_array(&guid.0)
            )
            .unwrap(),
            None => writeln!(
                tests,
                "    assert match reader__Guid_parse({}) {{ .Some(_) => false, .None => true }}",
                q(input)
            )
            .unwrap(),
        }
    }
    tests.push_str("}\n");
    std::fs::write(output.join("audio_guid_test.blood"), tests)
}
