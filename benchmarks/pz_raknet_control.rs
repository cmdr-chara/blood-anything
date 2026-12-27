use pz_network::raknet::connected::ControlMessage;
use pz_network::raknet::{DecodeResult, MAX_INTERNAL_IDS, Reader, Writer};
use std::fmt::Write;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::path::Path;

// Use the pinned private reader to compare the cursor even on a partial address.
include!("read_internal.rs");

fn bytes_literal(bytes: &[u8]) -> String {
    format!(
        "[{}]",
        bytes
            .iter()
            .map(|byte| format!("{byte}u8"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn sockets() -> Vec<SocketAddr> {
    vec![
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 16261)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 20), 52000)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(0, 0, 0, 0), 65535)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(255, 255, 255, 255), 0)),
        SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 16261, 0, 0)),
        SocketAddr::V6(SocketAddrV6::new(
            "2001:db8::42".parse().unwrap(),
            5000,
            0x1234_5678,
            7,
        )),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 20, 30, 40), 1)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(172, 16, 254, 3), 40000)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 53)),
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 1), 9999)),
    ]
}

fn internal_bytes(addrs: &[SocketAddr]) -> Vec<u8> {
    let mut writer = Writer::new();
    for addr in addrs {
        writer.address(addr);
    }
    writer.into_vec()
}

fn socket_check(expr: &str, addr: &SocketAddr) -> String {
    match addr {
        SocketAddr::V4(v4) => {
            let octets = v4.ip().octets();
            format!(
                "raknetTestV4({expr}, {}u8, {}u8, {}u8, {}u8, {}u16)",
                octets[0],
                octets[1],
                octets[2],
                octets[3],
                v4.port()
            )
        }
        SocketAddr::V6(v6) => {
            let octets = v6.ip().octets();
            format!(
                "raknetTestV6({expr}, [{}], {}u16, {}u32, {}u32)",
                octets
                    .iter()
                    .map(|byte| format!("{byte}u8"))
                    .collect::<Vec<_>>()
                    .join(", "),
                v6.port(),
                v6.flowinfo(),
                v6.scope_id()
            )
        }
    }
}

fn addresses_condition(expr: &str, addrs: &[SocketAddr]) -> String {
    let mut condition = format!("{expr}.len() == {}u64", addrs.len());
    for (index, addr) in addrs.iter().enumerate() {
        condition.push_str(&format!(
            " && {}",
            socket_check(&format!("{expr}[{index}]"), addr)
        ));
    }
    condition
}

fn bytes_condition(expr: &str, bytes: &[u8]) -> String {
    let mut condition = format!("{expr}.len() == {}u64", bytes.len());
    for (index, byte) in bytes.iter().enumerate() {
        condition.push_str(&format!(" && {expr}[{index}] == {byte}u8"));
    }
    condition
}

fn message_condition(message: &ControlMessage) -> String {
    match message {
        ControlMessage::ConnectedPing { time } => format!(
            "match m {{ .ConnectedPing {{ time: time }} => time == {time}u64, _ => false }}"
        ),
        ControlMessage::ConnectedPong {
            ping_time,
            pong_time,
        } => format!(
            "match m {{ .ConnectedPong {{ ping_time: ping_time, pong_time: pong_time }} => ping_time == {ping_time}u64 && pong_time == {pong_time}u64, _ => false }}"
        ),
        ControlMessage::ConnectionRequest {
            client_guid,
            time,
            security,
            password,
        } => format!(
            "match m {{ .ConnectionRequest {{ client_guid: client_guid, time: time, security: security, password: password }} => client_guid == {client_guid}u64 && time == {time}u64 && security == {security} && {}, _ => false }}",
            bytes_condition("password", password)
        ),
        ControlMessage::ConnectionRequestAccepted {
            client_address,
            system_index,
            internal_addresses,
            request_time,
            accept_time,
        } => format!(
            "match m {{ .ConnectionRequestAccepted {{ client_address: client_address, system_index: system_index, internal_addresses: internal_addresses, request_time: request_time, accept_time: accept_time }} => system_index == {system_index}u16 && {} && {} && request_time == {request_time}u64 && accept_time == {accept_time}u64, _ => false }}",
            socket_check("client_address", client_address),
            addresses_condition("internal_addresses", internal_addresses)
        ),
        ControlMessage::NewIncomingConnection {
            server_address,
            internal_addresses,
            ping_time,
            pong_time,
        } => format!(
            "match m {{ .NewIncomingConnection {{ server_address: server_address, internal_addresses: internal_addresses, ping_time: ping_time, pong_time: pong_time }} => {} && {} && ping_time == {ping_time}u64 && pong_time == {pong_time}u64, _ => false }}",
            socket_check("server_address", server_address),
            addresses_condition("internal_addresses", internal_addresses)
        ),
        ControlMessage::Disconnect => "match m { .Disconnect => true, _ => false }".into(),
    }
}

fn append_decode_assert(
    tests: &mut String,
    bytes: &[u8],
    expected: &DecodeResult<Option<ControlMessage>>,
) {
    let literal = bytes_literal(bytes);
    match expected {
        Err(error) => writeln!(
            tests,
            "    assert match (try raknet__connected__ControlMessage_decode({literal})) {{ .Err(e) => e.value.field0 == {:?}, .Ok(_) => false }}",
            error.0
        )
        .unwrap(),
        Ok(None) => writeln!(
            tests,
            "    assert match (try raknet__connected__ControlMessage_decode({literal})) {{ .Ok(v) => match v {{ .Some(_) => false, .None => true }}, .Err(_) => false }}"
        )
        .unwrap(),
        Ok(Some(message)) => writeln!(
            tests,
            "    assert match (try raknet__connected__ControlMessage_decode({literal})) {{ .Ok(v) => match v {{ .Some(m) => {}, .None => false }}, .Err(_) => false }}",
            message_condition(message)
        )
        .unwrap(),
    }
}

fn append_truncations(tests: &mut String, encoded: &[u8]) {
    for len in 0..encoded.len() {
        let bytes = &encoded[..len];
        append_decode_assert(tests, bytes, &ControlMessage::decode(bytes));
    }
}

fn valid_messages(addrs: &[SocketAddr]) -> Vec<(&'static str, ControlMessage)> {
    vec![
        (
            "ping",
            ControlMessage::ConnectedPing {
                time: 0x0102_0304_0506_0708,
            },
        ),
        (
            "pong",
            ControlMessage::ConnectedPong {
                ping_time: 1,
                pong_time: u64::MAX,
            },
        ),
        (
            "request",
            ControlMessage::ConnectionRequest {
                client_guid: 0xdead_beef_cafe_f00d,
                time: 42,
                security: true,
                password: vec![0, 1, 0xfe, 0xff, b'a', b'z'],
            },
        ),
        (
            "accepted",
            ControlMessage::ConnectionRequestAccepted {
                client_address: addrs[0],
                system_index: 7,
                internal_addresses: addrs.to_vec(),
                request_time: 3,
                accept_time: 4,
            },
        ),
        (
            "incoming",
            ControlMessage::NewIncomingConnection {
                server_address: addrs[5],
                internal_addresses: addrs.to_vec(),
                ping_time: 5,
                pong_time: 6,
            },
        ),
        ("disconnect", ControlMessage::Disconnect),
    ]
}

fn helpers() -> &'static str {
    r#"priv fn raknetTestV4(addr: Ext_std__net__SocketAddr, a: u8, b: u8, c: u8, d: u8, port: u16) -> bool {
    match addr { .V4 { field0: v } => v.ip.octets[0] == a && v.ip.octets[1] == b && v.ip.octets[2] == c && v.ip.octets[3] == d && v.port == port, _ => false }
}

priv fn raknetTestV6(addr: Ext_std__net__SocketAddr, octets: [u8; 16], port: u16, flowinfo: u32, scope: u32) -> bool {
    match addr { .V6 { field0: v } => v.ip.octets == octets && v.port == port && v.flowinfo == flowinfo && v.scope_id == scope, _ => false }
}

"#
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    let addrs = sockets();
    assert_eq!(addrs.len(), MAX_INTERNAL_IDS);
    let mut tests = String::from("namespace ba_pz_network\n");
    tests.push_str(helpers());

    tests.push_str("test \"raknet read internal sockets\" {\n");
    let internal = internal_bytes(&addrs);
    writeln!(
        tests,
        "    let reader = Reader {{ buf: {}, pos: 0u64 }}",
        bytes_literal(&internal)
    )
    .unwrap();
    tests.push_str("    let got = match (try read_internal(mut reader)) { .Ok(v) => v, .Err(_) => { assert false } }\n");
    let mut reader = Reader::new(&internal);
    let expected = read_internal(&mut reader).unwrap();
    assert_eq!(expected, addrs);
    writeln!(tests, "    assert reader.pos == {}u64", reader.position()).unwrap();
    writeln!(tests, "    assert got.len() == {}u64", addrs.len()).unwrap();
    for (index, addr) in addrs.iter().enumerate() {
        writeln!(
            tests,
            "    assert {}",
            socket_check(&format!("got[{index}]"), addr)
        )
        .unwrap();
    }
    tests.push_str("}\n");

    tests.push_str("test \"raknet read internal truncations\" {\n");
    for len in 0..internal.len() {
        let bytes = &internal[..len];
        let mut reader = Reader::new(bytes);
        let message = read_internal(&mut reader).unwrap_err().0;
        writeln!(
            tests,
            "    let r{len} = Reader {{ buf: {}, pos: 0u64 }}\n    assert match (try read_internal(mut r{len})) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(_) => false }}\n    assert r{len}.pos == {}u64",
            bytes_literal(bytes), reader.position()
        )
        .unwrap();
    }
    tests.push_str("}\n");

    for (name, message) in valid_messages(&addrs) {
        let encoded = message.encode();
        writeln!(
            tests,
            "test \"raknet decode {name} valid and truncations\" {{"
        )
        .unwrap();
        assert_eq!(ControlMessage::decode(&encoded), Ok(Some(message.clone())));
        append_decode_assert(&mut tests, &encoded, &ControlMessage::decode(&encoded));
        append_truncations(&mut tests, &encoded);
        if matches!(
            message,
            ControlMessage::ConnectedPing { .. }
                | ControlMessage::ConnectedPong { .. }
                | ControlMessage::Disconnect
        ) {
            let mut extra = encoded.clone();
            extra.extend_from_slice(&[0xaa, 0x00, 0xff]);
            append_decode_assert(&mut tests, &extra, &ControlMessage::decode(&extra));
        }
        tests.push_str("}\n");
    }

    tests.push_str("test \"raknet decode ids and bad address\" {\n");
    for bytes in [
        vec![],
        vec![0x86, 0, 1],
        vec![0xff],
        vec![0x11],
        vec![0x1b, 9],
    ] {
        append_decode_assert(&mut tests, &bytes, &ControlMessage::decode(&bytes));
    }
    for (_, message) in valid_messages(&addrs).into_iter().filter(|(_, message)| {
        matches!(
            message,
            ControlMessage::ConnectionRequestAccepted { .. }
                | ControlMessage::NewIncomingConnection { .. }
        )
    }) {
        let mut bad = message.encode();
        bad[1] = 9;
        append_decode_assert(&mut tests, &bad, &ControlMessage::decode(&bad));
    }
    tests.push_str("}\n");

    std::fs::write(output.join("raknet_control_test.blood"), tests)
}
