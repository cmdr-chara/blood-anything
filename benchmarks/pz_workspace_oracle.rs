//! Generate native Blood tests from the pinned pz-rs workspace (docs/status.md).
use pz_engine::world_hud::WorldHudCamera;
use pz_inventory::device::DevicePresetsRef;
use pz_kahlua::TableRef;
use pz_kahlua::java_io::JavaWrite;
use pz_kahlua::table::TableAccessError;
use pz_kahlua::table_save::{Flavor, TableSaveWriter};
use pz_kahlua::{Value, table::RetiredTableValues};
use pz_lua_api::bind_java_util::JavaMap;
use pz_lua_api::chat::{ChatBase, ChatKind, ChatTab};
use pz_lua_api::global_objects::{GlobalObjectSystem, GridBounds, Side, init_lookup, reset_lookup};
use pz_lua_api::hud::host::HudCamera;
use pz_world_render::SharedCameraFrame;
use std::fmt::Write;
use std::path::Path;
use std::{cell::Cell, rc::Rc};

fn identity() -> String {
    let a = TableRef::new();
    let b = TableRef::new();
    let mut test = String::from("namespace ba_pz_kahlua\ntest \"table identity\" {\n");
    for mode in ["free", "reading", "writing"] {
        let _reader = (mode == "reading").then(|| a.try_borrow_body().unwrap());
        let _writer = (mode == "writing").then(|| a.try_borrow_body_mut().unwrap());
        // Assign tokens by construction, independently of the Rust comparison.
        let handles = [
            (a.clone(), 1),
            (b.clone(), 2),
            (a.clone(), 1),
            (b.clone(), 2),
        ];
        for (left, i) in &handles {
            for (right, j) in &handles {
                writeln!(
                    test,
                    "    assert table__TableRef_ptr_eq(BaOpaqueRcIdentity {{ token: {i}u64 }}, BaOpaqueRcIdentity {{ token: {j}u64 }}) == {}",
                    left.ptr_eq(right)
                ).unwrap();
            }
        }
    }
    test + "}\n"
}

fn table_sizes(error_wrapper: &str) -> String {
    let table = TableRef::new();
    let alias = table.clone();
    let mut tests = String::from("namespace ba_pz_kahlua\n");
    let mut check = |state: &str| {
        writeln!(tests, "test \"table size {state}\" {{").unwrap();
        // Count the keys independently of the four methods under test.
        match alias.try_keys() {
            Ok(keys) => writeln!(
                tests,
                "    let view: Option<u64> = .Some({}u64)\n    \
                 assert table__TableRef_size(view) == {}u64\n    \
                 assert table__TableRef_is_empty(view) == {}\n    \
                 assert (try table__TableRef_try_size(view)).ok() == Option<u64>.Some({}u64)\n    \
                 assert (try table__TableRef_try_is_empty(view)).ok() == Option<bool>.Some({})",
                keys.len(),
                table.size(),
                table.is_empty(),
                table.try_size().unwrap(),
                table.try_is_empty().unwrap(),
            )
            .unwrap(),
            Err(error) => {
                assert_eq!(error, TableAccessError::Borrowed);
                assert_eq!(table.try_size(), Err(TableAccessError::Borrowed));
                assert_eq!(table.try_is_empty(), Err(TableAccessError::Borrowed));
                // The infallible getters panic during a write.
                tests.push_str("    let view: Option<u64> = .None\n");
                for method in ["try_size", "try_is_empty"] {
                    writeln!(
                        tests,
                        "    assert (try {{ table__TableRef_{method}(view)?; false }} \
                         catch {{ {error_wrapper} {{ value: .Borrowed }} => true, _ => false }})"
                    )
                    .unwrap();
                }
            }
        }
        tests.push_str("}\n");
    };

    check("empty");
    alias.set_int(42, 1);
    check("sparse key");
    alias.set_str("label", 2);
    alias.set_int(42, 3);
    let first = table.try_borrow_body().unwrap();
    let second = alias.try_borrow_body().unwrap();
    check("two readers");
    drop(first);
    check("one reader");
    drop(second);
    check("after readers");
    let writer = alias.try_borrow_body_mut().unwrap();
    check("writer");
    drop(writer);
    check("after writer");
    alias.wipe();
    check("cleared");
    tests
}

fn presets() -> String {
    let presets = DevicePresetsRef::default();
    let alias = presets.clone();
    let mut test = String::from("namespace ba_pz_inventory\ntest \"preset read\" {\n");
    for (i, n) in [-155, -1, 0, 1, 10, 42, i32::MAX].into_iter().enumerate() {
        alias.set_max_presets(n);
        let value = alias.owner().try_borrow().unwrap().max_presets;
        writeln!(
            test,
            "    let state{i}: Option<DevicePresetsView> = \
            .Some(DevicePresetsView {{ max_presets: {value} }})"
        )
        .unwrap();
        writeln!(
            test,
            "    assert device__DevicePresetsRef_max_presets(state{i}) == {}",
            presets.max_presets()
        )
        .unwrap();
    }
    test + "}\n"
}

fn camera() -> String {
    let frame = SharedCameraFrame::default();
    let camera = WorldHudCamera(frame.clone());
    let mut test = String::from(
        "namespace ba_pz_engine\ntest \"camera frame\" {\n    let o = \
         ba_pz_world_render.PlayerCameraOffsets { right_click: (0.0, 0.0), \
         t_off: .None, defered: (0.0, 0.0) }\n",
    );
    for n in 0..4 {
        frame.borrow_mut().frame_player_index = n;
        let value = frame.try_borrow().unwrap().frame_player_index;
        writeln!(
            test,
            "    let view{n}: Option<ba_pz_world_render.CameraFrame> = \
            .Some(ba_pz_world_render.CameraFrame {{ cameras: [.None, .None, .None, .None], \
            offsets: [o, o, o, o], player_index: 0, frame_player_index: {value} }})"
        )
        .unwrap();
        writeln!(
            test,
            "    assert world_hud__WorldHudCamera_frame_player_index(view{n}) == {}",
            camera.frame_player_index()
        )
        .unwrap();
    }
    test + "}\n"
}

fn writers() -> String {
    let mut tests = String::from("namespace ba_pz_kahlua\n");
    for (name, flavor) in [
        ("ByteBuffer", Some(Flavor::ByteBuffer)),
        ("DataStream", Some(Flavor::DataStream)),
        ("utf", None),
    ] {
        writeln!(tests, "test \"wire {name}\" {{").unwrap();
        for (i, value) in ["", "text", "à東京", "a𐐀b", "λ𐀀"].into_iter().enumerate() {
            // Start with a nonempty buffer so replacing it would fail the comparison.
            let mut bytes = vec![17u8];
            writeln!(tests, "    let b{i}: Vec<u8> = [17u8]").unwrap();
            if let Some(flavor) = flavor {
                bytes.write_string(value, flavor).unwrap();
                writeln!(
                    tests,
                    "    std__vec__Vec_u8__write_string(mut b{i}, {value:?}, \
                    Flavor.{name}) catch {{ _ => {{ assert false }} }}"
                )
                .unwrap();
            } else {
                bytes.write_string_utf(Some(value));
                writeln!(
                    tests,
                    "    std__vec__Vec_u8__write_string_utf(mut b{i}, Option<str>.Some({value:?}))"
                )
                .unwrap();
            }
            writeln!(tests, "    let expected{i}: Vec<u8> = {bytes:?}").unwrap();
            writeln!(tests, "    assert b{i}.len() == expected{i}.len()").unwrap();
            writeln!(
                tests,
                "    for j in 0u64..b{i}.len() {{ assert b{i}[j] == expected{i}[j] }}"
            )
            .unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn chat_states(tests: &mut String) {
    let chat = ChatBase::new_single_player(ChatKind::General);
    let alias = Rc::clone(&chat);
    let mut check = |chat: &ChatBase, state: &str, count: usize, present: bool| {
        writeln!(tests, r#"test "chat {state}" {{
    let view = ChatBaseView {{ kind: .General, title_id: "", chat_type: .General, custom_tag: "", settings: .None, chat_tab: .Some({present}), messages: .Some({count}u64) }}
    assert chat__base__ChatBase_message_count(view) == {}u64
    assert chat__base__ChatBase_has_chat_tab(view) == {}
}}"#, chat.message_count(), chat.has_chat_tab()).unwrap();
    };
    check(&chat, "new", 0, false);
    alias.set_chat_tab(Some(Rc::new(ChatTab::new(3, "general"))));
    check(&chat, "attach", 0, true);
    alias.show_message_text(Some("uno"), Some("A")).unwrap();
    check(&chat, "message", 1, true);
    alias.set_chat_tab(Some(Rc::new(ChatTab::new(4, "other"))));
    assert_eq!(chat.get_tab_id().unwrap(), 4);
    check(&chat, "replace_tab", 1, true);
    alias.set_chat_tab(None);
    check(&chat, "detach", 1, false);
    alias.show_message_text(Some("due"), Some("B")).unwrap();
    check(&chat, "message_without_tab", 2, false);

    let radio = ChatBase::new_single_player(ChatKind::Radio);
    radio.show_message_text(Some("radio"), Some("C")).unwrap();
    check(&radio, "radio message", 0, false);
}

fn check_map(tests: &mut String, map: &JavaMap, state: &str, expected: usize) {
    writeln!(tests, r#"test "map {state}" {{
    let view = JavaMapView {{ class: "", linked: false, initial: 0u64, transient_snapshot: false, entries: .Some({expected}u64) }}
    assert bind_java_util__JavaMap_len(view) == {}u64
    assert bind_java_util__JavaMap_is_empty(view) == {}
}}"#, map.len(), map.is_empty()).unwrap();
}

fn map_states(tests: &mut String) {
    let map = JavaMap::hash_map();
    let key = Value::str("caffè");
    check_map(tests, &map, "new", 0);
    map.put(key.clone(), Value::Num(1.0));
    check_map(tests, &map, "insert", 1);
    let previous = map.put(Value::str("caffè"), Value::Num(2.0));
    assert!(matches!(previous, Value::Num(1.0)));
    check_map(tests, &map, "replace", 1);
    map.put(Value::Num(7.0), Value::Nil);
    check_map(tests, &map, "nil_value", 2);
    assert!(map.remove(&Value::str("missing")).is_none());
    check_map(tests, &map, "missing", 2);
    assert!(matches!(map.remove(&key), Some(Value::Num(2.0))));
    check_map(tests, &map, "remove", 1);
    assert!(matches!(map.remove(&Value::Num(7.0)), Some(Value::Nil)));
    check_map(tests, &map, "last_removed", 0);

    // Only ordered() should call the owner. len() and is_empty() read the mirror.
    let reads = Rc::new(Cell::new(0usize));
    let calls = Rc::clone(&reads);
    let live = JavaMap::live(
        move || {
            calls.set(calls.get() + 1);
            vec![(Value::str("live"), Value::Num(9.0))]
        },
        None,
    );
    check_map(tests, &live, "live_initial", 0);
    assert_eq!(reads.get(), 0);
    assert_eq!(live.ordered().len(), 1);
    check_map(tests, &live, "live_refreshed", 1);
    assert_eq!(reads.get(), 1);
    let transient = live.with_transient_snapshots();
    assert_eq!(transient.ordered().len(), 1);
    check_map(tests, &transient, "live_scope_dropped", 0);
    assert_eq!(reads.get(), 2);
}

fn object_states(tests: &mut String) {
    init_lookup(GridBounds {
        min_x: 0,
        min_y: 0,
        width: 1,
        height: 1,
    });
    let system = GlobalObjectSystem::new(Side::Server, "oracle").unwrap();
    let alias = system.rc();
    let mut check = |state: &str, expected: usize| {
        let count = system.object_count();
        assert_eq!(count, expected, "{state}");
        assert!(system.object_by_index(expected as i32).is_none());
        if expected > 0 {
            assert!(system.object_by_index(expected as i32 - 1).is_some());
        }
        writeln!(tests, r#"test "objects {state}" {{
    let view = GlobalObjectSystemView {{ side: .Server, name: "oracle", objects: .Some({expected}u64) }}
    assert global_objects__GlobalObjectSystem_object_count(view) == {count}u64
}}"#).unwrap();
    };
    check("new", 0);
    let first = alias.new_object(1, 2, 0).unwrap();
    check("insert", 1);
    assert!(alias.new_object(1, 2, 0).is_err());
    check("duplicate_rejected", 1);
    alias.new_object(1, 2, 1).unwrap();
    check("other_z", 2);
    alias.remove_object(&first).unwrap();
    check("remove", 1);
    assert!(alias.remove_object(&first).is_err());
    check("second_removal_rejected", 1);
    alias.reset();
    check("reset", 0);
    reset_lookup();
}

fn retired_states() -> String {
    let mut tests = String::from("namespace ba_pz_kahlua\n");
    let mut check = |values: &RetiredTableValues, state: &str, expected: usize| {
        writeln!(
            tests,
            r#"test "retired {state}" {{
    let view = RetiredTableValuesView {{ values: {expected}u64 }}
    assert table__RetiredTableValues_len(view) == {}u64
    assert table__RetiredTableValues_is_empty(view) == {}
}}"#,
            values.len(),
            values.is_empty()
        )
        .unwrap();
    };
    let mut values = RetiredTableValues::new();
    check(&values, "new", 0);
    values.push(Value::Nil);
    check(&values, "nil", 1);
    let mut donor = RetiredTableValues::new();
    donor.push(Value::str("x"));
    donor.push(Value::str("x"));
    check(&donor, "donor_duplicates", 2);
    values.append(&mut donor);
    check(&values, "appended", 3);
    check(&donor, "drained", 0);
    values.append(&mut donor);
    check(&values, "append_empty", 3);
    tests
}

fn main() -> std::io::Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .expect("pass the translated workspace directory");
    let output = Path::new(&output);
    std::fs::write(output.join("identity_test.blood"), identity())?;
    // The driver numbers failure wrappers in discovery order.
    let types = std::fs::read_to_string(output.join("pz_kahlua/mod.blood"))?;
    let wrapper = types
        .lines()
        .find_map(|line| {
            line.strip_prefix("pub struct ")?
                .strip_suffix(" { value: TableAccessError }")
        })
        .expect("TableAccessError failure wrapper");
    std::fs::write(output.join("table_sizes_test.blood"), table_sizes(wrapper))?;
    let mut summaries = String::from("namespace ba_pz_lua_api\n");
    chat_states(&mut summaries);
    map_states(&mut summaries);
    object_states(&mut summaries);
    std::fs::write(output.join("summaries_test.blood"), summaries)?;
    std::fs::write(output.join("retired_test.blood"), retired_states())?;
    std::fs::write(output.join("presets_test.blood"), presets())?;
    std::fs::write(output.join("wire_test.blood"), writers())?;
    std::fs::write(output.join("hud_test.blood"), camera())
}
