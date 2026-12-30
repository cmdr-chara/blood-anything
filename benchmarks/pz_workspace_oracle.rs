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
use pz_world::{defs, java};
use pz_world_render::SharedCameraFrame;
use std::fmt::Write;
use std::path::Path;
use std::{cell::Cell, rc::Rc};

fn absent_handles() -> (String, String) {
    use pz_inventory::{ItemContext, ItemEnv, api::Offline, env::NoItemEnv};
    use pz_lua_api::chat::ChatPlayers;

    struct NoPlayers;
    impl ChatPlayers for NoPlayers {}

    fn check(test: &mut String, call: &str, absent: bool) {
        writeln!(test, "    assert (match {call} {{ .None => true, .Some(_) => false }}) == {absent}").unwrap();
    }

    let mut items = String::from("namespace ba_pz_inventory\ntest \"offline inventory defaults\" {\n");
    for id in [i16::MIN, -1, 0, i16::MAX] {
        check(&mut items, &format!("template<NoItemEnv>(NoItemEnv {{}}, {id}i16)"),
              NoItemEnv.template(id).is_none());
    }
    for name in ["", "Base.Axe", "è"] {
        check(&mut items, &format!("api__Offline_script(Offline {{}}, {name:?})"),
              Offline.script(name).is_none());
        check(&mut items, &format!("create_item<Offline>(Offline {{}}, {name:?})"),
              Offline.create_item(name).is_none());
    }
    items.push_str("}\n");

    let mut chat = String::from("namespace ba_pz_lua_api\ntest \"absent chat players\" {\n");
    check(&mut chat, "instance_5<NoPlayers>(NoPlayers {})", NoPlayers.instance().is_none());
    for index in [0, 1, usize::MAX] {
        check(&mut chat, &format!("player_2<NoPlayers>(NoPlayers {{}}, {index}u64)"),
              NoPlayers.player(index).is_none());
    }
    chat.push_str("}\n");
    (items, chat)
}

fn utf16_order() -> String {
    let mut tests = String::from("namespace ba_pz_scripts\ntest \"script and Lua UTF-16 ordering\" {\n");
    // The leading surrogate of U+10000 sorts before U+E000 in UTF-16.
    let texts = ["", "a", "ab", "a\0", "\u{d7ff}", "\u{e000}", "\u{ffff}",
                 "\u{10000}", "\u{10001}", "\u{10ffff}"];
    for a in texts {
        for b in texts {
            let args = format!("\"{}\", \"{}\"", a.escape_unicode(), b.escape_unicode());
            let script = pz_scripts::java::compare(a, b);
            let lua = pz_kahlua::exec::java_compare(a, b);
            writeln!(tests, "    assert match compare({args}) {{ .{script:?} => true, _ => false }}").unwrap();
            writeln!(tests, "    assert match ba_pz_kahlua.java_compare({args}) {{ .{lua:?} => true, _ => false }}").unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn value_tags() -> String {
    use pz_kahlua::vm::{LuaClosure, NativeFunction};

    struct Object;
    impl pz_kahlua::LuaObject for Object {
        fn class_name(&self) -> &str { "Object" }
        fn as_any(&self) -> &dyn std::any::Any { self }
    }

    let table = TableRef::new();
    let values = [
        Value::Nil,
        Value::Bool(false),
        Value::Bool(true),
        Value::Num(-0.0),
        Value::Num(42.5),
        Value::Num(f64::from_bits(0x7ff8000012345678)),
        Value::str(""),
        Value::str("caffè 🦀"),
        Value::str("quote \" and newline\n"),
        Value::str("  -42.5e2 "),
        Value::str("-0"),
        Value::str("1e309"),
        Value::str("NaN"),
        Value::str("0x1.8p1"),
        Value::str("12.3x"),
        Value::Table(table.clone()),
        Value::Closure(LuaClosure::new(Default::default(), table.clone())),
        Value::Native(NativeFunction::new("probe", |_| Ok(0))),
        Value::Coroutine(Default::default()),
        Value::Object(Rc::new(Object)),
    ];
    let _writer = table.try_borrow_body_mut().unwrap();
    let mut test = String::from("namespace ba_pz_kahlua\ntest \"borrowed Lua values\" {\n");
    for (i, value) in values.iter().enumerate() {
        let view = match value {
            Value::Nil => "Nil".into(),
            Value::Bool(b) => format!("Bool {{ field0: {b} }}"),
            Value::Num(n) => format!("Num {{ field0: f64.from_bits({}u64) }}", n.to_bits()),
            Value::Str(s) => format!("Str {{ field0: {s:?} }}"),
            Value::Table(_) => "Table { field0: () }".into(),
            Value::Closure(_) => "Closure { field0: () }".into(),
            Value::Native(_) => "Native { field0: () }".into(),
            Value::Coroutine(_) => "Coroutine { field0: () }".into(),
            Value::Object(_) => "Object { field0: () }".into(),
        };
        writeln!(test, "    let v{i}: ValueView = .{view}").unwrap();
        for (method, expected) in [
            ("is_nil", value.is_nil()),
            ("truthy", value.truthy()),
            ("is_function", value.is_function()),
        ] {
            writeln!(test, "    assert value__Value_{method}(v{i}) == {expected}").unwrap();
        }
        writeln!(test, "    assert value__Value_type_name(v{i}) == {:?}", value.type_name()).unwrap();
        match value.as_str() {
            Some(s) => writeln!(test, "    assert match value__Value_as_str(v{i}) {{ .Some(x) => x == {s:?}, .None => false }}"),
            None => writeln!(test, "    assert value__Value_as_str(v{i}).is_none()"),
        }.unwrap();
        for (method, result) in [
            ("value__Value_as_num", value.as_num()),
            ("raw_tonumber", pz_kahlua::exec::raw_tonumber(value)),
        ] {
            match result {
                Some(n) => writeln!(test, "    assert match {method}(v{i}) {{ .Some(x) => x.to_bits() == {}u64, .None => false }}", n.to_bits()),
                None => writeln!(test, "    assert {method}(v{i}).is_none()"),
            }.unwrap();
        }
    }
    for (i, key) in values.iter().enumerate() {
        for (j, value) in values.iter().enumerate() {
            let expected = pz_kahlua::table_save::can_save(key, value);
            writeln!(test, "    assert can_save(v{i}, v{j}) == {expected}").unwrap();
        }
    }
    test + "}\n"
}

fn value_constructors() -> String {
    let mut test = String::from("namespace ba_pz_kahlua\ntest \"Lua value constructors\" {\n");
    for bits in [0, 1, (-0.0f64).to_bits(), f64::INFINITY.to_bits(), 0x7ff8000012345678] {
        let Value::Num(n) = Value::from(f64::from_bits(bits)) else { panic!() };
        writeln!(test, "    assert match value__Value_from(f64.from_bits({bits}u64)) {{ .Num {{ field0: n }} => n.to_bits() == {}u64 }}", n.to_bits()).unwrap();
    }
    for i in [i32::MIN, -1, 0, 42, i32::MAX] {
        let Value::Num(n) = Value::from(i) else { panic!() };
        writeln!(test, "    assert match value__Value_from_2({i}) {{ .Num {{ field0: n }} => n.to_bits() == {}u64 }}", n.to_bits()).unwrap();
    }
    for b in [true, false] {
        let Value::Bool(expected) = Value::from(b) else { panic!() };
        writeln!(test, "    assert match value__Value_from_3({b}) {{ .Bool {{ field0: b }} => b == {expected} }}").unwrap();
    }
    test + "}\n"
}

fn square_value() -> &'static str {
    use pz_engine::world_hud::{NoPickHooks, PickHooks};
    let square = pz_world::IsoGridSquare::new(2, 3, 0);
    assert!(matches!(NoPickHooks.square_value(&square), Value::Nil));
    r#"namespace ba_pz_engine
test "default square hook returns Lua nil" {
    let sq = ba_pz_world.IsoGridSquareView {
        x: 2, y: 3, z: 0, chunk_hot_save: .None, room_id: -1,
        roof_hide_building: .None, associated_building: .None,
        special_objects: [], next_object_id: 0, erosion: .None,
        moving_objects: [], mod_data: .None, overlay_done: false,
        have_sheet_rope: false, seen: [false, false, false, false], trap_position: .None,
        properties: ba_pz_world.PropertyContainer {
            sprite_flags1: 0, sprite_flags2: 0, entries: []
        },
        has_types: 0, has_tree: false, have_roof: false, burnt_out: false,
        surface: ba_pz_world.SurfaceInfo {
            surface: 0, is_surface_offset: false, is_table: false, is_table_top: false,
            stack_replace_tile_offset: 0, item_height: 0,
            sloped_surface_height_min: 0, sloped_surface_height_max: 0
        },
        sloped_surface_direction: .None, collide_matrix: 134217727,
        path_matrix: 134217727, vision_matrix: 0, has_flies: false
    }
    assert match square_value<NoPickHooks>(NoPickHooks {}, sq) { .Nil => true }
}
"#
}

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
    let list = presets.list();
    let mut test = format!(
        "namespace ba_pz_inventory\ntest \"preset alias\" {{\n    let slot: Option<DevicePresetsView> = .Some(DevicePresetsView {{ max_presets: {} }})\n",
        presets.max_presets()
    );
    for (i, n) in [-155, -1, 0, 1, 10, 42, i32::MAX].into_iter().enumerate() {
        alias.set_max_presets(n);
        assert!(Rc::ptr_eq(alias.owner(), presets.owner()));
        assert!(Rc::ptr_eq(&list, &presets.list()));
        writeln!(test, "    device__DevicePresetsRef_set_max_presets(mut slot, {n}i32)").unwrap();
        writeln!(test, "    assert device__DevicePresetsRef_max_presets(slot) == {}", presets.max_presets()).unwrap();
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

fn grapple_loans(output: &Path) -> std::io::Result<String> {
    use pz_characters::{CharacterKind, GameCharacter};
    use pz_scripts::ScriptManager;

    fn option(text: Option<&str>) -> String {
        text.map_or_else(|| ".None".into(), |s| format!(".Some({s:?})"))
    }

    let modules = pz_fall_proof::workspace_modules(output)?;
    let view = pz_fall_proof::initial_value(&modules, "ba_pz_characters", "GameCharacterView");
    let scripts = ScriptManager::new();
    let target = GameCharacter::<u32>::new(&scripts, CharacterKind::Zombie);
    let mut tests = String::from("namespace ba_pz_characters\n");
    let api = "character__GameCharacter_I__";
    for (i, (active, text)) in [(false, None), (false, Some("ok")), (true, None), (true, Some("水è"))]
        .into_iter()
        .enumerate()
    {
        let player = GameCharacter::new(&scripts, CharacterKind::Player);
        if active {
            player.set_grappling_target(Some(&target), text);
        } else {
            player.reset_grapple_state_to_default(text);
        }
        let link = if active { ".Some(())" } else { ".None" };
        let shared = option(player.shared_grapple_type().as_deref());
        let result = option(player.grapple_result().as_deref());
        writeln!(tests, "test \"local grapple guard {i}\" {{
    let c = {view}
    c.kind = CharacterKind.Player
    c.grapple = .Some(GrappleStateView {{
        kind: .Player, do_grapple: false, picking_up: false, putting_down: false,
        continuing: {active}, being_grappled: false, grappling: {active},
        grappled_by: .None, target: {link}, shared_type: {shared}, anim_node: \"\",
        time: 0.0, fraction: 0.0, result: {result}, offset_forward: 0.0,
        offset_behaviour: \"NONE\", deferred_offset: (0.0f32, 0.0f32, 0.0f32)
    }})").unwrap();
        for (start, keep) in [(true, false), (false, true), (true, true), (false, false)] {
            player.set_do_grapple(start);
            player.set_do_continue_grapple(keep);
            assert_eq!(player.is_grappling_target(Some(&target)), active);
            writeln!(tests, "    {api}set_do_grapple<u32>(mut c.grapple, {start})").unwrap();
            writeln!(tests, "    {api}set_do_continue_grapple<u32>(mut c.grapple, {keep})").unwrap();
            for (name, expected) in [
                ("is_do_grapple", player.is_do_grapple()),
                ("is_do_hand_to_hand_attack", player.is_do_hand_to_hand_attack()),
                ("is_do_continue_grapple", player.is_do_continue_grapple()),
                ("is_putting_down_body", player.is_putting_down_body()),
                ("is_grappling", player.is_grappling()),
            ] {
                writeln!(tests, "    assert {api}{name}<u32>(c) == {expected}").unwrap();
            }
            writeln!(tests, "    assert match c.grapple {{ .Some(s) => s.target.is_some() == {active}, .None => false }}").unwrap();
        }
        tests.push_str("    let slot = c.grapple\n");
        for (name, value) in [("shared_grapple_type", player.shared_grapple_type()),
                              ("grapple_result", player.grapple_result())] {
            let check = match value {
                Some(s) => format!(".Some(t) => t == {s:?}, .None => false"),
                None => ".None => true, .Some(_) => false".into(),
            };
            writeln!(tests, "    assert match {api}{name}<u32>(slot) {{ {check} }}").unwrap();
        }
        writeln!(tests, "    assert {api}shared_grapple_anim_node<u32>(slot) == {:?}", player.shared_grapple_anim_node()).unwrap();
        writeln!(tests, "    assert {api}grapple_offset_behaviour<u32>(slot) == {:?}", player.grapple_offset_behaviour()).unwrap();
        tests.push_str("}\n");
    }
    Ok(tests)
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
    let color = ColorView {{ r: ColorChannelView {{ index: 0 }}, g: ColorChannelView {{ index: 1 }}, b: ColorChannelView {{ index: 2 }}, a: ColorChannelView {{ index: 3 }} }}
    let view = ChatBaseView {{ kind: .General, title_id: "", chat_type: .General, custom_tag: "", discord_color: color, settings: .None, chat_tab: .Some({present}), messages: .Some({count}u64) }}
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

fn script_scans() -> String {
    use pz_script_parser::{java::index_of, parse_tokens};
    let mut tests = String::from("namespace ba_pz_script_parser\n");
    let quote = |s: &str| format!("\"{}\"", s.escape_unicode());
    for (k, text) in [
        "",
        "e",
        "é中𐐀",
        "xabaaba",
        "}{}{{",
        "a\0b",
        "abc{}def",
        "☃éx𐐀a",
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(tests, "test \"byte offsets {k}\" {{").unwrap();
        for pat in ["x", "b", "}", "{", "é", "𐐀", "aba", "\0", "ba", "𐐀a"] {
            // Include offsets inside UTF-8 scalars as well as both out-of-range ends.
            for start in -1..=text.len() as i64 + 1 {
                writeln!(
                    tests,
                    "    assert index_of({}, {}, {start}) == {}",
                    quote(text),
                    quote(pat),
                    index_of(text, pat, start)
                )
                .unwrap();
            }
        }
        writeln!(tests, "}}").unwrap();
    }
    for (k, text) in [
        "",
        "  ",
        "a",
        "a { } ",
        "module Base { item A { x = 1, } }\nmodule B { }\n trailing",
        " é中 { a {}, } \0 x",
        "a } b",
        "\t{ }y {}\n",
        "abc { def",
        "}",
        "x𐐀 { z = é, } m { n { p { } } }",
    ]
    .into_iter()
    .enumerate()
    {
        let tokens = parse_tokens(text);
        writeln!(tests, "test \"tokens {k}\" {{").unwrap();
        writeln!(
            tests,
            "    let tokens: Vec<str> = parse_tokens({})",
            quote(text)
        )
        .unwrap();
        writeln!(tests, "    assert tokens.len() == {}u64", tokens.len()).unwrap();
        for (i, token) in tokens.iter().enumerate() {
            writeln!(tests, "    assert tokens[{i}] == {}", quote(token)).unwrap();
        }
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn inventory_strings() -> String {
    use pz_inventory::io::Reader;

    let mut tests = String::from("namespace ba_pz_inventory\n");
    let cases: &[&[u8]] = &[
        &[], &[0], &[0, 0], &[255, 255, 65], &[0, 1, 0, 66],
        &[0, 2, 0xc3, 0xa9, 65], &[0, 7, 0xf0, 0x90, 0x80, 0x80],
        &[0, 3, 0xe2, 0x82], &[0, 4, 0xed, 0xa0, 0x80, 65, 66],
    ];
    for (i, bytes) in cases.iter().enumerate() {
        let mut reader = Reader::new(bytes);
        let expected = match reader.string() {
            Ok(text) => format!(".Ok(s) => s == \"{}\"", text.escape_unicode()),
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        };
        writeln!(tests, "test \"inventory text {i}\" {{").unwrap();
        writeln!(tests, "    let input: Vec<u8> = {bytes:?}").unwrap();
        writeln!(tests, "    let reader = io__Reader__a__new(input[..])").unwrap();
        writeln!(tests, "    assert match (try io__Reader__a__string(mut reader)) {{ {expected}, _ => false }}").unwrap();
        writeln!(tests, "    assert reader.pos == {}", reader.pos).unwrap();
        writeln!(tests, "    assert io__Reader__a__remaining(reader) == {}", reader.remaining()).unwrap();
        tests.push_str("}\n");
    }
    tests
}

fn attachment_bones() -> String {
    use pz_scripts::objects::models::ModelAttachment;
    let mut attachment = ModelAttachment::new("hook").unwrap();
    let api = "objects__models__model_attachment__ModelAttachment";
    let mut tests = format!(
        "namespace ba_pz_scripts\ntest \"optional attachment text\" {{\n    match move (try {api}_new(\"hook\")) {{\n        .Err(_) => {{ assert false }},\n        .Ok(a) => {{\n"
    );
    for bone in ["", " head ", "  ", " é界 ", "\t", "right hand", ""] {
        attachment.set_bone(bone);
        writeln!(tests, "            {api}_set_bone(mut a, {bone:?})").unwrap();
        let expected = match attachment.bone() {
            Some(value) => format!("Option<str>.Some({value:?})"),
            None => "Option<str>.None".to_owned(),
        };
        writeln!(tests, "            assert {api}_bone(a) == {expected}").unwrap();
    }
    tests.push_str("        }\n    }\n}\n");
    tests
}

fn split_fields(namespace: &str, packet: bool) -> String {
    use pz_network::packets::connection::AccessDeniedPacket;
    let mut tests = format!("namespace {namespace}\ntest \"split fields\" {{\n");
    for (i, reason) in ["", "##", "bad", "é##界##", "##v1####v2", "#####", "é#界"].into_iter().enumerate() {
        let value = AccessDeniedPacket { reason: reason.into() };
        let (call, expected) = if packet {
            (format!("packets__connection__AccessDeniedPacket_parts(AccessDeniedPacket {{ reason: {reason:?} }})"), value.parts())
        } else {
            (format!("java_split({reason:?}, \"##\")"), pz_core::config::java_split(reason, "##"))
        };
        writeln!(tests, "    let fields{i} = {call}").unwrap();
        writeln!(tests, "    assert fields{i}.len() == {}u64", expected.len()).unwrap();
        for (j, field) in expected.iter().enumerate() {
            writeln!(tests, "    assert fields{i}[{j}] == {field:?}").unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn writer_forwarding() -> String {
    use pz_network::{buffer::NetWriter, raknet::Writer};
    use pz_network::packets::{NetPacket, connection::AccessDeniedPacket};
    let mut tests = String::from("namespace ba_pz_network\n");
    for (case, (flag, text, bits)) in [
        (false, "", 0u32),
        (true, "α界", 0x80000000),
        (false, "a🦀b", 0xffc12345),
        (true, "rust", u32::MAX),
    ].into_iter().enumerate() {
        writeln!(tests, "test \"writer forwarding {case}\" {{").unwrap();
        let mut writer = Writer::new();
        let mut net = NetWriter::new();
        writeln!(tests, "    let writer = raknet__codec__Writer_new()").unwrap();
        writeln!(tests, "    let net = buffer__NetWriter_new()").unwrap();
        // Compare both the snapshot returned to the caller and the mutated receiver.
        macro_rules! check {
            ($owner:ident, $ret:expr, $call:expr) => {{
                let bytes = $ret.buf.clone();
                let name = stringify!($owner);
                let len = bytes.len();
                writeln!(tests, "    {{
        let returned = {}
        let expected: [u8; {len}] = {bytes:?}
        assert returned.len() == 1u64
        assert returned[0].buf.len() == {len}u64
        assert {name}.buf.len() == {len}u64
        for i in 0u64..{len}u64 {{
            assert returned[0].buf[i] == expected[i]
            assert {name}.buf[i] == expected[i]
        }}
    }}", $call).unwrap();
            }};
        }
        check!(net, net.put_bool(flag), format!("buffer__NetWriter_put_bool(mut net, {flag})"));
        check!(net, net.put_utf(text), format!("buffer__NetWriter_put_utf(mut net, {text:?})"));
        AccessDeniedPacket { reason: text.into() }.write(&mut net);
        writeln!(tests, "    packets__connection__AccessDeniedPacket_write(AccessDeniedPacket {{ reason: {text:?} }}, mut net)
    let packet: [u8; {len}] = {bytes:?}
    assert net.buf.len() == {len}u64
    for j in 0u64..{len}u64 {{ assert net.buf[j] == packet[j] }}",
            len = net.buf.len(), bytes = net.buf).unwrap();
        let short = bits as u16;
        let triad = bits & 0xffffff;
        let long = (u64::from(bits) << 32) | u64::from(!bits);
        check!(writer, writer.bool(flag), format!("raknet__codec__Writer_bool(mut writer, {flag})"));
        check!(writer, writer.u16_be(short), format!("raknet__codec__Writer_u16_be(mut writer, {short}u16)"));
        check!(writer, writer.u16_le(short), format!("raknet__codec__Writer_u16_le(mut writer, {short}u16)"));
        check!(writer, writer.u24_le(triad), format!("raknet__codec__Writer_u24_le(mut writer, {triad}u32)"));
        check!(writer, writer.u32_be(bits), format!("raknet__codec__Writer_u32_be(mut writer, {bits}u32)"));
        check!(writer, writer.u64_be(long), format!("raknet__codec__Writer_u64_be(mut writer, {long}u64)"));
        check!(writer, writer.f32_be(f32::from_bits(bits)), format!("raknet__codec__Writer_f32_be(mut writer, f32.from_bits({bits}u32))"));
        check!(writer, writer.magic(), "raknet__codec__Writer_magic(mut writer)");
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn float_packets() -> String {
    use pz_network::buffer::{NetReader, NetWriter};
    let mut tests = String::from("namespace ba_pz_network\n");
    for (i, (a, b)) in [
        (0, 0),
        (0x80000000, 0x8000000000000000),
        (1, 1),
        (0x7f800000, 0xfff0000000000000),
        (0x7fc12345, 0xfff8123456789abc),
        (0xff800001, 0x7ff0000000000001),
        (0x41234567, 0xc00123456789abcd),
    ]
    .into_iter()
    .enumerate()
    {
        let mut writer = NetWriter::new();
        writer
            .put_float(f32::from_bits(a))
            .put_double(f64::from_bits(b));
        let mut reader = NetReader::new(&writer.buf);
        let x = reader.get_float().unwrap().to_bits();
        let y = reader.get_double().unwrap().to_bits();
        assert!(reader.get_float().is_err());
        writeln!(
            tests,
            "test \"network floats {i}\" {{
    let writer = buffer__NetWriter_new()
    buffer__NetWriter_put_float(mut writer, f32.from_bits({a}u32))
    buffer__NetWriter_put_double(mut writer, f64.from_bits({b}u64))
    let bytes: [u8; 12] = {:?}
    assert writer.buf.len() == 12u64
    for j in 0u64..12u64 {{ assert writer.buf[j] == bytes[j] }}
    let reader = buffer__NetReader__a__new(bytes[..])
    let x = buffer__NetReader__a__get_float(mut reader) catch {{ _ => {{ assert false; 0.0f32 }} }}
    let y = buffer__NetReader__a__get_double(mut reader) catch {{ _ => {{ assert false; 0.0f64 }} }}
    assert x.to_bits() == {x}u32
    assert y.to_bits() == {y}u64
    assert (try buffer__NetReader__a__get_float(mut reader)).ok().is_none()
    assert buffer__NetReader__a__remaining(reader) == {}u64
}}",
            writer.buf,
            reader.remaining()
        )
        .unwrap();
    }
    tests
}

// Fill unrelated fields of the generated inventory, UI and vehicle views with
// neutral values. Only the fields read by these methods come from the case.
fn view_record(types: &str, name: &str, inputs: &[(&str, String)]) -> String {
    qualified_record(types, "", name, inputs)
}

fn qualified_record(types: &str, namespace: &str, name: &str, inputs: &[(&str, String)]) -> String {
    let prefix = format!("pub struct {name} {{ ");
    let fields = types
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("missing view {name}"))
        .strip_suffix(" }")
        .unwrap();
    let mut result = format!("{namespace}{name} {{ ");
    // A field type can contain tuples and collections of tuples.
    let mut depth = 0;
    let fields = fields.split(|c| {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    });
    for (i, field) in fields.map(str::trim).filter(|field| !field.is_empty()).enumerate() {
        let (key, ty) = field.split_once(": ").unwrap();
        if i != 0 {
            result.push_str(", ");
        }
        let value = match inputs.iter().find(|(k, _)| *k == key) {
            Some((_, value)) => value.clone(),
            None => match ty {
                "bool" => "false".into(),
                "str" => "\"\"".into(),
                "f32" => "0.0f32".into(),
                "f64" => "0.0f64".into(),
                "i8" | "i16" | "i32" | "i64" | "u32" | "u64" => format!("0{ty}"),
                "Authorization" => ".Server".into(),
                "Transmission" => ".N".into(),
                "[f32; 8]" => format!("[{}]", ["0.0f32"; 8].join(", ")),
                "[Option<VehicleImpulse>; 4]" => "[.None, .None, .None, .None]".into(),
                "[WheelInfo; 4]" | "[Vector2; 4]" | "[TypeCounters; 7]" | "[FireSoundSlot; 20]" => {
                    let (item, count) = ty[1..ty.len() - 1].split_once("; ").unwrap();
                    let value = qualified_record(types, namespace, item, &[]);
                    format!("[{}]", vec![value; count.parse().unwrap()].join(", "))
                }
                "[f32; 4]" => "[0.0f32, 0.0f32, 0.0f32, 0.0f32]".into(),
                "[bool; 4]" => "[false, false, false, false]".into(),
                "(i32, i32, i32)" => "(0, 0, 0)".into(),
                "[i32; 4]" => "[0, 0, 0, 0]".into(),
                "ba_pz_entity.RuntimeComponentsView" => format!("{ty} {{ entries: 0u64 }}"),
                _ if ty.starts_with("Map<") => "Map.new()".into(),
                _ if ty.starts_with("Set<") => "Set.new()".into(),
                _ if ty.starts_with("Option<") => ".None".into(),
                _ if ty.starts_with("Vec<") => "[]".into(),
                _ => qualified_record(types, namespace, ty, &[]),
            },
        };
        write!(result, "{key}: {value}").unwrap();
    }
    result.push_str(" }");
    result
}

fn inventory(types: &str) -> String {
    use pz_inventory::{InventoryItem, ItemClass, ItemKind, ItemTemplate, api::Offline};
    let mut tests = String::from("namespace ba_pz_inventory\n");
    let classes = [
        ItemClass::Normal,
        ItemClass::Drainable,
        ItemClass::WeaponPart,
        ItemClass::Normal,
        ItemClass::Drainable,
        ItemClass::WeaponPart,
        ItemClass::Clothing,
        ItemClass::AlarmClockClothing,
        ItemClass::Weapon,
    ];
    for (i, bits) in [0u32, 0x80000000, 1, 0x3f000000, 0x7f800000, 0x7fc01234, 7, 9, 11]
        .into_iter()
        .enumerate()
    {
        let mut t = ItemTemplate::new(classes[i % classes.len()], "Mód", "Boot");
        t.alcoholic = i & 1 != 0;
        t.is_aimed_firearm = i & 2 != 0;
        t.ranged = i & 4 != 0;
        t.disappear_on_use = i % 3 == 0;
        t.equipped_no_sprint = i % 3 == 1;
        t.protect_from_rain_when_equipped = i % 3 == 2;
        t.two_hand_weapon = i < 3;
        t.insulation = f32::from_bits(bits);
        t.windresist = -(i as f32);
        t.waterresist = i as f32 * 0.25;
        t.weight_wet = 1.25;
        t.use_delta = 0.75;
        t.body_location = t.alcoholic.then(|| "Foot".into());
        t.on_break = t.ranged.then(|| "hook".into());
        let text = |s: &Option<String>| {
            s.as_ref()
                .map_or(".None".into(), |v| format!(".Some({v:?})"))
        };
        let float = |f: f32| format!("f32.from_bits({}u32)", f.to_bits());
        let template = view_record(
            types,
            "ItemTemplateView",
            &[
                ("class", format!(".{:?}", t.class)),
                ("module", format!("{:?}", t.module)),
                ("alcoholic", t.alcoholic.to_string()),
                ("is_aimed_firearm", t.is_aimed_firearm.to_string()),
                ("ranged", t.ranged.to_string()),
                ("disappear_on_use", t.disappear_on_use.to_string()),
                ("equipped_no_sprint", t.equipped_no_sprint.to_string()),
                (
                    "protect_from_rain_when_equipped",
                    t.protect_from_rain_when_equipped.to_string(),
                ),
                ("two_hand_weapon", t.two_hand_weapon.to_string()),
                ("insulation", float(t.insulation)),
                ("windresist", float(t.windresist)),
                ("waterresist", float(t.waterresist)),
                ("weight_wet", float(t.weight_wet)),
                ("use_delta", float(t.use_delta)),
                ("body_location", text(&t.body_location)),
                ("on_break", text(&t.on_break)),
            ],
        );
        let shared = Rc::new(t);
        let mut item = InventoryItem::create(shared.clone(), 0);
        let tag = match &item.kind {
            ItemKind::Plain => 0,
            ItemKind::Clothing(_) => 2,
            ItemKind::AlarmClockClothing(..) => 3,
            ItemKind::Weapon(_) => 4,
            _ => panic!("unexpected inventory variant"),
        };
        let view = view_record(
            types,
            "InventoryItemView",
            &[
                ("template", template),
                ("kind", format!("{tag}u64")),
                ("type_", format!("{:?}", item.type_)),
            ],
        );
        writeln!(
            tests,
            "test \"shared template {i}\" {{\n    let item = {view}"
        )
        .unwrap();
        for (method, expected) in [
            ("is_alcoholic", item.is_alcoholic()),
            ("is_aimed_firearm", item.is_aimed_firearm()),
            ("is_ranged", item.is_ranged()),
            ("is_disappear_on_use", item.is_disappear_on_use()),
            ("is_keep_on_deplete", item.is_keep_on_deplete()),
            ("is_equipped_no_sprint", item.is_equipped_no_sprint()),
            (
                "is_protect_from_rain_while_equipped",
                item.is_protect_from_rain_while_equipped(),
            ),
            ("is_two_hand_weapon", item.is_two_hand_weapon()),
        ] {
            writeln!(
                tests,
                "    assert item__InventoryItem_{method}(item) == {expected}"
            )
            .unwrap();
        }
        for (method, expected) in [
            ("is_clothing", pz_characters::character::items::is_clothing(&item)),
            ("is_hand_weapon", pz_characters::character::items::is_hand_weapon(&item)),
        ] {
            writeln!(tests, "    assert ba_pz_characters.{method}(item) == {expected}").unwrap();
        }
        for (method, expected) in [
            ("item__InventoryItem_get_water_resistance", item.get_water_resistance()),
            ("item__InventoryItem_get_use_delta", item.get_use_delta()),
            ("item__InventoryItem_get_insulation", item.get_insulation()),
            (
                "item__InventoryItem_get_windresistance",
                item.get_windresistance(),
            ),
            ("item__InventoryItem_get_weight_wet", item.get_weight_wet()),
            (
                "item__InventoryItem_instance_use_delta",
                item.instance_use_delta(),
            ),
            (
                "ba_pz_characters.water_resistance",
                pz_characters::character::items::water_resistance(&item),
            ),
        ] {
            writeln!(
                tests,
                "    assert {method}(item).to_bits() == {}u32",
                expected.to_bits()
            )
            .unwrap();
        }
        writeln!(
            tests,
            "    assert item__InventoryItem_get_full_type(item) == {:?}",
            item.get_full_type()
        )
        .unwrap();
        for key in ["FOOT", "Hand"] {
            writeln!(
                tests,
                "    assert item__InventoryItem_is_body_location(item, {key:?}) == {}",
                item.is_body_location(key)
            )
            .unwrap();
        }
        for broken in [true, false] {
            let result = item.set_broken(broken, &Offline);
            writeln!(tests, "    let calls{broken} = item__InventoryItem_set_broken(mut item, {broken}, .AsOffline(Offline {{ }})).on_break_calls").unwrap();
            writeln!(tests, "    assert item.broken == {}", item.broken).unwrap();
            writeln!(
                tests,
                "    assert calls{broken}.len() == {}u64",
                result.on_break_calls.len()
            )
            .unwrap();
            if let Some(call) = result.on_break_calls.first() {
                writeln!(tests, "    assert calls{broken}[0u64] == {call:?}").unwrap();
            }
        }
        tests.push_str("}\n");
    }
    food_snapshots(types, &mut tests);
    tests
}

fn food_snapshots(types: &str, tests: &mut String) {
    use pz_inventory::{InventoryItem, ItemClass, ItemKind, ItemTemplate};
    let float = |f: f32| format!("f32.from_bits({}u32)", f.to_bits());
    for (i, age) in [-0.0, 0.0, 2.0, 3.0, 5.0, 12.0, f32::from_bits(0x7fc01234)]
        .into_iter()
        .enumerate()
    {
        let class = if i == 0 {
            ItemClass::Normal
        } else {
            ItemClass::Food
        };
        let mut template = ItemTemplate::new(class, "Mód", "Apple");
        template.reduce_infection_power = 2.25;
        template.fatigue_change = 12.0;
        template.stress_change = -17.0;
        let template_view = view_record(
            types,
            "ItemTemplateView",
            &[
                ("class", format!(".{class:?}")),
                (
                    "reduce_infection_power",
                    float(template.reduce_infection_power),
                ),
                ("fatigue_change", float(template.fatigue_change)),
                ("stress_change", float(template.stress_change)),
            ],
        );
        let mut item = InventoryItem::create(Rc::new(template), 0);
        let (tag, snapshot) = match &mut item.kind {
            ItemKind::Plain => (0, ".None".into()),
            ItemKind::Food(f) => {
                f.age = age;
                f.off_age = 3;
                f.off_age_max = 5;
                f.calories = -0.0;
                f.proteins = 21.5;
                f.lipids = 0.125;
                f.carbohydrates = 17.0;
                f.hung_change = -0.24;
                f.base_hunger = -0.42;
                f.end_change = 0.5;
                f.thirst_change = -0.03;
                f.fatigue_change = 1.75;
                f.stress_change = -2.0;
                f.pain_reduction = 0.5;
                f.flu_reduction = -8;
                f.food_sickness_change = 13;
                f.poison_power = 40;
                f.cooked = i == 2;
                f.burnt = i == 5;
                f.fertilized = i == 6;
                f.tainted = i % 2 == 0;
                f.dangerous_uncooked = i == 1;
                let data = view_record(
                    types,
                    "FoodData",
                    &[
                        ("age", float(f.age)),
                        ("off_age", f.off_age.to_string()),
                        ("off_age_max", f.off_age_max.to_string()),
                        ("calories", float(f.calories)),
                        ("proteins", float(f.proteins)),
                        ("lipids", float(f.lipids)),
                        ("carbohydrates", float(f.carbohydrates)),
                        ("hung_change", float(f.hung_change)),
                        ("base_hunger", float(f.base_hunger)),
                        ("end_change", float(f.end_change)),
                        ("thirst_change", float(f.thirst_change)),
                        ("fatigue_change", float(f.fatigue_change)),
                        ("stress_change", float(f.stress_change)),
                        ("pain_reduction", float(f.pain_reduction)),
                        ("flu_reduction", f.flu_reduction.to_string()),
                        ("food_sickness_change", f.food_sickness_change.to_string()),
                        ("poison_power", f.poison_power.to_string()),
                        ("cooked", f.cooked.to_string()),
                        ("burnt", f.burnt.to_string()),
                        ("fertilized", f.fertilized.to_string()),
                        ("tainted", f.tainted.to_string()),
                        ("dangerous_uncooked", f.dangerous_uncooked.to_string()),
                    ],
                );
                (1, format!(".Some({data})"))
            }
            _ => unreachable!(),
        };
        let view = view_record(
            types,
            "InventoryItemView",
            &[
                ("template", template_view),
                ("kind", format!("{tag}u64")),
                ("uses", item.uses.to_string()),
                ("baVariant_69_Food", snapshot),
            ],
        );
        writeln!(tests, "test \"food state {i}\" {{\n    let item = {view}").unwrap();
        macro_rules! check {
            ($($getter:ident),*) => {$(
                writeln!(tests, "    assert item__InventoryItem_{}(item) == {}",
                    stringify!($getter), item.$getter()).unwrap();
            )*};
        }
        check!(
            is_cooked,
            is_tainted,
            is_burnt,
            is_b_dangerous_uncooked,
            get_current_uses,
            get_max_uses,
            get_poison_power,
            get_off_age,
            get_off_age_max,
            get_food_sickness_change,
            get_flu_reduction
        );
        macro_rules! check_bits {
            ($($getter:ident),*) => {$(
                writeln!(tests, "    assert item__InventoryItem_{}(item).to_bits() == {}u32",
                    stringify!($getter), item.$getter().to_bits()).unwrap();
            )*};
        }
        check_bits!(
            get_age,
            get_fatigue_change,
            get_stress_change,
            get_thirst_change,
            get_endurance_change,
            get_hung_change,
            get_base_hunger,
            get_hunger_change,
            get_calories,
            get_proteins,
            get_lipids,
            get_carbohydrates,
            get_pain_reduction,
            get_reduce_infection_power
        );
        writeln!(tests, "}}").unwrap();
    }
}


fn sprite_model() -> String {
    use pz_scripts::ScriptObject;
    use pz_scripts::objects::entity::{ComponentScript, components::combat::DurabilityScript};
    use pz_scripts::objects::models::SpriteModel;
    let mut source = SpriteModel::new();
    source.scale = 1.5;
    source.translate.x = -0.0;
    source.rotate.z = -2.0;
    source.animation_time = 4.0;
    source.texture_name = Some("snow".into());
    source.runtime_string = Some("source".into());
    source.base.enabled = false;
    let mut owner = SpriteModel::new();
    owner.runtime_string = Some("owner".into());
    let mut tests = String::from(
        r#"namespace ba_pz_scripts

test "sprite setter preserves receiver state" {
    let base = BaseScriptObjectView { loaded_script_bodies: [], script_object_type: .SpriteModel, script_object_name: .None, script_version: -1, enabled: true, debug_only: false }
    let zero = Vector3 { x: 0.0f32, y: 0.0f32, z: 0.0f32 }
    let owner = SpriteModelView { base: base, model_script_name: .None, texture_name: .None, translate: zero, rotate: zero, scale: 1.0f32, animation_name: .None, animation_time: -1.0f32, runtime_string: .Some("owner") }
    let source = owner.clone()
    source.base.enabled = false
    source.scale = 1.5f32
    source.translate.x = f32.from_bits(2147483648u32)
    source.rotate.z = -2.0f32
    source.animation_time = 4.0f32
    source.texture_name = .Some("snow")
    source.runtime_string = .Some("source")
    let returned = objects__models__sprite_model__SpriteModel_set(mut owner, source)
    assert returned.len() == 1
"#,
    );
    fn check(tests: &mut String, name: &str, model: &SpriteModel) {
        writeln!(tests, "    assert {name}.base.enabled == {}", model.base.enabled).unwrap();
        for (field, value) in [
            ("translate.x", model.translate.x),
            ("rotate.z", model.rotate.z),
            ("scale", model.scale),
            ("animation_time", model.animation_time),
        ] {
            writeln!(tests, "    assert {name}.{field}.to_bits() == {}u32", value.to_bits()).unwrap();
        }
        for (field, value) in [
            ("runtime_string", model.runtime_string.as_deref()),
            ("texture_name", model.texture_name.as_deref()),
        ] {
            writeln!(
                tests,
                "    assert (match {name}.{field} {{ .Some(s) => s == {:?}, .None => false }})",
                value.unwrap()
            )
            .unwrap();
        }
    }
    check(&mut tests, "returned[0]", owner.set(&source));
    check(&mut tests, "owner", &owner);
    check(&mut tests, "source", &source);
    let mut durability = DurabilityScript::new();
    tests.push_str(
        r#"    let component_base = BaseScriptObjectView { loaded_script_bodies: [], script_object_type: .EntityComponent, script_object_name: .Some("Durability"), script_version: -1, enabled: true, debug_only: false }
    let component = ComponentBaseView { base: component_base, type_: .Durability, parent_name: .None }
    let durability = DurabilityScriptView { component: component, max_hit_points: 0.0f32, current_hit_points: 0.0f32, material: .None }
"#,
    );
    for (i, enabled) in [true, false, true].into_iter().enumerate() {
        owner.base_mut().enabled = enabled;
        durability.component_mut().base.enabled = !enabled;
        writeln!(
            tests,
            r#"    let b{i} = objects__models__sprite_model__SpriteModel_base_mut(mut owner)
    let c{i} = objects__entity__components__combat__durability_script__DurabilityScript_component_mut(mut durability)
    assert b{i}.len() == 1 && c{i}.len() == 1
    b{i}[0].enabled = {enabled}
    c{i}[0].base.enabled = {}
    owner.base = b{i}[0].clone()
    durability.component = c{i}[0].clone()
    assert objects__models__sprite_model__SpriteModel_base(owner).enabled == {}
    assert objects__entity__components__combat__durability_script__DurabilityScript_component(durability).base.enabled == {}"#,
            !enabled,
            owner.base().enabled,
            durability.component().base.enabled,
        )
        .unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn config_service(defs: &str) -> &str {
    defs.lines()
        .filter_map(|line| line.strip_prefix("pub service "))
        .find(|name| name.starts_with("BaThreadCallback"))
        .unwrap().split_whitespace().next().unwrap()
}

fn config_log(defs: &str) -> String {
    use pz_core::config::{ConfigOption, set_log_hook};
    use std::cell::RefCell;

    let service = config_service(defs);
    let mut tests = String::from("namespace ba_pz_core\n");
    for enabled in [false, true] {
        let messages = Rc::new(RefCell::new(Vec::<String>::new()));
        if enabled {
            let log = messages.clone();
            set_log_hook(Some(Box::new(move |msg| log.borrow_mut().push(msg.to_owned()))));
        }
        let mut option = ConfigOption::integer("界", -3, 7, 0);
        let mut body = String::from("        let opt = config__ConfigOption_integer(\"界\", -3, 7, 0)\n");
        for value in [0, -3, -4, 7, 8, 5, 5] {
            option.set_int(value);
            writeln!(body, "        config__ConfigOption_set_int(mut opt, {value})").unwrap();
            writeln!(body, "        assert config__ConfigOption_get_int(opt) == {}", option.get_int()).unwrap();
        }
        set_log_hook(None);
        let messages = messages.borrow();
        let step = if enabled { 3 } else { 2 };
        let mut checks = String::new();
        for (index, text) in messages.iter().enumerate() {
            writeln!(checks, "        if n == {} {{ assert message == {text:?} }}", index * step + 1).unwrap();
        }
        writeln!(tests, r#"
service Count{enabled} {{ fn total() -> u64; }}
layer Log{enabled}: {service}, Count{enabled} {{
    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn borrow() -> bool {{
        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert n % {step} == 0
        {enabled}
    }}
    fn invoke(message: str) {{
        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert {enabled} && n % {step} == 1
{checks}    }}
    fn release() {{
        let n = seen.fetch_add(1u64, std.sync.Ordering.AcqRel)
        assert n % {step} == {}
    }}
    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}
}}
test "configuration change with hook {enabled}" {{
    provide {{ Log{enabled} }} {{
{body}        assert Count{enabled}.total() == {}
    }}
}}"#, step - 1, 4 + messages.len()).unwrap();
    }
    tests
}

fn alarm_updates() -> String {
    use pz_inventory::{alarm::AlarmTime, item::AlarmData};

    let mut tests = String::from("namespace ba_pz_inventory\n");
    for (server, client, has_square) in [
        (false, false, true),
        (true, false, true),
        (false, true, true),
        (true, false, false),
    ] {
        let mut alarm = AlarmData {
            alarm_hour: 7, alarm_minutes: 20, alarm_set: true, ..AlarmData::default()
        };
        writeln!(tests, "test \"alarm server {server} client {client} square {has_square}\" {{").unwrap();
        tests.push_str("    let a = AlarmData { alarm_hour: 7, alarm_minutes: 20, alarm_set: true, ring_since: -1.0, force_dont_ring: -1 }\n");
        for (i, (minutes, age)) in [(29, 2.0), (20, 2.0), (20, 2.5), (20, 2.501), (21, 3.0)]
            .into_iter().enumerate()
        {
            let now = AlarmTime {
                hour: 7, minutes, world_age_hours: age, multiplayer: server || client, server, client,
            };
            let effects = alarm.update(&now, has_square);
            writeln!(tests, "    let e{i} = item__AlarmData_update(mut a, AlarmTime {{ hour: 7, minutes: {minutes}, world_age_hours: f64.from_bits({}u64), multiplayer: {}, server: {server}, client: {client} }}, {has_square})", age.to_bits(), now.multiplayer).unwrap();
            for (field, flag) in [
                ("started_ringing", effects.started_ringing),
                ("stopped_ringing", effects.stopped_ringing),
                ("item_sound", effects.item_sound),
                ("world_sound", effects.world_sound),
                ("sync", effects.sync),
                ("add_to_process_items", effects.add_to_process_items),
                ("remove_from_process_items", effects.remove_from_process_items),
            ] {
                writeln!(tests, "    assert e{i}.{field} == {flag}").unwrap();
            }
            writeln!(tests, "    assert a.ring_since.to_bits() == {}u64", alarm.ring_since.to_bits()).unwrap();
            writeln!(tests, "    assert a.force_dont_ring == {}", alarm.force_dont_ring).unwrap();
            writeln!(tests, "    assert a.alarm_set == {}", alarm.alarm_set).unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn mover_requests() -> String {
    use pz_pathfind::mover::{MoverClass, MoverId, MoverSnapshot};
    use pz_pathfind::service::{FinderId, PathfindService};
    let mut service = PathfindService::new(0, 0, 1, 1, false);
    // Only request_map is read. Populate the rest of the public view with empty state.
    let mut tests = String::from(r#"namespace ba_pz_pathfind

fn empty_mover() -> PmMover {
    PmMover {
        kind: .Player, is_npc: false, can_crawl: false, crawling: false,
        ignore_crawl_cost: false, can_thump: false, can_climb_fences: false,
        can_climb_tall_fences: false, has_target: false, can_bend: false,
        avoid_farming_plants: false, min_level: 0, max_level: 63,
        allowed_chunk_levels: [], allowed_level_transitions: []
    }
}

fn empty_adjustment() -> AdjustVisibilityGraphData {
    AdjustVisibilityGraphData {
        adjust: AdjustStartEndNodeData {
            graph: .None, obstacle: .None, node: .None, new_edge: .None, is_node_new: false
        },
        adjusted: false, graph: .None, vg_node: .None
    }
}

test "request map membership after replacement and cancellation" {
    let host = PathfindServiceView {
        world: WorldView {
            is_server: false, min_x: 0, min_y: 0, width: 1, height: 1,
            cells: [], chunks: Pool<Chunk> { items: [], free: [] },
            squares: Pool<Square> { items: [], free: [] }, rebuild: false, modification_count: 0,
            vis: VisState {
                nodes: Pool<Node_2> { items: [], free: [] },
                connections: Pool<Connection> { items: [], free: [] },
                edges: Pool<Edge_2> { items: [], free: [] },
                edge_rings: Pool<EdgeRing> { items: [], free: [] },
                obstacles: Pool<Obstacle_2> { items: [], free: [] },
                graphs_pool: Pool<VisibilityGraph> { items: [], free: [] },
                vehicles_pool: Pool<Vehicle> { items: [], free: [] },
                clusters_pool: Pool<VehicleCluster> { items: [], free: [] },
                vehicle_map: [], vehicles: [], clusters: [], graphs: [],
                clip: Clip { inner: ba_pz_clipper6.pz__PZClipper_new() }
            },
            square_to_node: [], vga: VgAStarView { nodes: [], square_map: Map.new(), goal: 0 },
            request_mover: empty_mover(), flood_mover: empty_mover(),
            hl: HighLevelStateView {
                regions: Pool<HlChunkRegion> { items: [], free: [] },
                transitions: Pool<HlLevelTransition> { items: [], free: [] },
                nodes: [], unloaded_node: .None, goal: 0, goal_in_unloaded_area: false,
                adjust_start: empty_adjustment(), adjust_goal: empty_adjustment(), visibility_graphs: []
            },
            lcc: LineClearCollide { pts: [] }
        },
        request_map: Map.new(), live: Map.new(), next_request: 0, vehicle_state: Map.new(), path_buffer: []
    }
"#);
    let ids = [0, 7, u64::MAX];
    for (step, (id, add)) in [(0, false), (7, true), (u64::MAX, true), (7, true),
                              (0, true), (7, false), (0, false), (u64::MAX, false)]
        .into_iter().enumerate()
    {
        if add {
            let mover = MoverSnapshot {
                id: MoverId(id), class: MoverClass::Player, is_npc: false, can_crawl: false,
                crawling: false, ignore_crawl_cost: false, can_thump: false, can_climb_fences: false,
                can_climb_tall_fences: false, avoid_farming_plants: false, has_target: false,
                can_bend: false, queue: 1,
            };
            service.add_request(FinderId(0), mover, (0., 0., 0.), (1., 1., 0.), &[]);
        } else {
            service.cancel_request(MoverId(id));
        }
        let expected = service.movers_with_requests();
        writeln!(tests, "    host.request_map = Map.new()").unwrap();
        for key in ids {
            if let Some(request) = service.request_for(MoverId(key)) {
                writeln!(tests, "    let old{step}_{key} = host.request_map.insert(MoverId {{ field0: {key}u64 }}, RequestId {{ field0: {}u64 }})", request.0).unwrap();
            }
        }
        writeln!(tests, "    let active{step} = service__PathfindService_movers_with_requests(host)").unwrap();
        writeln!(tests, "    assert active{step}.len() == {}u64", expected.len()).unwrap();
        for key in ids {
            writeln!(tests, "    assert active{step}.contains(MoverId {{ field0: {key}u64 }}) == {}", expected.contains(&MoverId(key))).unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn account_timestamps() -> String {
    use pz_network::{LocalDateTime, server::Account};

    let mut tests = String::from("namespace ba_pz_network\ntest \"account login timestamps\" {\n");
    tests.push_str("    let account = Account { id: 0, user_name: .None, pwd: .None, auth_type: 1, use_steam_relay: false, save_pwd: true, player_first_and_last_name: .None, icon: .None, time_played: 0, last_logon: .None }\n");
    let mut account = Account { last_logon: None, ..Account::default() };
    assert_eq!(account.last_logon_string(), None);
    tests.push_str("    assert server__Account_last_logon_string(account) == Option<str>.None\n");
    for (i, (year, month, day, hour, minute, second)) in [
        (1, 1, 1, 0, 0, 0),
        (42, 3, 4, 5, 6, 7),
        (2000, 2, 29, 12, 30, 0),
        (9999, 12, 31, 23, 59, 59),
    ].into_iter().enumerate() {
        let stamp = format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}");
        let t = LocalDateTime::parse_db(&stamp).unwrap();
        account.last_logon = Some(t);
        writeln!(tests, "    let date{i} = Ext_jiff__civil__Date {{ inner: Ext_jiff__jiff_core__civil__Date {{ year: {year}, month: {month}, day: {day} }} }}").unwrap();
        writeln!(tests, "    let time{i} = Ext_jiff__civil__Time {{ inner: Ext_jiff__jiff_core__civil__Time {{ hour: {hour}, minute: {minute}, second: {second}, subsec_nanosecond: 0 }} }}").unwrap();
        writeln!(tests, "    let t{i} = LocalDateTime {{ field0: Ext_jiff__civil__DateTime {{ date: date{i}, time: time{i} }} }}").unwrap();
        writeln!(tests, "    assert datetime__LocalDateTime_format_db(t{i}) == {:?}", t.format_db()).unwrap();
        writeln!(tests, "    assert datetime__LocalDateTime_to_java_string(t{i}) == {:?}", t.to_java_string()).unwrap();
        writeln!(tests, "    account.last_logon = Option<LocalDateTime>.Some(t{i})").unwrap();
        writeln!(tests, "    assert server__Account_last_logon_string(account) == Option<str>.Some({:?})", account.last_logon_string().unwrap()).unwrap();
    }
    for nanos in [1, 1_000, 340_000_000, 999_999_999] {
        let timestamp = format!("2026-10-25T08:01:00.{nanos:09}");
        let t = LocalDateTime(timestamp.parse().unwrap());
        writeln!(tests, "    let fractional{nanos} = Ext_jiff__civil__Time {{ inner: Ext_jiff__jiff_core__civil__Time {{ hour: 8, minute: 1, second: 0, subsec_nanosecond: {nanos} }} }}").unwrap();
        writeln!(tests, "    let d{nanos} = Ext_jiff__civil__Date {{ inner: Ext_jiff__jiff_core__civil__Date {{ year: 2026, month: 10, day: 25 }} }}").unwrap();
        writeln!(tests, "    assert datetime__LocalDateTime_to_java_string(LocalDateTime {{ field0: Ext_jiff__civil__DateTime {{ date: d{nanos}, time: fractional{nanos} }} }}) == {:?}", t.to_java_string()).unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn log_timestamps() -> String {
    use pz_core::debug::LocalTime;

    let mut tests = String::from("namespace ba_pz_core\ntest \"log date and time padding\" {\n");
    for (index, year) in [i64::MIN, -12034, -42, -1, 0, 7, 2026, 12345, i64::MAX]
        .into_iter()
        .enumerate()
    {
        let t = LocalTime { year, month: 2, day: 3, hour: 4, minute: 5, second: 6, milli: 7 };
        let literal = if year == i64::MIN {
            "(-9223372036854775807i64 - 1i64)".to_owned()
        } else {
            format!("{year}i64")
        };
        writeln!(tests, "    let t{index} = LocalTime {{ year: {literal}, month: 2, day: 3, hour: 4, minute: 5, second: 6, milli: 7 }}").unwrap();
        writeln!(tests, "    assert debug__LocalTime_date_time_stamp(t{index}) == {:?}", t.date_time_stamp()).unwrap();
        writeln!(tests, "    assert debug__LocalTime_zlogger_stamp(t{index}) == {:?}", t.zlogger_stamp()).unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn debug_definitions() -> String {
    use pz_core::debug::{DebugOptionDef, DebugOptions};
    let mut options = DebugOptions::default();
    let mut tests = String::from(r#"namespace ba_pz_core
test "replace debug definitions in input order" {
    let options = DebugOptions { options: [], cache_dir: .None, core_debug: false }
"#);
    for entries in [
        &[("é", true, false), ("extra", false, true), ("é", false, false)][..],
        &[("new", true, true)],
        &[],
    ] {
        let mut definitions = Vec::new();
        tests.push_str("    debug__DebugOptions_set_definitions(mut options, move [");
        for &(name, default_value, debug_only) in entries {
            if !definitions.is_empty() {
                tests.push_str(", ");
            }
            write!(tests, "DebugOptionDef {{ name: {name:?}, default_value: {default_value}, debug_only: {debug_only} }}").unwrap();
            definitions.push(DebugOptionDef { name: name.into(), default_value, debug_only });
        }
        tests.push_str("])\n");
        options.set_definitions(definitions);
        writeln!(tests, "    assert options.options.len() == {}", options.options.len()).unwrap();
        for (i, (def, option)) in options.options.iter().enumerate() {
            writeln!(tests, "    assert options.options[{i}].0.name == {:?}", def.name).unwrap();
            writeln!(tests, "    assert options.options[{i}].0.debug_only == {}", def.debug_only).unwrap();
            writeln!(tests, "    assert options.options[{i}].1.name == {:?}", option.name()).unwrap();
            writeln!(tests, "    assert config__ConfigOption_get_value_as_string(options.options[{i}].1) == {:?}", option.get_value_as_string()).unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn perk_names() -> String {
    use pz_characters::skills::PerkFactory;
    let mut factory = PerkFactory::default();
    let perk = factory.new_perk("Test").unwrap();
    let alias = perk.clone();
    let mut tests = String::from("namespace ba_pz_characters\ntest \"perk name snapshots after alias writes\" {\n");
    for (i, name) in ["Test", "", "Pêche", "水"].into_iter().enumerate() {
        alias.borrow_mut().name = name.into();
        let state = perk.try_borrow().unwrap();
        let expected = PerkFactory::perk_name(&perk);
        writeln!(tests, "    let p{i}: Option<PerkView> = .Some(PerkView {{ id: {:?}, index: {}, custom: {}, translation: {:?}, name: {:?}, passiv: {}, xp: {:?}, parent: .None }})",
            state.id(), state.index(), state.is_custom(), state.translation, state.name, state.passiv, state.xp).unwrap();
        writeln!(tests, "    assert skills__PerkFactory_perk_name(p{i}) == {expected:?}").unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn spawn_buildings() -> String {
    use pz_world::{defs::BuildingIdx, spawn_points::{SpawnPoint, SpawnPoints}};
    let mut state = SpawnPoints::new();
    let mut tests = String::from(r#"namespace ba_pz_world
test "spawn building membership before and after clear" {
    let state = SpawnPoints { points: [], spawn_buildings: Set.new(), spawn_building_ids: Set.new() }
"#);
    for index in [0, 7, 7, u32::MAX] {
        state.spawn_buildings.insert(BuildingIdx(index));
        writeln!(tests, "    state.spawn_buildings.insert(BuildingIdx {{ field0: {index}u32 }})").unwrap();
    }
    state.spawn_building_ids.insert(42);
    tests.push_str("    state.spawn_building_ids.insert(42i64)\n");
    for round in 0..3 {
        if round == 1 {
            state.clear();
            tests.push_str("    spawn_points__SpawnPoints_clear(mut state)\n");
        } else {
            for _ in 0..2 {
                state.add_point(SpawnPoint::new(-5, 8, 1));
                tests.push_str("    spawn_points__SpawnPoints_add_point(mut state, SpawnPoint { x: -5, y: 8, z: 1 })\n");
            }
        }
        writeln!(tests, "    assert state.points.len() == {}u64", state.points.len()).unwrap();
        writeln!(tests, "    assert state.spawn_buildings.len() == {}u64", state.spawn_buildings.len()).unwrap();
        writeln!(tests, "    assert spawn_points__SpawnPoints_is_spawn_building_id(state, 42) == {}", state.is_spawn_building_id(42)).unwrap();
        for index in [0, 1, 7, u32::MAX] {
            writeln!(tests, "    assert spawn_points__SpawnPoints_is_spawn_building(state, BuildingIdx {{ field0: {index}u32 }}) == {}", state.is_spawn_building(BuildingIdx(index))).unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn grid_buildings() -> String {
    use pz_iso_render::{
        cutaways::{BuildingDef, CutawayWorld, GridWorld, OcclusionData},
        weather::SurfaceWorld,
        world::{BuildingId, RenderSquare},
    };
    let mut grid = GridWorld::default();
    let mut tests = String::from(r#"namespace ba_pz_iso_render
test "grid lookup distinguishes missing and replaced buildings" {
    let grid = GridWorld { squares: Map.new(), buildings: Map.new(), chunks: [], levels: Map.new(), blood: Map.new() }
"#);
    for (id, x) in [(7, -1), (u32::MAX, 3), (7, 9)] {
        let b = BuildingDef { x, y: 1, x2: x + 4, y2: 5, entirely_empty_outside: x < 0 };
        writeln!(tests, "    grid.buildings.insert(BuildingId {{ field0: {id}u32 }}, BuildingDef {{ x: {x}, y: 1, x2: {}, y2: 5, entirely_empty_outside: {} }})", b.x2, b.entirely_empty_outside).unwrap();
        grid.buildings.insert(BuildingId(id), b);
        for query in [0, 7, u32::MAX] {
            let call = format!("cutaways__GridWorld_building(grid, BuildingId {{ field0: {query}u32 }})");
            if let Some(found) = grid.building(BuildingId(query)) {
                writeln!(tests, "    assert match {call} {{ .Some(v) => v.x == {} && v.x2 == {} && v.entirely_empty_outside == {}, .None => false }}", found.x, found.x2, found.entirely_empty_outside).unwrap();
            } else {
                writeln!(tests, "    assert {call} is .None").unwrap();
            }
        }
    }
    for (i, (x, y, id)) in [(0, 0, 7), (0, 1, 8), (1, 0, 9), (0, 0, 8)].into_iter().enumerate() {
        let mut square = RenderSquare::new(x, y, 0);
        square.cut.building = Some(BuildingId(id));
        grid.insert(square);
        writeln!(tests, "    let sq{i} = world__RenderSquare_new({x}, {y}, 0)").unwrap();
        writeln!(tests, "    sq{i}.cut.building = .Some(BuildingId {{ field0: {id}u32 }})").unwrap();
        writeln!(tests, "    cutaways__GridWorld_insert(mut grid, sq{i})").unwrap();
        for (suffix, found) in [
            ("", SurfaceWorld::square(&grid, x, y, 0)),
            ("_2", CutawayWorld::square(&grid, x, y, 0)),
        ] {
            let expected = found.unwrap().cut.building.unwrap().0;
            writeln!(tests, "    assert match cutaways__GridWorld_square{suffix}(grid, {x}, {y}, 0) {{ .Some(s) => s.cut.building is .Some(b) && b.field0 == {expected}u32, .None => false }}").unwrap();
        }
    }
    tests.push_str("    let world: DynCutawayWorld = .AsGridWorld(grid)\n");
    for (i, (x, y)) in [(0, 0), (1, 0), (-1, 0), (10, 10)].into_iter().enumerate() {
        let result = OcclusionData::compute(&grid, x, y, 0);
        writeln!(tests, "    let oc{i} = cutaways__OcclusionData_compute(world, {x}, {y}, 0)").unwrap();
        writeln!(tests, "    assert oc{i}.left_orphan == {} && oc{i}.right_orphan == {}", result.left_orphan, result.right_orphan).unwrap();
        for (field, buildings) in [("left", result.left), ("right", result.right), ("all", result.all)] {
            writeln!(tests, "    assert oc{i}.{field}.len() == {}u64", buildings.len()).unwrap();
            for (j, id) in buildings.iter().enumerate() {
                writeln!(tests, "    assert oc{i}.{field}[{j}].field0 == {}u32", id.0).unwrap();
            }
        }
    }
    tests.push_str("}\n");
    tests
}

fn zone_outfits() -> String {
    use pz_characters::population::zombie_defs::{ZombiesZoneDefinition, ZzdOutfit, ZzdZone};
    let mut definition = ZombiesZoneDefinition::default();
    let mut tests = String::from(r#"namespace ba_pz_characters
test "assign outfit names and replace zones" {
    let state = ZombiesZoneDefinitionView { dirty: true, zone_list: [], zone_map: Map.new(), custom_outfit_map: Map.new(), zone_spawns: Map.new() }
    let zones: Vec<ZzdZone> = []
"#);
    let mut zones = Vec::new();
    for (i, zone) in ["city", "中", "city"].into_iter().enumerate() {
        let mut outfits = Vec::new();
        writeln!(tests, "    let items{i}: Vec<ZzdOutfit> = []").unwrap();
        for name in [Some("A"), None, Some("é")] {
            let value = name.map_or(".None".into(), |s| format!(".Some({s:?})"));
            writeln!(tests, "    items{i}.push(ZzdOutfit {{ name: {value}, custom_name: \"\", chance: 1.0f32, to_spawn: 0, gender: .None, mandatory: .None, room: .None, female_hair_styles: .None, male_hair_styles: .None, beard_styles: .None }})").unwrap();
            outfits.push(ZzdOutfit::new(name.map(String::from), 1.0, None, 0, None, None, None, None, None).unwrap());
        }
        writeln!(tests, "    zones.push(population__zombie_defs__ZzdZone_new({zone:?}, 1, 2, 3, 4, move items{i}))").unwrap();
        zones.push(ZzdZone::new(zone.into(), 1, 2, 3, 4, outfits));
    }
    definition.set_zones(zones);
    tests.push_str("    population__zombie_defs__ZombiesZoneDefinition_set_zones(mut state, move zones)\n");
    writeln!(tests, "    assert state.zone_list.len() == {}", definition.zones().len()).unwrap();
    for (i, zone) in definition.zones().iter().enumerate() {
        writeln!(tests, "    assert state.zone_list[{i}].name == {:?}", zone.name).unwrap();
        for (j, outfit) in zone.outfits.iter().enumerate() {
            writeln!(tests, "    assert state.zone_list[{i}].outfits[{j}].custom_name == {:?}", outfit.custom_name).unwrap();
        }
    }
    definition.set_zones(Vec::new());
    tests.push_str("    population__zombie_defs__ZombiesZoneDefinition_set_zones(mut state, move [])\n");
    writeln!(tests, "    assert state.zone_list.len() == {}", definition.zones().len()).unwrap();
    tests.push_str("    assert state.zone_map.len() == 0\n}\n");
    tests
}

fn erosion_names() -> String {
    use pz_erosion::category::{Category, Flowerbed};
    use pz_erosion::obj::{ErosionObj, ErosionObjSprites};
    use pz_erosion::regions::{ErosionRegions, Region};

    let mut world = ErosionRegions::default();
    let mut tests = String::from(r#"namespace ba_pz_erosion
test "keep the first occurrence of each object name across regions" {
    let world = ErosionRegions { regions: [] }
"#);
    for (id, names) in [
        &["rose", "iris", "rose"][..],
        &[],
        &["iris", "白", "", "rose"],
    ].into_iter().enumerate() {
        let mut bed = Flowerbed::new();
        writeln!(tests, "    let bed{id} = category__flowerbed__Flowerbed_new()").unwrap();
        for name in names {
            let sprites = ErosionObjSprites::new(1, name, false, true, false);
            bed.objs.push(ErosionObj::new(sprites, 2, 0.0, 1.0, false));
            writeln!(tests, "    bed{id}.objs.push(obj__ErosionObj_new(move obj__ErosionObjSprites_new(1, {name:?}, false, true, false), 2, 0.0f32, 1.0f32, false))").unwrap();
        }
        world.regions.push(Region {
            id: id as i32,
            tile_name_match: None,
            check_exterior: false,
            is_exterior: false,
            has_wall: false,
            categories: vec![Category::Flowerbed(bed)],
        });
        writeln!(tests, "    world.regions.push(Region {{ id: {id}, tile_name_match: .None, check_exterior: false, is_exterior: false, has_wall: false, categories: [Category.Flowerbed {{ field0: move bed{id} }}] }})").unwrap();
        let expected = world.get_object_names();
        writeln!(tests, "    let names{id} = regions__ErosionRegions_get_object_names(world)").unwrap();
        writeln!(tests, "    assert names{id}.len() == {}", expected.len()).unwrap();
        for (i, name) in expected.iter().enumerate() {
            writeln!(tests, "    assert names{id}[{i}] == {name:?}").unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn debug_categories() -> String {
    use pz_core::debug::DebugType;

    let mut tests = String::from("namespace ba_pz_core\ntest \"debug category lookup\" {\n");
    let mut check = |call: String, expected: Option<DebugType>| {
        let ordinal = expected.map_or(DebugType::COUNT, DebugType::ordinal);
        writeln!(
            tests,
            "    assert (match {call} {{ .Some(t) => debug__DebugType_ordinal(t), .None => {}u64 }}) == {ordinal}u64",
            DebugType::COUNT
        ).unwrap();
    };
    for i in 0..=DebugType::COUNT {
        let value = DebugType::from_ordinal(i);
        check(format!("debug__DebugType_from_ordinal({i})"), value);
        let name = value.map_or("unknown", DebugType::name);
        check(format!("debug__DebugType_value_of({name:?})"), DebugType::value_of(name));
        if let Some(t) = value {
            check(format!("debug__DebugType_or_with(DebugType.{name})"), t.or_with());
        }
    }
    tests.push_str("}\n");
    tests
}

// Both clippers consume the largest coordinate and discard its duplicates.
// Generate the expected sequence independently using the Rust standard heap.
fn scanlines(namespace: &str, constructor: &str, prefix: &str, operation: &str) -> String {
    let mut tests = format!(
        "namespace {namespace}\ntest \"descending scan coordinates\" {{\n    let c = {constructor}\n"
    );
    let mut heap = std::collections::BinaryHeap::new();
    for round in 0..3 {
        for i in 0..48 {
            let y = (i * 31 + round * 11) % 23 - 11;
            heap.push(y);
            writeln!(tests, "    {prefix}_insert_{operation}(mut c, {y})").unwrap();
        }
        for _ in 0..if round == 2 { 25 } else { 7 } {
            let expected = if let Some(y) = heap.pop() {
                while heap.peek() == Some(&y) {
                    heap.pop();
                }
                format!("Option<i64>.Some({y})")
            } else {
                "Option<i64>.None".to_owned()
            };
            writeln!(tests, "    assert {prefix}_pop_{operation}(mut c) == {expected}").unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn unused_borrows() -> String {
    use pz_core::core::ColorInfo;
    use pz_kahlua::LuaObject;
    use pz_lua_api::bind_core::LuaColorInfo;
    use pz_lua_api::hud::host::{HudBodyDamage, NoHud};

    let mut tests = String::from(r#"namespace ba_pz_lua_api
impl BaTrait_hud_host_HudBodyDamage for u8 {}
test "unobserved receiver and HUD arguments" {
"#);
    let color = LuaColorInfo::new(ColorInfo::default());
    let table = TableRef::new();
    let values = [Value::Nil, Value::Table(table.clone()), Value::Object(color.clone())];
    let _writer = table.try_borrow_body_mut().unwrap();
    for (index, value) in values.iter().enumerate() {
        color.c.set(ColorInfo::new(index as f32, -0.0, 0.25, 1.0));
        writeln!(tests, "    assert bind_core__LuaColorInfo_class_name(()) == {:?}", color.class_name()).unwrap();
        writeln!(tests, "    assert is_female<u8>(0u8, ()) == {}", NoHud.is_female(value)).unwrap();
        writeln!(tests, "    assert health<u8>(0u8, ()).to_bits() == {}", NoHud.health(value).to_bits()).unwrap();
        let part = NoHud.body_part(value, index);
        writeln!(tests, "    let part{index} = body_part<u8>(0u8, (), {index})").unwrap();
        writeln!(tests, "    assert part{index}.bandaged == {} && part{index}.burn_time.to_bits() == {}", part.bandaged, part.burn_time.to_bits()).unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn attached_locations() -> String {
    use pz_characters::attached_items::AttachedLocation;
    let mut tests = String::from("namespace ba_pz_characters\ntest \"linked string errors\" {\n");
    for id in [None, Some(""), Some(" "), Some("arm"), Some("é界")] {
        let arg = match id {
            Some(s) => format!("Option<str>.Some({s:?})"),
            None => "Option<str>.None".to_owned(),
        };
        let expected = match AttachedLocation::new(id) {
            Ok(value) => format!(".Ok(v) => attached_items__AttachedLocation_id(v) == {:?}", value.id()),
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        };
        writeln!(tests, "    assert match (try attached_items__AttachedLocation_new({arg})) {{ {expected}, _ => false }}").unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn runtime_errors() -> (String, String) {
    use pz_kahlua::LuaError;
    use pz_lua_api::{bind_credits::JavaError, chat::ChatError};

    fn compare(test: &mut String, call: &str, expected: LuaError) {
        let LuaError::Runtime { message, class } = expected else {
            panic!("expected a runtime error");
        };
        writeln!(test, "    assert match {call} {{ .Runtime {{ message: m, class: c }} => m == {message:?} && c == {class:?} }}").unwrap();
    }

    let mut vm = String::from(r#"namespace ba_pz_kahlua
test "generic runtime error constructor" {
"#);
    let mut api = String::from("namespace ba_pz_lua_api\ntest \"runtime error conversions\" {\n");
    for (class, text) in [("java.lang.Exception", ""), ("pz.host.Borrowed", "è già in uso"), ("xyz", "\"x\"\n")] {
        compare(&mut vm, &format!("vm__LuaError_runtime<str>({text:?})"), LuaError::runtime(text));
        let java = JavaError { class, message: text.to_owned() };
        let chat = ChatError::new(class, text);
        for (name, ty, expected) in [
            ("pz_kahlua__LuaError_from", "JavaError", LuaError::from(java)),
            ("pz_kahlua__LuaError_from_2", "ChatError", LuaError::from(chat)),
        ] {
            let call = format!("{name}({ty} {{ class: {class:?}, message: {text:?} }})");
            compare(&mut api, &call, expected);
        }
    }
    vm.push_str("}\n");
    api.push_str("}\n");
    (vm, api)
}

fn rigid_body() -> String {
    use pz_bullet::bt::{collision_object::CollisionObject, linear_math::Vec3};

    const OBJECT: &str = "bt__collision_object__CollisionObject";
    let mut tests = String::from(r#"namespace ba_pz_bullet
test "mutable rigid body payload" {
    let o = bt__collision_object__CollisionObject_new()
    let z = bt__linear_math__Vec3_new(0.0, 0.0, 0.0)
    let factors = bt__linear_math__Vec3_new(0.5, -1.0, 2.0)
    o.body = .Some(RigidBody {
        inv_inertia_tensor_world: Mat3 { el: [z, z, z] }, linear_velocity: z,
        angular_velocity: z, inverse_mass: 0.25, linear_factor: factors,
        gravity: z, gravity_acceleration: z, inv_inertia_local: z,
        total_force: z, total_torque: z, linear_damping: 0.0, angular_damping: 0.0,
        additional_damping: false, additional_damping_factor: 0.0,
        additional_linear_damping_threshold_sqr: 0.0, additional_angular_damping_threshold_sqr: 0.0,
        additional_angular_damping_factor: 0.0, linear_sleeping_threshold: 0.0,
        angular_sleeping_threshold: 0.0, optional_motion_state: .None, constraint_refs: [],
        rigidbody_flags: 0, debug_body_id: 0, delta_linear_velocity: z,
        delta_angular_velocity: z, angular_factor: factors, inv_mass: z,
        push_velocity: z, turn_velocity: z, contact_solver_type: 0, friction_solver_type: 0
    })
"#);
    let mut o = CollisionObject::new();
    o.body = Some(Box::default());
    let rb = o.rb_mut();
    rb.linear_factor = Vec3::new(0.5, -1.0, 2.0);
    rb.angular_factor = rb.linear_factor;
    rb.inverse_mass = 0.25;
    let v = Vec3::new(4.0, -0.0, -2.5);
    tests.push_str("    let v = bt__linear_math__Vec3_new(4.0, -0.0, -2.5)\n");
    for (i, method) in ["set_linear_velocity", "set_angular_velocity", "apply_central_force",
        "apply_torque", "apply_central_impulse", "clear_forces"].iter().enumerate() {
        match *method {
            "set_linear_velocity" => o.set_linear_velocity(&v),
            "set_angular_velocity" => o.set_angular_velocity(&v),
            "apply_central_force" => o.apply_central_force(&v),
            "apply_torque" => o.apply_torque(&v),
            "apply_central_impulse" => o.apply_central_impulse(&v),
            "clear_forces" => o.clear_forces(),
            _ => unreachable!(),
        }
        let args = if *method == "clear_forces" { "" } else { ", v" };
        writeln!(tests, "    {OBJECT}_{method}(mut o{args})").unwrap();
        writeln!(tests, "    let rb{i} = {OBJECT}_rb(o)").unwrap();
        writeln!(tests, "    assert o.update_revision == {}", o.update_revision).unwrap();
        let rb = o.rb();
        for (name, value) in [("linear_velocity", rb.linear_velocity), ("angular_velocity", rb.angular_velocity),
            ("total_force", rb.total_force), ("total_torque", rb.total_torque)] {
            for (axis, n) in [("x", value.x), ("y", value.y), ("z", value.z), ("w", value.w)] {
                writeln!(tests, "    assert rb{i}.{name}.{axis}.to_bits() == {}u64", n.to_bits()).unwrap();
            }
        }
    }
    let mut pose = o.world_transform;
    pose.origin = v;
    tests.push_str("    let pose = o.world_transform\n    pose.origin = v\n");
    for (index, mass) in [2.0, 0.0, 8.0].into_iter().enumerate() {
        o.set_mass_props(mass, &v);
        o.update_inertia_tensor();
        o.apply_central_force(&v);
        o.apply_torque(&v);
        o.integrate_velocities(0.125);
        writeln!(tests, "    {OBJECT}_set_mass_props(mut o, {mass:?}, v)").unwrap();
        writeln!(tests, "    {OBJECT}_update_inertia_tensor(mut o)").unwrap();
        writeln!(tests, "    {OBJECT}_apply_central_force(mut o, v)").unwrap();
        writeln!(tests, "    {OBJECT}_apply_torque(mut o, v)").unwrap();
        writeln!(tests, "    {OBJECT}_integrate_velocities(mut o, 0.125)").unwrap();
        if index == 0 {
            o.set_center_of_mass_transform(&pose);
            writeln!(tests, "    {OBJECT}_set_center_of_mass_transform(mut o, pose)").unwrap();
        } else {
            o.proceed_to_transform(&pose);
            writeln!(tests, "    {OBJECT}_proceed_to_transform(mut o, pose)").unwrap();
        }
        let rb = o.rb();
        writeln!(tests, "    let state{index} = {OBJECT}_rb(o)").unwrap();
        writeln!(tests, "    assert o.collision_flags == {}", o.collision_flags).unwrap();
        writeln!(tests, "    assert state{index}.inverse_mass.to_bits() == {}u64", rb.inverse_mass.to_bits()).unwrap();
        for (name, vector) in [
            ("linear_velocity", rb.linear_velocity),
            ("angular_velocity", rb.angular_velocity),
            ("inv_inertia_local", rb.inv_inertia_local),
            ("inv_inertia_tensor_world.el[0]", rb.inv_inertia_tensor_world.el[0]),
            ("inv_inertia_tensor_world.el[1]", rb.inv_inertia_tensor_world.el[1]),
            ("inv_inertia_tensor_world.el[2]", rb.inv_inertia_tensor_world.el[2]),
        ] {
            for (axis, value) in [("x", vector.x), ("y", vector.y), ("z", vector.z)] {
                writeln!(tests, "    assert state{index}.{name}.{axis}.to_bits() == {}u64", value.to_bits()).unwrap();
            }
        }
    }
    tests.push_str("}\n");
    tests
}

// Exercise each public setter through the same mutable snapshot. Rust
// reads through another Rc after each assignment and supplies the expected
// value. A second pass flips every flag and checks for stale writes.
fn any_views() -> String {
    use pz_kahlua::LuaObject;
    use pz_lua_api::bind_java_util::{JavaInteger, JavaList};

    let list = JavaList::new(vec![Value::Nil]);
    let other = JavaList::new(vec![]);
    let map = JavaMap::hash_map();
    let number = JavaInteger(37);
    let _writer = list.items.borrow_mut();
    let objects: [(&dyn LuaObject, &str); 5] = [
        (&list, "JavaList"),
        (&other, "JavaList"),
        (&map, "JavaMap"),
        (&number, "JavaInteger"),
        (&list, "JavaList"),
    ];
    let mut tests =
        String::from("namespace ba_pz_lua_api\ntest \"borrowed object identity and type\" {\n");
    for (i, (object, name)) in objects.iter().enumerate() {
        let erased = object.as_any();
        assert!(std::ptr::addr_eq(*object, erased));
        let first = objects
            .iter()
            .position(|(o, _)| std::ptr::eq(*o, *object))
            .unwrap();
        if first == i {
            writeln!(tests, "    let h{i} = BaObjectRef {{ token: {i}u64 }}").unwrap();
        }
        writeln!(
            tests,
            "    let a{i} = bind_java_util__{name}_as_any(h{first})"
        )
        .unwrap();
        writeln!(tests, "    assert a{i}.object.token == {first}u64").unwrap();
        for (j, (previous, _)) in objects[..i].iter().enumerate() {
            let earlier = previous.as_any();
            let same_type = earlier.type_id() == erased.type_id();
            let same_object = std::ptr::addr_eq(earlier, erased);
            writeln!(tests, "    assert (a{i}.tag == a{j}.tag) == {same_type}").unwrap();
            writeln!(
                tests,
                "    assert (a{i}.object.token == a{j}.object.token) == {same_object}"
            )
            .unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn cell_setters(ui: &str, vehicles: &str) -> (String, String) {
    let element = pz_ui::UIElement::new(None);
    let car = pz_vehicles::BaseVehicle::new();
    let ui_alias = element.clone();
    let car_alias = car.clone();
    let mut ui_tests = format!(
        "namespace ba_pz_ui\ntest \"element state writeback\" {{\n    let u = UIElementView {{ state: .Some({}) }}\n",
        view_record(ui, "UIElementStateView", &[])
    );
    let mut vehicle_tests = format!(
        "namespace ba_pz_vehicles\ntest \"vehicle state writeback\" {{\n    let v = BaseVehicleView {{ st: .Some({}) }}\n",
        view_record(vehicles, "VehicleStateView", &[])
    );
    for (flag, number) in [(true, -37), (false, i32::MAX)] {
        macro_rules! element_set {
            ($method:ident, $field:ident, $value:expr) => {{
                element.$method($value);
                writeln!(
                    ui_tests,
                    "    element__UIElement_{}(mut u, {})",
                    stringify!($method),
                    $value
                )
                .unwrap();
                writeln!(
                    ui_tests,
                    "    assert match u.state {{ .Some(s) => s.{} == {}, .None => false }}",
                    stringify!($field),
                    ui_alias.st().$field
                )
                .unwrap();
            }};
        }
        element_set!(set_always_on_top, always_on_top, flag);
        element_set!(set_consume_mouse_events, consume_mouse_events, flag);
        element_set!(set_scroll_children, scroll_children, flag);
        element_set!(set_scroll_with_parent, scroll_with_parent, flag);
        element_set!(set_render_clipped_children, render_clipped_children, flag);
        element_set!(set_capture, capture, flag);
        element_set!(set_ignore_loss_control, ignore_loss_control, flag);
        element_set!(set_default_draw, default_draw, flag);
        element_set!(set_follow_game_world, follow_game_world, flag);
        element_set!(set_render_this_player_only, render_this_player_only, number);
        element_set!(set_visible, visible, flag);
        element_set!(set_enabled, enabled, flag);
        element_set!(set_player_context, player_context, !number);
        element_set!(set_want_key_events, want_key_events, flag);
        element_set!(set_want_extra_mouse_events, want_extra_mouse_events, flag);
        element_set!(set_force_cursor_visible, force_cursor_visible, flag);
        writeln!(
            ui_tests,
            "    assert element__UIElement_get_render_this_player_only(u) == {}",
            element.get_render_this_player_only()
        )
        .unwrap();

        macro_rules! car_set {
            ($method:ident, $field:ident, $value:expr) => {{
                car.$method($value);
                writeln!(
                    vehicle_tests,
                    "    vehicle__BaseVehicle_{}(mut v, {})",
                    stringify!($method),
                    $value
                )
                .unwrap();
                writeln!(
                    vehicle_tests,
                    "    assert match v.st {{ .Some(s) => s.{} == {}, .None => false }}",
                    stringify!($field),
                    car_alias.st().$field
                )
                .unwrap();
            }};
        }
        car_set!(set_key_id, key_id, number);
        car_set!(set_good_car, is_good_car, flag);
        car_set!(set_stoplights_on, stoplights_on, flag);
        car_set!(set_regulator, regulator, flag);
        car_set!(set_need_parts_update, need_parts_update, flag);
        car_set!(set_hotwired, hotwired, flag);
        car_set!(set_hotwired_broken, hotwired_broken, flag);
        car_set!(set_previously_moved, previously_moved, flag);
        car_set!(set_add_thump_world_sound, add_thump_world_sound, flag);
    }
    for value in [-0.0, f64::INFINITY, f64::NEG_INFINITY, 1.0 / 3.0, f64::NAN] {
        element.set_x(value);
        element.set_y(value);
        element.set_width_only(value);
        element.set_height_only(value);
        element.set_scroll_height(value);
        element.set_max_draw_height(value);
        for (setter, getter, expected) in [
            ("set_x", "get_x", ui_alias.get_x()),
            ("set_y", "get_y", ui_alias.get_y()),
            ("set_width_only", "get_width", ui_alias.get_width()),
            ("set_height_only", "get_height", ui_alias.get_height()),
            (
                "set_scroll_height",
                "get_scroll_height",
                ui_alias.get_scroll_height(),
            ),
            (
                "set_max_draw_height",
                "get_max_draw_height",
                ui_alias.get_max_draw_height(),
            ),
        ] {
            writeln!(
                ui_tests,
                "    element__UIElement_{setter}(mut u, f64.from_bits({}u64))",
                value.to_bits()
            )
            .unwrap();
            writeln!(
                ui_tests,
                "    assert element__UIElement_{getter}(u).to_bits() == {}u64",
                expected.to_bits()
            )
            .unwrap();
        }
    }
    element.clear_max_draw_height();
    element.back_most();
    ui_tests.push_str("    element__UIElement_clear_max_draw_height(mut u)\n    element__UIElement_back_most(mut u)\n");
    writeln!(
        ui_tests,
        "    assert element__UIElement_get_max_draw_height(u).to_bits() == {}u64",
        ui_alias.get_max_draw_height().to_bits()
    )
    .unwrap();
    writeln!(
        ui_tests,
        "    assert element__UIElement_is_back_most(u) == {}",
        ui_alias.is_back_most()
    )
    .unwrap();
    for bits in [0x80000000, 0x7fc01234, 0x3fa00000, 1] {
        let value = f32::from_bits(bits);
        car.set_regulator_speed(value);
        car.set_current_steering(value);
        car.set_speed_kmh(value);
        for (setter, field, expected) in [
            (
                "set_regulator_speed",
                "regulator_speed",
                car_alias.regulator_speed(),
            ),
            (
                "set_current_steering",
                "current_steering",
                car_alias.current_steering(),
            ),
            ("set_speed_kmh", "jni_speed", car_alias.st().jni_speed),
        ] {
            writeln!(
                vehicle_tests,
                "    vehicle__BaseVehicle_{setter}(mut v, f32.from_bits({bits}u32))"
            )
            .unwrap();
            writeln!(vehicle_tests, "    assert match v.st {{ .Some(s) => s.{field}.to_bits() == {}u32, .None => false }}", expected.to_bits()).unwrap();
        }
    }
    car.update_damage_overlay_later();
    vehicle_tests.push_str("    vehicle__BaseVehicle_update_damage_overlay_later(mut v)\n");
    writeln!(
        vehicle_tests,
        "    assert match v.st {{ .Some(s) => s.do_damage_overlay == {}, .None => false }}",
        car_alias.st().do_damage_overlay
    )
    .unwrap();
    writeln!(
        vehicle_tests,
        "    assert vehicle__BaseVehicle_key_id(v) == {}",
        car.key_id()
    )
    .unwrap();
    ui_tests.push_str("}\n");
    vehicle_tests.push_str("}\n");
    (ui_tests, vehicle_tests)
}

fn cell_service<'a>(module: &'a str, signature: &str) -> &'a str {
    module
        .lines()
        .find(|line| line.starts_with(signature))
        .and_then(|line| line.split_once("needs { "))
        .and_then(|(_, needs)| needs.split_whitespace().next())
        .expect("thread-local cell service")
}

fn queue_layer(name: &str, service: &str, item: &str) -> String {
    format!(r#"layer {name}: {service} {{
    let state: std.sync.Mutex<Vec<{item}>> = std.sync.Mutex.new<Vec<{item}>>([])
    fn len() -> u64 {{ state.with(|mut items| items.len()) }}
    fn clear() {{ state.with(|mut items| items.clear()) }}
    fn push(value: {item}) {{ state.with(|mut items| items.push(value.clone())) }}
    fn take() -> Vec<{item}> {{ state.with(|mut items| std.mem.replace(mut items, [])) }}
}}
"#)
}

fn render_queue(module: &str) -> String {
    use pz_lua_api::bind_fbo_anim_debug::{
        queue_render_chunk_invalidation, take_render_chunk_invalidations,
    };
    let service = cell_service(module, "pub fn queue_render_chunk_invalidation(");
    assert_eq!(service, cell_service(module, "pub fn take_render_chunk_invalidations("));
    let mut tests = String::from("namespace ba_pz_lua_api\n");
    tests.push_str(&queue_layer("Chunks", service, "(i32, i32, i32, u64)"));
    tests.push_str("test \"drain queued render invalidations\" {\n    provide { Chunks } {\n");
    for (batch, inputs) in [
        vec![], vec![(i32::MIN, i32::MAX, -1, u64::MAX), (0, 1, 2, 0)],
        vec![], vec![(7, -8, 9, 1 << 63)],
    ].into_iter().enumerate() {
        for (x, y, z, flags) in inputs {
            queue_render_chunk_invalidation(x, y, z, flags);
            writeln!(tests, "        queue_render_chunk_invalidation({x}i32, {y}i32, {z}i32, {flags}u64)").unwrap();
        }
        let queue = take_render_chunk_invalidations();
        writeln!(tests, "        let batch{batch} = take_render_chunk_invalidations()").unwrap();
        writeln!(tests, "        assert batch{batch}.len() == {}u64", queue.len()).unwrap();
        for (i, (x, y, z, flags)) in queue.into_iter().enumerate() {
            writeln!(tests, "        assert batch{batch}[{i}] == ({x}i32, {y}i32, {z}i32, {flags}u64)").unwrap();
        }
    }
    tests.push_str("    }\n}\n");
    tests
}

fn spawn_queue(module: &str) -> String {
    use pz_kahlua::{TableRef, Thread, stdlib};
    use pz_lua_api::bind_world::{lua_world::take_spawn_origins, register};

    let mut thread = Thread::new(TableRef::new());
    stdlib::install(&mut thread, None).unwrap();
    register(&mut thread);
    let fs = Rc::new(std::cell::RefCell::new(pz_fs::GameFs::new(".")));
    pz_lua_api::bind_world::lua_world::register(&mut thread, fs);
    let source = "getWorld():registerSpawnOrigin(1, 2, 3, 4, nil)";
    let script = stdlib::load_string(source, Some("origins"), thread.globals().clone()).unwrap();
    thread.call(&script, &[]).unwrap();
    let origins = take_spawn_origins();
    assert_eq!(origins.len(), 1);
    assert!(take_spawn_origins().is_empty());
    let service = cell_service(module, "pub fn take_spawn_origins(");
    let layer = queue_layer("Origins", service, "(i32, i32, i32, i32)");
    format!(r#"namespace ba_pz_lua_api
{layer}
test "drain registered spawn origins" {{
    provide {{ Origins }} {{
        {service}.push((1, 2, 3, 4))
        assert take_spawn_origins() == {origins:?}
        assert take_spawn_origins().len() == 0u64
    }}
}}
"#)
}

fn lot_intensity() -> String {
    use pz_world::map_files::LotHeader;
    let mut header = LotHeader::new(0, 0);
    let mut data = [0u8; 1024];
    for (index, intensity) in [(0, 255), (31, 1), (32, 128), (1023, 77)] {
        header.set_zombie_intensity(index, intensity);
        data[index] = intensity;
    }
    let mut test = format!(r#"namespace ba_pz_world
test "boxed lot intensity at row boundaries" {{
    let data: [u8; 1024] = {data:?}
    let header = LotHeader {{
        cell_x: 0, cell_y: 0, width: 0, height: 0, min_level: 0, max_level: 0,
        version: 0, fixed2x: false, tiles_used: [], zombie_intensity: std.Box.new(data),
        map_files: 0, file_name: "", absolute_file_path: Ext_std__path__PathBuf {{ encoded: [] }},
        adjacent_cells: [false, false, false, false, false, false, false, false]
    }}
"#);
    for index in [0, 1, 31, 32, 1022, 1023] {
        writeln!(test, "    assert map_files__LotHeader_get_zombie_intensity(header, {index}u64) == {}u8", header.get_zombie_intensity(index)).unwrap();
    }
    test.push_str("}\n");
    test
}

fn population_rng() -> String {
    use pz_popman::native::rand::{Mt19937, NativeRand};

    let mut mt = Mt19937::new(5489);
    let mut test = String::from(r#"namespace ba_pz_popman
test "boxed generator state across wraps" {
    let mt = native__rand__Mt19937_new(5489)
    let draws: u64 = 0
    let value: u32 = 0
"#);
    let mut draws = 0;
    for end in [1, 623, 624, 625, 10_000] {
        let mut value = 0;
        while draws < end {
            value = mt.next_u32();
            draws += 1;
        }
        writeln!(test, "    while draws < {end}u64 {{").unwrap();
        test.push_str("        value = native__rand__Mt19937_next_u32(mut mt)\n        draws += 1\n    }\n");
        writeln!(test, "    assert value == {value}u32").unwrap();
        let (state, pos) = mt.raw();
        writeln!(test, "    let raw{end} = native__rand__Mt19937_raw(mt)").unwrap();
        writeln!(test, "    assert raw{end}.1 == {pos}u64").unwrap();
        for i in [0, 396, 397, 623] {
            writeln!(test, "    assert raw{end}.0[{i}] == {}u32", state[i]).unwrap();
        }
    }
    // Restore into an independent generator just before a wrap. The source
    // snapshot must survive writes to the destination's boxed array.
    let mut restored = Mt19937::new(1);
    let (state, _) = mt.raw();
    restored.set_raw(state, 1247);
    test.push_str("    let restored = native__rand__Mt19937_new(1)\n");
    test.push_str("    native__rand__Mt19937_set_raw(mut restored, raw10000.0, 1247)\n");
    writeln!(test, "    assert native__rand__Mt19937_raw(restored).1 == {}u64", restored.raw().1).unwrap();
    for _ in 0..3 {
        writeln!(test, "    assert native__rand__Mt19937_next_u32(mut restored) == {}u32", restored.next_u32()).unwrap();
    }
    writeln!(test, "    assert raw10000.0[0] == {}u32", state[0]).unwrap();
    test.push_str("    let rng = native__rand__NativeRand_new(0)\n");
    let mut rng = NativeRand::new(0);
    for max in [-1, 0, 1, 7, i32::MAX] {
        let expected = rng.next(max);
        writeln!(test, "    assert native__rand__NativeRand_next(mut rng, {max}i32) == {expected}i32").unwrap();
    }
    for (a, b) in [(7, -3), (0, 0), (i32::MIN, i32::MAX)] {
        let expected = rng.next_range(a, b);
        writeln!(test, "    assert native__rand__NativeRand_next_range(mut rng, {a}i32, {b}i32) == {expected}i32").unwrap();
    }
    for (a, b) in [(-0.0f32, 0.0f32), (7.25, -9.5), (-0.5, 3.75)] {
        let expected = rng.next_float(a, b).to_bits();
        writeln!(test, "    assert native__rand__NativeRand_next_float(mut rng, f32.from_bits({}u32), f32.from_bits({}u32)).to_bits() == {expected}u32", a.to_bits(), b.to_bits()).unwrap();
    }
    test.push_str("}\n");
    test
}

fn layered_noise() -> String {
    use pz_erosion::noise::Noise2D;

    let perm: Vec<i32> = (0..256).rev().collect();
    let mut noise = Noise2D::new(perm.clone().into());
    noise.add_layer(0, 1.0, 1.0);
    // Seed zero repeats the permutation twice in the layer's lookup table.
    let table = perm.repeat(2);
    let mut test = format!(r#"namespace ba_pz_erosion
test "shared permutation and boxed noise table" {{
    let table: [i32; 512] = {table:?}
    let layer0 = Layer {{ freq: 1.0f32, amp: 1.0f32, p: std.Box.new(table) }}
    let noise = Noise2D {{ perm: {perm:?}, layers: [layer0] }}
"#);
    for (x, y) in [(0.0f32, -0.0f32), (0.25, 0.5), (-1.75, 4.25), (254.75, 255.25), (510.0, -255.0)] {
        let expected = noise.layered_noise(x, y).to_bits();
        writeln!(test, "    assert noise__Noise2D_layered_noise(noise, f32.from_bits({}u32), f32.from_bits({}u32)).to_bits() == {expected}u32", x.to_bits(), y.to_bits()).unwrap();
    }
    test.push_str("}\n");
    test
}

fn depth_pixels() -> String {
    use pz_render::{TextureManager, image::ImageData, tile_depth::texture::TilesetDepthTexture};

    let mut sheet = TilesetDepthTexture::new(Path::new("."), "walls", 1, 1, false);
    let mut textures = TextureManager::new();
    let (width, height) = (sheet.tile_width(), sheet.tile_height());
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let samples = [(0, 0, 0), (1, 0, 127), (0, 1, 128), (width - 1, height - 1, 255)];
    let mut test = format!(r#"namespace ba_pz_render
test "depth pixels before and after upload" {{
    let pixels: Vec<f32> = []
    while pixels.len() < {}u64 {{ pixels.push(-1.0f32) }}
"#, width * height);
    for (x, y, blue) in samples {
        let index = (x + y * width) as usize;
        rgba[4 * index + 2] = blue;
        rgba[4 * index + 3] = 255;
        writeln!(test, "    pixels[{index}u64] = f32.from_bits({}u32)", (blue as f32 / 255.0).to_bits()).unwrap();
    }
    let image = ImageData::from_pixels(width, height, rgba);
    for (name, keep, data) in [("kept", true, ".Some(pixels)"), ("released", false, ".None")] {
        sheet.load_image(&image, &mut textures, keep);
        let tile = sheet.tile(0).unwrap();
        assert_eq!(tile.pixels().is_some(), keep);
        writeln!(test, r#"    let {name} = TileDepthTexture {{ tileset: "walls", index: 0, columns: 1, width: {width}, height: {height}, name: "walls_0", pixels: {data}, empty: false, texture: .None, plane: .None }}"#).unwrap();
        for (x, y, _) in samples.into_iter().chain([(1, 1, 0)]) {
            writeln!(test, "    assert tile_depth__texture__TileDepthTexture_pixel({name}, {x}, {y}).to_bits() == {}u32", tile.pixel(x, y).to_bits()).unwrap();
        }
    }
    test.push_str("}\n");
    test
}

fn splash_queue(module: &str) -> String {
    use pz_kahlua::{Thread, stdlib};
    use pz_lua_api::bind_world::{drain_water_splashes, register, set_cell, square_value};
    use pz_world::{IsoCell, IsoChunk, IsoGridSquare};

    let mut cell = IsoCell::default();
    let mut chunk = IsoChunk::new(12, 25);
    chunk.set_square(4, 0, 0, Some(IsoGridSquare::new(100, 200, 0).into()));
    cell.chunks.insert((12, 25), chunk);
    set_cell(Some(cell));
    let mut thread = Thread::new(TableRef::new());
    stdlib::install(&mut thread, None).unwrap();
    register(&mut thread);
    thread.globals().set_str("sq", square_value(100, 200, 0));
    let source = "sq:startWaterSplash(true, 0.25, -0.5) sq:startWaterSplash(false)";
    let script = stdlib::load_string(source, Some("splash"), thread.globals().clone()).unwrap();
    thread.call(&script, &[]).unwrap();
    let requests = drain_water_splashes();
    set_cell(None);
    assert_eq!(requests.len(), 2);
    assert!(drain_water_splashes().is_empty());

    let key = cell_service(module, "pub fn drain_water_splashes(");
    assert_eq!(key, cell_service(module, "pub fn reset_water_splashes("));
    let layer = queue_layer("Splashes", key, "WaterSplashRequest");
    let mut tests = format!(r#"namespace ba_pz_lua_api
{layer}
test "drain water splash records" {{
    provide {{ Splashes }} {{
        {key}.push(WaterSplashRequest {{ x: 100, y: 200, z: 0, big: true, offset: .Some((0.25f32, -0.5f32)) }})
        {key}.push(WaterSplashRequest {{ x: 100, y: 200, z: 0, big: false, offset: .None }})
        let events = drain_water_splashes()
        assert events.len() == 2u64
        assert drain_water_splashes().len() == 0u64
"#);
    for (i, event) in requests.iter().enumerate() {
        writeln!(tests, "        assert events[{i}].x == {} && events[{i}].y == {} && events[{i}].z == {}", event.x, event.y, event.z).unwrap();
        writeln!(tests, "        assert events[{i}].big == {}", event.big).unwrap();
        let check = match event.offset {
            Some((x, y)) => format!(".Some(p) => p.0.to_bits() == {}u32 && p.1.to_bits() == {}u32, .None => false", x.to_bits(), y.to_bits()),
            None => ".Some(_) => false, .None => true".to_owned(),
        };
        writeln!(tests, "        assert match events[{i}].offset {{ {check} }}").unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn forced_state(module: &str) -> String {
    use pz_kahlua::{Thread, stdlib};
    use pz_lua_api::bind_game_window::{ForcedState, register, take_forced_state};

    let mut thread = Thread::new(TableRef::new());
    stdlib::install(&mut thread, None).unwrap();
    register(&mut thread, None, Path::new("Zomboid"));
    let key = cell_service(module, "pub fn take_forced_state(");
    let mut tests = format!(r#"namespace ba_pz_lua_api
layer PendingState: {key} {{
    let slot: std.sync.Mutex<Option<Option<ForcedState>>> = std.sync.Mutex.new<Option<Option<ForcedState>>>(.None)
    fn get() -> Option<Option<ForcedState>> {{ slot.with(|mut value| value.clone()) }}
    fn set(next: Option<Option<ForcedState>>) {{ slot.with(|mut value| {{ value = next }}) }}
}}
test "distinguish missing, cleared and queued next states" {{
    provide {{ PendingState }} {{
"#);
    for change in [None, Some("LoadingQueueState.new()"), None, Some("nil"), None] {
        if let Some(arg) = change {
            let source = format!("forceChangeState({arg})");
            let script = stdlib::load_string(&source, Some("state"), thread.globals().clone()).unwrap();
            thread.call(&script, &[]).unwrap();
            let value = if arg == "nil" { ".None" } else { ".Some(.LoadingQueue)" };
            writeln!(tests, "        {key}.set(.Some({value}))").unwrap();
        }
        let expected = match take_forced_state() {
            None => 0,
            Some(None) => 1,
            Some(Some(ForcedState::LoadingQueue)) => 2,
        };
        writeln!(tests, "        assert (match take_forced_state() {{ .None => 0i32, .Some(state) => match state {{ .None => 1i32, .Some(_) => 2i32 }} }}) == {expected}i32").unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn vehicle_queues(lua: &str, physics: &str) -> String {
    use pz_kahlua::{TableRef, Thread};
    use pz_vehicles::{lua, physics::{Bullet, JniError, take_exceptions}};

    let errors = cell_service(lua, "pub fn take_errors(");
    let exceptions = cell_service(physics, "pub fn take_exceptions(");
    assert_ne!(errors, exceptions);
    let mut tests = String::from("namespace ba_pz_vehicles\n");
    tests.push_str(&queue_layer("Messages", errors, "str"));
    tests.push_str(&queue_layer("Exceptions", exceptions, "str"));
    tests.push_str("test \"independent vehicle error queues\" {\n    provide { Messages, Exceptions } {\n");
    let mut thread = Thread::new(TableRef::new());
    lua::with_thread(&mut thread, || {
        assert!(lua::function_object("missing").is_none());
        assert!(lua::function_object("雪").is_none());
    });
    Bullet::call::<()>(|_| Err(JniError::Runtime("test")));
    for (key, method, first, second) in [
        (errors, "take_errors", lua::take_errors(), lua::take_errors()),
        (exceptions, "take_exceptions", take_exceptions(), take_exceptions()),
    ] {
        assert!(!first.is_empty() && second.is_empty());
        for text in &first {
            writeln!(tests, "        {key}.push(\"{}\")", text.escape_unicode()).unwrap();
        }
        writeln!(tests, "        let {method}_values = {method}()").unwrap();
        writeln!(tests, "        assert {method}_values.len() == {}u64", first.len()).unwrap();
        for (i, text) in first.iter().enumerate() {
            writeln!(tests, "        assert {method}_values[{i}] == \"{}\"", text.escape_unicode()).unwrap();
        }
        writeln!(tests, "        assert {method}().len() == 0u64").unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn basement_registry(module: &str) -> String {
    use pz_kahlua::{TableRef, Thread, stdlib};
    use pz_lua_api::bind_basements::{before_on_load_map_zones, per_map, register};

    let mut thread = Thread::new(TableRef::new());
    stdlib::install(&mut thread, None).unwrap();
    register(&mut thread);
    let source = r#"
        local api = Basements.getAPIv1()
        api:addSpawnLocations("West", {})
        api:addSpawnLocations("East", {})
    "#;
    let script = stdlib::load_string(source, Some("registry"), thread.globals().clone()).unwrap();
    thread.call(&script, &[]).unwrap();
    let initial = per_map().len();
    assert_eq!(initial, 2);
    let service = cell_service(module, "pub fn before_on_load_map_zones(");
    let mut tests = format!(r#"namespace ba_pz_lua_api
layer BasementMaps: {service} {{
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({initial})
    fn len() -> u64 {{ count.load(.Acquire) }}
    fn clear() {{ count.store(0, .Release) }}
}}
test "clear registered basement maps twice" {{
    provide {{ BasementMaps }} {{
        assert {service}.len() == {initial}u64
"#);
    for _ in 0..2 {
        before_on_load_map_zones();
        writeln!(tests, "        before_on_load_map_zones()").unwrap();
        writeln!(tests, "        assert {service}.len() == {}u64", per_map().len()).unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn visited_map(module: &str) -> String {
    use pz_lua_api::{bind_core, bind_world, worldmap::visited};
    let service = cell_service(module, "pub fn has_instance(");
    let reset = module.lines()
        .filter_map(|line| line.strip_prefix("pub fn reset"))
        .find_map(|line| line.split_once("() needs { ").filter(|(_, rest)| rest.starts_with(service)))
        .expect("visited reset on the same key").0;
    let core = bind_core::shared_core();
    let no_save = core.borrow().is_no_save();
    core.borrow_mut().set_no_save(true);
    bind_world::set_meta_grid(Some(pz_world::IsoMetaGrid::with_bounds(0, 0, 1, 1)));
    visited::with_instance(|_| ()).unwrap();
    assert!(visited::has_instance());
    let mut tests = format!(r#"namespace ba_pz_lua_api
layer VisitedMap: {service} {{
    let filled: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(1)
    fn present() -> bool {{ filled.load(.Acquire) != 0 }}
    fn reset() {{ filled.store(0, .Release) }}
}}
test "reset an initialized visited map twice" {{
    provide {{ VisitedMap }} {{
        assert has_instance() == {}
"#, visited::has_instance());
    for _ in 0..2 {
        visited::reset();
        writeln!(tests, "        reset{reset}()").unwrap();
        writeln!(tests, "        assert has_instance() == {}", visited::has_instance()).unwrap();
    }
    bind_world::set_meta_grid(None);
    core.borrow_mut().set_no_save(no_save);
    tests.push_str("    }\n}\n");
    tests
}

fn save_requests(module: &str) -> String {
    use pz_kahlua::{Thread, stdlib};
    use pz_lua_api::{bind_character_sim, bind_game_window::take_save_request};

    let mut thread = Thread::new(TableRef::new());
    stdlib::install(&mut thread, None).unwrap();
    bind_character_sim::register_shared(&mut thread);
    let save = stdlib::load_string("save(true)", Some("request"), thread.globals().clone()).unwrap();
    let service = cell_service(module, "pub fn take_save_request(");
    assert_eq!(service, cell_service(module, "priv fn request_save("));
    let mut tests = format!(r#"namespace ba_pz_lua_api
layer SaveRequests: {service} {{
    let flag: std.sync.Atomic<i32> = std.sync.Atomic.new<i32>(0)
    fn get() -> bool {{ flag.load(.Acquire) != 0 }}
    fn set(value: bool) {{ flag.store(if value {{ 1 }} else {{ 0 }}, .Release) }}
}}
test "consume pending saves once" {{
    provide {{ SaveRequests }} {{
"#);
    for count in [0, 1, 0, 2, 0] {
        for _ in 0..count {
            thread.call(&save, &[]).unwrap();
            tests.push_str("        request_save()\n");
        }
        let pending = take_save_request();
        assert_eq!(pending, count != 0);
        writeln!(tests, "        assert take_save_request() == {pending}").unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn player_count(module: &str) -> String {
    use pz_lua_api::bind_players::{num_players, set_num_players};
    let service = cell_service(module, "pub fn num_players(");
    assert_eq!(service, cell_service(module, "pub fn set_num_players("));
    let initial = num_players();
    let mut tests = format!(r#"namespace ba_pz_lua_api
layer PlayerCount: {service} {{
    let count: std.sync.Atomic<i32> = std.sync.Atomic.new<i32>({initial})
    fn get() -> i32 {{ count.load(std.sync.Ordering.Acquire) }}
    fn set(value: i32) {{ count.store(value, std.sync.Ordering.Release) }}
}}
test "shared and exclusive borrows of the player count" {{
    provide {{ PlayerCount }} {{
        assert num_players() == {initial}
"#);
    for value in [0, 4, -1, 2, i32::MAX, initial] {
        set_num_players(value);
        writeln!(tests, "        set_num_players({value})").unwrap();
        writeln!(tests, "        assert num_players() == {}", num_players()).unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

fn random_sequences(standard: &str, outfit: &str) -> String {
    use pz_core::random::{self, outfit_rng};

    let first = cell_service(standard, "pub fn set_seed(");
    let second = cell_service(outfit, "pub fn set_seed_2(");
    assert_ne!(first, second);
    let mut tests = format!(r#"namespace ba_pz_core

layer StandardSequence: {first} {{
    let count: std.sync.Atomic<i32> = std.sync.Atomic.new<i32>(0)
    let seed: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    fn access(f: (mut Rand) -> ()) {{
        let rng = Rand {{ id: count.load(.Acquire), rand: JavaRandom {{ seed: seed.load(.Acquire) }} }}
        f(mut rng)
        count.store(rng.id, .Release)
        seed.store(rng.rand.seed, .Release)
    }}
}}

layer OutfitSequence: {second} {{
    let left: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    let right: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    let seed: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    fn access(f: (mut LocationRng) -> ()) {{
        let rng = LocationRng {{ s0: left.load(.Acquire), s1: right.load(.Acquire), state: seed.load(.Acquire) }}
        f(mut rng)
        left.store(rng.s0, .Release)
        right.store(rng.s1, .Release)
        seed.store(rng.state, .Release)
    }}
}}

test "standard and outfit generators preserve independent draws across callbacks" {{
    provide {{ StandardSequence, OutfitSequence }} {{
"#);
    for seed in [0, -1, 123456789, 0] {
        random::set_seed(seed);
        outfit_rng::set_seed(seed);
        writeln!(tests, "        set_seed({seed})").unwrap();
        writeln!(tests, "        set_seed_2({seed})").unwrap();
        writeln!(tests, "        assert get_seed() == {}", outfit_rng::get_seed()).unwrap();
        for limit in [0, 1, 128, 997, -9] {
            writeln!(tests, "        assert next({limit}) == {}", random::next(limit)).unwrap();
            writeln!(tests, "        assert next_2({limit}) == {}", outfit_rng::next(limit)).unwrap();
            writeln!(tests, "        assert next_bool({limit}) == {}", outfit_rng::next_bool(limit)).unwrap();
        }
        for (low, high) in [(8, 8), (42, -5), (-73, 97)] {
            writeln!(tests, "        assert next_range({low}, {high}) == {}", random::next_range(low, high)).unwrap();
            writeln!(tests, "        assert next_range_2({low}, {high}) == {}", outfit_rng::next_range(low, high)).unwrap();
            let (a, b) = (low as f32, high as f32);
            writeln!(tests, "        assert next_float({a:?}f32, {b:?}f32).to_bits() == {}u32", random::next_float(a, b).to_bits()).unwrap();
            writeln!(tests, "        assert next_float_2({a:?}f32, {b:?}f32).to_bits() == {}u32", outfit_rng::next_float(a, b).to_bits()).unwrap();
        }
        for list in [&[][..], &[71u32], &[9, 71, 15, 6]] {
            let expected = match outfit_rng::pick_random(list) {
                Some(x) => format!(".Some(n) => n == {x}, .None => false"),
                None => ".Some(_) => false, .None => true".into(),
            };
            writeln!(tests, "        assert match pick_random<u32>({list:?}) {{ {expected} }}").unwrap();
        }
        for no_black in [true, false] {
            let rgb = outfit_rng::random_immutable_color(no_black);
            writeln!(tests, "        {{ let color = random_immutable_color({no_black})").unwrap();
            for (i, channel) in rgb.iter().enumerate() {
                writeln!(tests, "          assert color[{i}].to_bits() == {}u32", channel.to_bits()).unwrap();
            }
            tests.push_str("        }\n");
        }
        linked_population_draws(&mut tests);
        writeln!(tests, "        assert next_2(1000000) == {}", outfit_rng::next(1000000)).unwrap();
    }
    tests.push_str("    }\n}\n");
    tests
}

// Interleave dependent-crate calls with the defining crate's draws. Each
// function must receive the same service, even across module boundaries.
fn linked_population_draws(tests: &mut String) {
    use pz_characters::population::{blood_visuals, random_skin_color, zombie_defs};
    for level in [0, 2, 3, 4, -1] {
        let bits = blood_visuals::degradation_intensity(level).to_bits();
        writeln!(tests, "        assert ba_pz_characters.degradation_intensity({level}).to_bits() == {bits}u32").unwrap();
    }
    tests.push_str("        { let skin = ba_pz_characters.random_skin_color()\n");
    for (index, channel) in random_skin_color().iter().enumerate() {
        writeln!(tests, "          assert skin[{index}].to_bits() == {}u32", channel.to_bits()).unwrap();
    }
    tests.push_str("        }\n");
    for (name, chance) in [("NuLl", 100.0), ("Corto", 100.0), ("Never", 0.0)] {
        let styles = [zombie_defs::StringChance { str: name.into(), chance }];
        let expected = match zombie_defs::get_random_hair_or_beard(&styles) {
            Some(value) => format!(".Some(s) => s == {value:?}, .None => false"),
            None => ".Some(_) => false, .None => true".into(),
        };
        writeln!(tests, "        assert match ba_pz_characters.get_random_hair_or_beard([ba_pz_characters.StringChance_2 {{ str: {name:?}, chance: {chance:?}f32 }}]) {{ {expected} }}").unwrap();
    }
}

fn transition_clock(module: &str) -> String {
    use pz_lua_api::bind_misc::{UITransition, set_ui_transition_clock};

    let service = cell_service(module, "pub fn set_ui_transition_clock(");
    let mut tests = format!(
        r#"namespace ba_pz_lua_api
layer TransitionClock: {service} {{
    let time: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    let delta: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>(0)
    fn get() -> (i64, i64) {{
        (time.load(std.sync.Ordering.Acquire), delta.load(std.sync.Ordering.Acquire))
    }}
    fn set(value: (i64, i64)) {{
        time.store(value.0, std.sync.Ordering.Release)
        delta.store(value.1, std.sync.Ordering.Release)
    }}
}}
test "transition clock preserves elapsed time and frame gaps" {{
    provide {{ TransitionClock }} {{
        let t = UITransition {{ duration: 100.0f32, elapsed: 0.0f32, frac: 0.0f32, fade_out: false, ignore_update_time: false, update_time_ms: 0 }}
        bind_misc__UITransition_init(mut t, 12.5f32, false)
"#
    );
    let transition = UITransition::new();
    transition.init(12.5, false);
    for (current, elapsed, ignore) in [
        (10, 4, false), (14, 3, false), (26, -1, false), (39, 6, false),
        (40, 5, true), (4_294_967_296, 7, true), (4_294_967_297, 1, false),
    ] {
        if current == 40 {
            transition.reset();
            writeln!(tests, "        bind_misc__UITransition_reset(mut t)").unwrap();
        }
        transition.set_ignore_update_time(ignore);
        set_ui_transition_clock(current, elapsed);
        transition.update();
        let expected = transition.fraction().to_bits();
        writeln!(tests, "        bind_misc__UITransition_set_ignore_update_time(mut t, {ignore})").unwrap();
        writeln!(tests, "        set_ui_transition_clock({current}, {elapsed})").unwrap();
        writeln!(tests, "        bind_misc__UITransition_update(mut t)").unwrap();
        writeln!(tests, "        assert bind_misc__UITransition_fraction(t).to_bits() == {expected}u32").unwrap();
    }
    set_ui_transition_clock(0, 0);
    tests.push_str("    }\n}\n");
    tests
}

fn vehicle_clock(env: &str) -> String {
    use pz_vehicles::env::{now_ms, set_now_ms};

    let service = cell_service(env, "pub fn now_ms(");
    let initial = now_ms();
    let mut tests = format!(
        r#"namespace ba_pz_vehicles
layer Clock: {service} {{
    let state: std.sync.Atomic<i64> = std.sync.Atomic.new<i64>({initial})
    fn get() -> i64 {{ state.load(std.sync.Ordering.Acquire) }}
    fn set(value: i64) {{ state.store(value, std.sync.Ordering.Release) }}
}}
test "vehicle clock updates" {{
    provide {{ Clock }} {{
        assert now_ms() == {initial}
"#
    );
    for ms in [10, -9, 0, 4_294_967_296, i64::MAX, 1] {
        set_now_ms(ms);
        writeln!(tests, "        set_now_ms({ms})").unwrap();
        writeln!(tests, "        assert now_ms() == ({})", now_ms()).unwrap();
    }
    set_now_ms(initial);
    tests.push_str("    }\n}\n");
    tests
}

fn vehicle_options(env: &str) -> String {
    use pz_vehicles::env::{sandbox, set_sandbox};

    let service = cell_service(env, "pub fn sandbox(");
    assert_eq!(service, cell_service(env, "pub fn set_sandbox("));
    let initial = sandbox();
    let mut tests = format!(
        r#"namespace ba_pz_vehicles
layer VehicleOptions: {service} {{
    let severity: std.sync.Atomic<i32> = std.sync.Atomic.new<i32>({})
    let hours: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({})
    fn get() -> SandboxVehicle {{
        let options = env__SandboxVehicle_default()
        options.injury_severity = severity.load(.Acquire)
        options.siren_shutoff_hours = f64.from_bits(hours.load(.Acquire))
        options
    }}
    fn set(options: SandboxVehicle) {{
        severity.store(options.injury_severity, .Release)
        hours.store(options.siren_shutoff_hours.to_bits(), .Release)
    }}
}}
test "vehicle sandbox snapshots" {{
    provide {{ VehicleOptions }} {{
        let saved = sandbox()
"#,
        initial.injury_severity, initial.siren_shutoff_hours.to_bits()
    );
    for (i, (severity, hours)) in [(0, -0.0), (17, 3.25), (-8, f64::NAN)].into_iter().enumerate() {
        let mut input = sandbox();
        input.injury_severity = severity;
        input.siren_shutoff_hours = hours;
        set_sandbox(input);
        let result = sandbox();
        writeln!(tests, "        let value{i} = sandbox()").unwrap();
        writeln!(tests, "        value{i}.injury_severity = {severity}").unwrap();
        writeln!(tests, "        value{i}.siren_shutoff_hours = f64.from_bits({}u64)", hours.to_bits()).unwrap();
        writeln!(tests, "        set_sandbox(value{i})").unwrap();
        writeln!(tests, "        assert sandbox().injury_severity == {}", result.injury_severity).unwrap();
        writeln!(tests, "        assert sandbox().siren_shutoff_hours.to_bits() == {}u64", result.siren_shutoff_hours.to_bits()).unwrap();
    }
    writeln!(tests, "        assert saved.injury_severity == {}", initial.injury_severity).unwrap();
    writeln!(tests, "        assert saved.siren_shutoff_hours.to_bits() == {}u64", initial.siren_shutoff_hours.to_bits()).unwrap();
    set_sandbox(initial);
    tests.push_str("    }\n}\n");
    tests
}

fn vehicle_bounds() -> String {
    use pz_pathfind::VehiclePoly;

    let mut tests = String::from("namespace ba_pz_pathfind\n");
    for (i, (x, y)) in [(-3.75, 2.25), (0.0, -0.0), (19.5, -6.0)].into_iter().enumerate() {
        let poly = VehiclePoly {
            x1: x, y1: y, x2: y, y2: x, x3: -x, y3: y, x4: x, y4: -y, z: -0.5,
        };
        let rect = poly.aabb();
        writeln!(tests, "test \"vehicle bounds {i}\" {{").unwrap();
        writeln!(tests, "    let p = VehiclePoly {{ x1: {x:?}f32, y1: {y:?}f32, x2: {y:?}f32, y2: {x:?}f32, x3: {:?}f32, y3: {y:?}f32, x4: {x:?}f32, y4: {:?}f32, z: -0.5f32 }}", -x, -y).unwrap();
        writeln!(tests, "    let rect = visibility__vehicle__VehiclePoly_aabb(p)").unwrap();
        writeln!(tests, "    assert rect.z == {} && rect.vehicle.is_none() && rect.cluster.is_none()", rect.z).unwrap();
        for (side, expected) in [
            ("left", rect.left()), ("right", rect.right()),
            ("top", rect.top()), ("bottom", rect.bottom()),
        ] {
            writeln!(tests, "    assert visibility__vehicle__VehicleRect_{side}(rect) == {expected}").unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

fn pool_reads() -> String {
    use pz_pathfind::{pool::Pool, square::Square};

    let mut tests = String::from("namespace ba_pz_pathfind\ntest \"shared pool reads\" {\n");
    let mut pool = Pool::default();
    let mut ints = Pool::default();
    tests.push_str("    let pool: Pool<Square> = Pool<Square> { items: [], free: [] }\n");
    tests.push_str("    let ints: Pool<i32> = Pool<i32> { items: [], free: [] }\n");
    for (i, x) in [-93, 0, 7, 7, 2501].into_iter().enumerate() {
        let id = pool.alloc(Square {
            x, y: -x, z: 32, bits: 1 << i, cost: i as i16, slope_dir: None,
            slope_min: -0.0, slope_max: 0.5,
        });
        let int_id = ints.alloc(x);
        writeln!(tests, "    let s{i} = Square {{ x: {x}, y: {}, z: 32, bits: {}u64, cost: {i}, slope_dir: .None, slope_min: -0.0f32, slope_max: 0.5f32 }}", -x, 1 << i).unwrap();
        writeln!(tests, "    let slot{i} = pool__Pool_T__alloc<Square>(mut pool, move s{i})\n    let id{i} = Id<BaMarker_Square> {{ raw: slot{i}.raw, _marker: () }}").unwrap();
        writeln!(tests, "    assert id{i}.raw == {}u32", id.raw()).unwrap();
        writeln!(tests, "    let int{i} = pool__Pool_T__alloc<i32>(mut ints, {x})").unwrap();
        for (method, expected, scalar) in [
            ("get", pool.get(id), *ints.get(int_id)),
            ("index", &pool[id], ints[int_id]),
        ] {
            writeln!(tests, "    let {method}{i} = pool__Pool_T__{method}__square__Square(pool, id{i})").unwrap();
            writeln!(tests, "    assert {method}{i}.x == {} && {method}{i}.bits == {}u64", expected.x, expected.bits).unwrap();
            writeln!(tests, "    assert {method}{i}.slope_min.to_bits() == {}u32", expected.slope_min.to_bits()).unwrap();
            writeln!(tests, "    assert pool__Pool_T__{method}<i32>(ints, int{i}.clone()) == {scalar}").unwrap();
        }
        pool[id].x += 10;
        writeln!(tests, "    pool.items[{i}].x += 10").unwrap();
        writeln!(tests, "    assert pool__Pool_T__index__square__Square(pool, id{i}).x == {}", pool[id].x).unwrap();
    }
    tests.push_str("}\n");
    tests
}

fn floor_items() -> String {
    use pz_inventory::{InventoryItem, ItemClass, ItemTemplate, SavedItem};
    use pz_world::floor_item::FloorItem;
    let template = Rc::new(ItemTemplate::new(ItemClass::Normal, "Base", "Spoon"));
    let live = InventoryItem::create(template, 0);
    let mut tests = String::from("namespace ba_pz_world\n");
    for (tag, item) in [
        FloorItem::from_saved(SavedItem::Item(Box::new(live))),
        FloorItem::null(),
        FloorItem::from_saved(SavedItem::Raw(vec![1, 2, 3])),
    ].into_iter().enumerate() {
        writeln!(tests, "test \"floor item {tag}\" {{").unwrap();
        writeln!(tests, "    let item = FloorItemView {{ payload: {tag}u64 }}").unwrap();
        writeln!(tests, "    assert floor_item__FloorItem_is_null(item) == {}", item.is_null()).unwrap();
        writeln!(tests, "    assert floor_item__FloorItem_is_raw(item) == {}", item.is_raw()).unwrap();
        tests.push_str("}\n");
    }
    tests
}

fn track_times(types: &str) -> String {
    use pz_anim::{AnimClip, AnimationTrack};

    let mut tests = String::from("namespace ba_pz_anim\n");
    let float = |f: f32| format!("f32.from_bits({}u32)", f.to_bits());
    for (i, duration) in [
        None,
        Some(6.0),
        Some(-0.0),
        Some(12.0),
        Some(f32::from_bits(0x7fc01234)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut track = AnimationTrack::new(17);
        track.current_clip =
            duration.map(|d| Rc::new(AnimClip::new("è", d, vec![], vec![], false, i == 3)));
        track.ragdoll_max_time = 4.5;
        track.reverse = i % 2 == 1;
        track.set_current_time_value(1.25);
        track.set_previous_time_value(-0.0);
        let present = track.current_clip.as_ref();
        let slot = |s: Option<String>| s.map_or(".None".into(), |x| format!(".Some({x})"));
        let snapshot = view_record(
            types,
            "AnimationTrackView",
            &[
                ("id", "17u32".into()),
                ("current_clip", slot(present.map(|_| "()".into()))),
                (
                    "baShared_3_1",
                    slot(present.map(|c| c.is_ragdoll.to_string())),
                ),
                ("baShared_3_3", slot(present.map(|c| float(c.duration)))),
                ("reverse", track.reverse.to_string()),
                ("current_time_value", float(track.current_time_value())),
                ("previous_time_value", float(track.previous_time_value())),
                ("ragdoll_max_time", float(track.ragdoll_max_time)),
                ("pose_adjustments", "Map.new()".into()),
                ("deferred_bone_axis", ".Y".into()),
            ],
        );
        writeln!(
            tests,
            "test \"optional shared clip {i}\" {{\n    let track = {snapshot}"
        )
        .unwrap();
        writeln!(
            tests,
            "    assert track__AnimationTrack_has_clip(track) == {}",
            track.has_clip()
        )
        .unwrap();
        writeln!(
            tests,
            "    assert track__AnimationTrack_is_ragdoll(track) == {}",
            track.is_ragdoll()
        )
        .unwrap();
        for (name, value) in [
            ("get_duration", track.get_duration()),
            ("current_track_time", track.current_track_time()),
            ("previous_track_time", track.previous_track_time()),
            ("previous_animation_time", track.previous_animation_time()),
        ] {
            writeln!(
                tests,
                "    assert track__AnimationTrack_{name}(track).to_bits() == {}u32",
                value.to_bits()
            )
            .unwrap();
        }
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn shared_animation(types: &str) -> String {
    use pz_anim::AnimationPlayer;
    use pz_model::SkinningData;

    let mut data = SkinningData::default();
    data.skeleton_hierarchy.push(-1);
    data.bone_indices.insert("Spína".into(), 0);
    let mut offset = [[0.0f32; 4]; 4];
    for (i, row) in offset.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    offset[3][0] = -2.5;
    data.bone_offset.push(offset);
    let data = Rc::new(data);
    let player = AnimationPlayer::new(data.clone());
    assert!(Rc::ptr_eq(player.skinning_data(), &data));
    let mut alternate = player.skeleton().as_ref().clone();
    alternate.bone_offset[0].m03 = 7.25;
    assert_ne!(player.palette(), player.palette_for(&alternate));

    let matrix = |translation: &str| {
        view_record(types, "Matrix4f", &[
            ("m00", "1.0f32".into()), ("m11", "1.0f32".into()),
            ("m22", "1.0f32".into()), ("m33", "1.0f32".into()),
            ("m03", translation.into()),
        ])
    };
    let snapshot = view_record(types, "AnimationPlayerView", &[
        ("skinning", "move skin".into()),
        ("skeleton", "move skeleton".into()),
        ("model_transforms", format!("[{}]", matrix("0.0f32"))),
    ]);
    let mut tests = format!(r#"namespace ba_pz_anim
test "shared skinning data and skeleton lookup" {{
    let indices: Map<str, i32> = Map.new()
    indices.insert("Spína", 0)
    let skin = ba_pz_model.SkinningData {{
        bind_pose: [], inverse_bind_pose: [], bone_offset: [{offset:?}],
        skeleton_hierarchy: [-1], bone_indices: indices.clone(), animation_clips: Map.new()
    }}
    let skeleton = Skeleton {{
        bones: [SkinningBone {{ name: .Some("Spína"), index: 0u64, parent: .None, children: [] }}],
        root_bones: [0u64], bone_indices: move indices, bind_pose: [], inverse_bind_pose: [],
        bone_offset: [{}]
    }}
    let player = {snapshot}
    let mesh = player__AnimationPlayer_skinning_data(player)
    let bones = player__AnimationPlayer_skeleton(player)
    let alternate = bones.clone()
    alternate.bone_offset[0].m03 = 7.25f32
    assert mesh.skeleton_hierarchy.len() == {}u64
    assert bones.bones.len() == {}u64
"#, matrix("-2.5f32"), data.num_bones(), player.skeleton().num_bones());
    for name in ["Spína", "spína", "", "absent"] {
        writeln!(tests, "    assert player__AnimationPlayer_skinning_bone_index(player, {name:?}, -23) == {}",
            player.skinning_bone_index(name, -23)).unwrap();
    }
    for (name, expression, values) in [
        ("palette", "player__AnimationPlayer_palette(player)", player.palette()),
        ("other", "player__AnimationPlayer_palette_for(player, alternate)", player.palette_for(&alternate)),
    ] {
        writeln!(tests, "    let {name} = {expression}").unwrap();
        writeln!(tests, "    assert {name}.len() == {}u64", values.len()).unwrap();
        for (i, row) in values[0].iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                writeln!(tests, "    assert {name}[0][{i}][{j}].to_bits() == {}u32", v.to_bits()).unwrap();
            }
        }
    }
    tests.push_str("}\n");
    tests
}

fn shared_skeleton() -> String {
    use pz_bullet::bt::linear_math::Transform;
    use pz_bullet::pz::ragdoll_skeleton::{Skeleton, SkeletonPose};
    use std::sync::Arc;

    let mut bind = Transform::IDENTITY;
    bind.origin.x = -2.5;
    let skeleton = Arc::new(Skeleton {
        bind: vec![bind],
        inverse_absolute: Vec::new(),
        num_bones: 1,
        bones: Vec::new(),
    });
    let mut pose = SkeletonPose::new(skeleton.clone());
    let other = SkeletonPose::new(skeleton.clone());
    assert!(Arc::ptr_eq(&pose.skeleton, &other.skeleton));
    let mut tests = String::from(r#"namespace ba_pz_bullet
test "independent poses sharing an immutable skeleton" {
    let x = bt__linear_math__Vec3_new(1.0, 0.0, 0.0)
    let y = bt__linear_math__Vec3_new(0.0, 1.0, 0.0)
    let z = bt__linear_math__Vec3_new(0.0, 0.0, 1.0)
    let bind = Transform { basis: Mat3 { el: [x, y, z] }, origin: bt__linear_math__Vec3_new(-2.5, 0.0, 0.0) }
    let skeleton = Skeleton { bind: [bind], inverse_absolute: [], num_bones: 1, bones: [] }
    let pose = pz__ragdoll_skeleton__SkeletonPose_new(skeleton.clone())
    let other = pz__ragdoll_skeleton__SkeletonPose_new(skeleton)
"#);
    writeln!(tests, "    assert pz__ragdoll_skeleton__SkeletonPose_num_bones(pose) == {}", pose.num_bones()).unwrap();
    pose.pose[0].origin.x = 4.0;
    tests.push_str("    pose.pose[0].origin.x = 4.0\n");
    for reset in [false, true] {
        if reset {
            pose.reset_bone_transforms();
            tests.push_str("    pz__ragdoll_skeleton__SkeletonPose_reset_bone_transforms(mut pose)\n");
        }
        pose.update_bone_pose_relative(0);
        tests.push_str("    pz__ragdoll_skeleton__SkeletonPose_update_bone_pose_relative(mut pose, 0)\n");
        for (field, expected) in [
            ("pose.relative", pose.relative[0]),
            ("pose.pose", pose.pose[0]),
            ("other.pose", other.pose[0]),
            ("other.skeleton.bind", skeleton.bind[0]),
        ] {
            writeln!(tests, "    assert {field}[0].origin.x.to_bits() == {}u64", expected.origin.x.to_bits()).unwrap();
        }
    }
    tests.push_str("}\n");
    tests
}

fn native_math() -> String {
    use pz_bullet::bt::linear_math::{
        bt_acos, bt_asin, bt_atan2, bt_cos, bt_fmod, bt_normalize_angle, bt_pow, bt_sin, bt_sincos,
    };

    let mut tests = String::from("namespace ba_pz_bullet\n");
    let inputs = [
        (-0.0, 3.0),
        (0.0, -1.0),
        (-1.25, 2.0),
        (0.375, -0.25),
        (std::f64::consts::PI, 0.0),
        (-9.75, 0.5),
        (f64::from_bits(1), f64::MIN_POSITIVE),
        (f64::INFINITY, 2.0),
        (f64::from_bits(0x7ff8_0000_0000_0042), 1.5),
    ];
    for (case, (x, y)) in inputs.into_iter().enumerate() {
        writeln!(tests, "test \"platform math {case}\" {{\n    provide {{ BaFfi }} {{").unwrap();
        writeln!(tests, "        let x = f64.from_bits({}u64)", x.to_bits()).unwrap();
        writeln!(tests, "        let y = f64.from_bits({}u64)", y.to_bits()).unwrap();
        for (call, expected) in [
            ("bt_sin(x)", bt_sin(x)),
            ("bt_cos(x)", bt_cos(x)),
            ("bt_acos(x)", bt_acos(x)),
            ("bt_asin(x)", bt_asin(x)),
            ("bt_normalize_angle(x)", bt_normalize_angle(x)),
            ("bt_atan2(x, y)", bt_atan2(x, y)),
            ("bt_fmod(x, y)", bt_fmod(x, y)),
            ("bt_pow(x, y)", bt_pow(x, y)),
        ] {
            writeln!(tests, "        assert {call}.to_bits() == {}u64", expected.to_bits()).unwrap();
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            let (s, c) = bt_sincos(x);
            writeln!(tests, "        let (s, c) = bt_sincos(x)").unwrap();
            writeln!(tests, "        assert s.to_bits() == {}u64", s.to_bits()).unwrap();
            writeln!(tests, "        assert c.to_bits() == {}u64", c.to_bits()).unwrap();
        }
        tests.push_str("    }\n}\n");
    }
    tests
}

fn texture_regions() -> String {
    let mut code = String::from("namespace ba_pz_render\n");
    for index in 0..2 {
        let sky = pz_render::skybox_texture(index);
        let mut texture = pz_render::weather_fx_texture(index, 37, 29);
        writeln!(code, "test \"shared texture names and regions {index}\" {{").unwrap();
        writeln!(code, "    let sky = skybox_texture({index})").unwrap();
        writeln!(code, "    assert sky.name == {:?}", sky.name).unwrap();
        writeln!(code, "    assert sky.id.unwrap_or(0) == {}u32", sky.id.unwrap()).unwrap();
        writeln!(code, "    let tex = weather_fx_texture({index}, 37, 29)").unwrap();
        for (x, y, w, h) in [(1, 4, 11, 15), (-1, 0, 3, 1), (30, 12, 10, 26), (37, 29, 48, 43)] {
            texture.set_region(x, y, w, h);
            writeln!(code, "    Texture_set_region(mut tex, {x}, {y}, {w}, {h})").unwrap();
            writeln!(code, "    assert tex.name == {:?}", texture.name).unwrap();
            writeln!(code, "    assert Texture_width_orig(tex) == {}", texture.width_orig()).unwrap();
            writeln!(code, "    assert Texture_height_orig(tex) == {}", texture.height_orig()).unwrap();
            for (field, value) in [
                ("x_start", texture.x_start), ("y_start", texture.y_start),
                ("x_end", texture.x_end), ("y_end", texture.y_end),
            ] {
                writeln!(code, "    assert tex.{field}.to_bits() == {}u32", value.to_bits()).unwrap();
            }
            for (i, value) in texture.uv.iter().enumerate() {
                writeln!(code, "    assert tex.uv[{i}].to_bits() == {}u32", value.to_bits()).unwrap();
            }
        }
        code.push_str("}\n");
    }
    code
}

#[cfg(unix)]
fn model_paths() -> String {
    use pz_model::assets::{AssetKind, MediaIndex, resolve_model_file};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let mut out = String::from("namespace ba_pz_model\n");
    for (i, (key, raw, path, kind)) in [
        ("media/models_x/hat.fbx", "HAT.FBX", &b"model/\xff.fbx"[..], AssetKind::Mesh),
        ("media/anims_x/walk.glb", "walk.glb", b"\xf0\x90.glb", AssetKind::Animation),
        ("media/models_x/tool.x", "tool.x", "猫.x".as_bytes(), AssetKind::Mesh),
        ("media/a.txt", "media/a.txt", b"a.txt", AssetKind::Mesh),
        ("media/models_x/a.fbx", "unknown", b"a.fbx", AssetKind::Mesh),
    ].into_iter().enumerate() {
        let file = std::ffi::OsString::from_vec(path.to_vec()).into();
        let index = MediaIndex::from_files([(key.into(), file)]);
        writeln!(out, "test \"model path {i}\" {{").unwrap();
        writeln!(out, "    let files: Map<str, Ext_std__path__PathBuf> = Map.new()").unwrap();
        writeln!(out, "    files.insert({key:?}, Ext_std__path__PathBuf {{ encoded: {path:?} }})").unwrap();
        writeln!(out, "    let found = resolve_model_file(MediaIndex {{ files: files }}, {raw:?}, AssetKind.{kind:?})").unwrap();
        match resolve_model_file(&index, raw, kind) {
            Some((value, format)) => {
                writeln!(out, "    let expected: Vec<u8> = {:?}", value.as_os_str().as_bytes()).unwrap();
                writeln!(out, "    assert match found {{ .Some(p) => p.0.encoded == expected && (p.1 is .{format:?}), .None => false }}").unwrap();
            }
            None => writeln!(out, "    assert found.is_none()").unwrap(),
        }
        writeln!(out, "}}").unwrap();
    }
    out
}

#[cfg(unix)]
fn save_paths() -> (String, String, String) {
    use pz_lua_api::global_objects_save::file_name;
    use pz_world::save::chunk_file::chunk_path;
    use std::os::unix::ffi::OsStrExt;

    let mut chunks = String::from("namespace ba_pz_world\ntest \"chunk paths\" {\n");
    let mut objects = String::from("namespace ba_pz_lua_api\ntest \"object paths\" {\n");
    let mut controllers = String::from("namespace ba_pz_input\ntest \"controller paths\" {\n");
    let slots = [".None"; 16].join(", ");
    let cases: &[(&[u8], i32, i32, &str)] = &[
        (b"", 0, -1, ""),
        (b"/", i32::MIN, i32::MAX, "abc"),
        (b"./save//", -17, -8, "cat/猫"),
        (b"\xff/\x80", 1, 2, "x/y"),
        (b"relative", 1, -2, "/absolute"),
    ];
    for (i, &(bytes, x, y, name)) in cases.iter().enumerate() {
        let dir = Path::new(std::ffi::OsStr::from_bytes(bytes));
        // config_path is private. Use the same two Rust Path joins as a reference.
        let expected = dir.join("joypads").join(format!("{name}.config"));
        writeln!(controllers, "    let manager{i} = JoypadManager {{ joypads: [.None, .None, .None, .None], by_controller: [{slots}], list: [], active_guids: Set.new(), cache_dir: Ext_std__path__PathBuf {{ encoded: {bytes:?} }} }}").unwrap();
        writeln!(controllers, "    let path{i} = controller__JoypadManager_config_path(manager{i}, {name:?})").unwrap();
        writeln!(controllers, "    let expected{i}: Vec<u8> = {:?}", expected.as_os_str().as_bytes()).unwrap();
        writeln!(controllers, "    assert path{i}.encoded == expected{i}").unwrap();
        for (test, call, result) in [
            (&mut chunks, format!("chunk_path(dir{i}, {x}, {y})"), chunk_path(dir, x, y)),
            (&mut objects, format!("file_name(dir{i}, {name:?})"), file_name(dir, name)),
        ] {
            writeln!(test, "    let dir{i} = Ext_std__path__Path {{ encoded: {bytes:?} }}").unwrap();
            writeln!(test, "    let path{i} = {call}").unwrap();
            let expected = result.as_os_str().as_bytes();
            writeln!(test, "    assert path{i}.encoded.len() == {}", expected.len()).unwrap();
            for (j, byte) in expected.iter().enumerate() {
                writeln!(test, "    assert path{i}.encoded[{j}] == {byte}").unwrap();
            }
        }
    }
    (chunks + "}\n", objects + "}\n", controllers + "}\n")
}

fn virtual_context() -> String {
    use pz_characters::character::context::SimContext;

    struct Context(f64);
    impl SimContext for Context {
        fn world_age_hours(&self) -> f64 { self.0 }
        fn is_listener_in_range(&self, x: f32, y: f32, range: f32) -> bool {
            x - y < range
        }
        fn rand_next_range(&self, min: i32, max: i32) -> i32 { max - min }
        fn rand_next(&self, max: i32) -> i32 { max - 1 }
    }
    let mut tests = String::from("namespace ba_pz_characters\ntest \"bound simulation methods\" {\n");
    for bits in [0, (-0.0f64).to_bits(), 0x7ff8000012345678, 12.5f64.to_bits()] {
        let ctx: &dyn SimContext = &Context(f64::from_bits(bits));
        writeln!(tests, "    assert ba_pz_lua_api.bind_character_sim__CallContext_world_age_hours(|| f64.from_bits({bits}u64)).to_bits() == {}u64", ctx.world_age_hours().to_bits()).unwrap();
    }
    let ctx: &dyn SimContext = &Context(0.0);
    for (x, y, range) in [(3.0, 1.0, 2.0), (-1.0, 3.0, 1.0), (1.0, 3.0, -3.0)] {
        writeln!(tests, "    assert ba_pz_lua_api.bind_character_sim__CallContext_is_listener_in_range(|x, y, r| x - y < r, {x:?}, {y:?}, {range:?}) == {}", ctx.is_listener_in_range(x, y, range)).unwrap();
    }
    for (lo, hi) in [(-10, 1), (5, 13)] {
        writeln!(tests, "    assert ba_pz_lua_api.bind_character_sim__CallContext_rand_next_range(|lo, hi| hi - lo, {lo}, {hi}) == {}", ctx.rand_next_range(lo, hi)).unwrap();
        writeln!(tests, "    assert next_bool<u32>(|n| n - 1, {hi}) == {}", ctx.rand_next(hi) == 0).unwrap();
    }
    let samples = [5, 2, -7];
    let selected = samples[ctx.rand_next(samples.len() as i32) as usize];
    writeln!(tests, "    let values = Vec<i32>.new()").unwrap();
    writeln!(tests, "    assert pick_random<i32, u64>(values[..], |n| 1 / n).is_none()").unwrap();
    for value in samples {
        writeln!(tests, "    values.push({value})").unwrap();
    }
    writeln!(tests, "    assert pick_random<i32, u64>(values[..], |n| n - 1).unwrap_or(0) == {selected}").unwrap();
    for time in [0.0f32, 11.999, 12.0, 23.75, -0.25] {
        let seconds = ((time * 3600.0) as f64).floor();
        let hour = (seconds / 3600.0).floor() as i32;
        writeln!(tests, "    assert character__animal__CtxClock_____hour(|| {time:?}f32) == {hour}").unwrap();
    }
    tests + "}\n"
}

fn dynamic_random() -> String {
    use pz_lua_api::item_picker::loot_zombie_intensity;

    let mut tests = String::from("namespace ba_pz_lua_api\ntest \"loot intensity callback order\" {\n");
    for (i, (intensity, disabled, draw)) in [
        (0, false, 0), (0, false, 1), (1, false, 299), (127, false, 5),
        (255, false, 10), (255, false, 11), (255, true, 299),
    ].into_iter().enumerate() {
        let mut calls = Vec::new();
        let result = loot_zombie_intensity(intensity, disabled, &mut |bound| {
            calls.push(bound);
            draw
        });
        assert_eq!(calls.len(), 1);
        writeln!(tests, "    let calls{i} = 0i32").unwrap();
        writeln!(tests, "    let result{i} = loot_zombie_intensity({intensity}u8, {disabled}, |bound| {{ assert bound == {}; calls{i} += 1; {draw} }})", calls[0]).unwrap();
        writeln!(tests, "    assert result{i}.to_bits() == {}u32", result.to_bits()).unwrap();
        writeln!(tests, "    assert calls{i} == {}", calls.len()).unwrap();
    }
    tests + "}\n"
}

fn migration_draws() -> String {
    use pz_animals::migration::{MigrationGroupDefinitions, MigrationGroupDefinitionsGrouped};
    use pz_world::GameRand;

    struct Draw { value: i32, bounds: Vec<i32> }
    impl GameRand for Draw {
        fn next(&mut self, max: i32) -> i32 {
            self.bounds.push(max);
            self.value
        }
    }

    let mut out = String::from("namespace ba_pz_animals\n");
    for (i, (count, draw)) in [(None, 0), (Some(0), 0), (Some(2), 0), (Some(2), 3), (Some(2), 4), (Some(2), 7)].into_iter().enumerate() {
        let mut defs = MigrationGroupDefinitions::default();
        let mut rand = Draw { value: draw, bounds: Vec::new() };
        writeln!(out, "test \"migration group {i}\" {{").unwrap();
        writeln!(out, "    let defs = migration__MigrationGroupDefinitions_default()").unwrap();
        if let Some(n) = count {
            let mut groups = Vec::new();
            let mut fields = Vec::new();
            for (name, chance) in [("cat", 3), ("鹿", 5)].into_iter().take(n) {
                groups.push(MigrationGroupDefinitionsGrouped { animal: Some(name.into()), chance });
                fields.push(format!("MigrationGroupDefinitionsGrouped {{ animal: .Some({name:?}), chance: {chance} }}"));
            }
            defs.group = Some(groups);
            writeln!(out, "    defs.group = .Some([{}])", fields.join(", ")).unwrap();
        }
        let result = defs.pick_group(&mut rand);
        writeln!(out, "    let bounds: Vec<i32> = []").unwrap();
        writeln!(out, "    let pick = migration__MigrationGroupDefinitions_pick_group(defs, |max| {{ bounds.push(max); {draw} }})").unwrap();
        writeln!(out, "    let expected: Vec<i32> = {:?}", rand.bounds).unwrap();
        writeln!(out, "    assert bounds == expected").unwrap();
        match result {
            None => writeln!(out, "    assert pick.is_none()"),
            Some(g) => writeln!(out, "    assert match pick {{ .Some(group) => group.chance == {} && group.animal.unwrap_or(\"\") == {:?}, .None => false }}", g.chance, g.animal.as_deref().unwrap()),
        }.unwrap();
        writeln!(out, "}}").unwrap();
    }
    out
}

fn animal_genes() -> String {
    use pz_animals::genome::AnimalGene;
    use pz_world::GameRand;

    #[derive(Default)]
    struct Draws(Vec<i32>);
    impl GameRand for Draws {
        fn next(&mut self, max: i32) -> i32 {
            self.0.push(max);
            max - 1
        }
    }

    let mut tests = String::from("namespace ba_pz_animals\n");
    for first in [false, true] {
        for second in [false, true] {
            let mut draws = Draws::default();
            let mut gene = AnimalGene::new(&mut draws);
            gene.allele1.dominant = first;
            gene.allele2.dominant = second;
            gene.init_used_gene(&mut draws);
            writeln!(tests, r#"test "dominance {first} {second}" {{
    let calls = Vec<i32>.new()
    let gene = genome__AnimalGene_new(|n| {{ calls.push(n); n - 1 }})
    gene.allele1.dominant = {first}
    gene.allele2.dominant = {second}
    genome__AnimalGene_init_used_gene(mut gene, |n| {{ calls.push(n); n - 1 }})
    assert gene.id == {}
    assert gene.allele1.used == {}
    assert gene.allele2.used == {}
    assert calls.len() == {}u64"#,
                gene.id, gene.allele1.used, gene.allele2.used, draws.0.len()).unwrap();
            for (index, bound) in draws.0.iter().enumerate() {
                writeln!(tests, "    assert calls[{index}u64] == {bound}").unwrap();
            }
            tests.push_str("}\n");
        }
    }
    tests.push_str(r#"test "generic selection" {
    let items = Vec<i32>.new()
    assert pick_random<i32>(items[..], |n| 1 / n).is_none()
    items.push(-3)
    items.push(17)
    assert pick_random<i32>(items[..], |n| n - 1).unwrap_or(0) == 17
}
"#);
    tests
}

fn static_states() -> String {
    use pz_characters::character::states::{animal::AnimalAlertedState, idle, player, zombie};

    let mut tests = String::from("namespace ba_pz_characters\ntest \"static state objects\" {\n");
    for (i, (state, getter, methods)) in [
        (idle::instance::<u32>(), "instance_2", "idle__IdleState"),
        (player::aim::<u32>(), "aim", "player__PlayerAimState"),
        (AnimalAlertedState::instance::<u32>(), "character__states__animal__AnimalAlertedState_instance", "animal__AnimalAlertedState"),
    ].into_iter().enumerate() {
        let flags = state.sync_flags();
        writeln!(tests, "    let state{i} = {getter}<u32>()").unwrap();
        writeln!(tests, "    assert state{i}.slot == {getter}<i64>().slot").unwrap();
        writeln!(tests, "    assert character__states__{methods}_id<u32>(state{i}.value).field0 == {:?}", state.id().0).unwrap();
        writeln!(tests, "    let sync{i} = character__states__{methods}_sync_flags<u32>(state{i}.value)").unwrap();
        writeln!(tests, "    assert sync{i}.on_enter == {}", flags.on_enter).unwrap();
        writeln!(tests, "    assert sync{i}.on_exit == {}", flags.on_exit).unwrap();
        writeln!(tests, "    assert sync{i}.on_square == {}", flags.on_square).unwrap();
        writeln!(tests, "    assert sync{i}.in_idle == {}", flags.in_idle).unwrap();
    }
    let zombie = zombie::idle::<u32>();
    // The workspace exports zombie::idle as idle in ba_pz_characters.
    writeln!(tests, "    let z = idle<u32>()").unwrap();
    writeln!(tests, "    assert z.slot == idle<i64>().slot").unwrap();
    writeln!(tests, "    assert z.slot != state0.slot").unwrap();
    writeln!(tests, "    assert character__states__zombie__ZombieIdleState_id<u32>(z.value).field0 == {:?}", zombie.id().0).unwrap();
    tests + "}\n"
}

fn java_primitive_reads() -> String {
    use pz_kahlua::java_io::JavaReader;
    let mut code = String::from("namespace ba_pz_kahlua\n");
    let method = "java_io__JavaReader__a__";
    let mut bytes = Vec::new();
    bytes.extend((-128i8).to_be_bytes());
    bytes.extend((-32257i16).to_be_bytes());
    bytes.extend(65111u16.to_be_bytes());
    bytes.extend((-2147483647i32).to_be_bytes());
    bytes.extend((-9223372036854775807i64).to_be_bytes());
    bytes.extend(0x7fc12345u32.to_be_bytes());
    bytes.extend((-0.0f64).to_be_bytes());
    bytes.push(0xff);
    bytes.push(0);
    for limit in [0, 2, 6, 15, 22, bytes.len()] {
        let mut reader = JavaReader::with_limit(&bytes, limit).unwrap();
        writeln!(code, "test \"big endian reads with limit {limit}\" {{").unwrap();
        writeln!(code, "    let reader = {method}new({bytes:?})").unwrap();
        writeln!(code, "    assert match (try {method}set_limit(mut reader, {limit})) {{ .Ok(_) => true, _ => false }}").unwrap();
        macro_rules! read {
            ($get:ident, $predicate:expr) => {{
                let result = reader.$get();
                let name = stringify!($get);
                let cases = match result {
                    Ok(v) => format!(".Ok(v) => {}", ($predicate)(v)),
                    Err(err) => {
                        assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
                        format!(".Err(e) => e.value.message == {:?} && (match e.value.kind {{ .UnexpectedEof => true, _ => false }})", err.to_string())
                    }
                };
                writeln!(code, "    assert match (try {method}{name}(mut reader)) {{ {cases}, _ => false }}").unwrap();
                writeln!(code, "    assert {method}position(reader) == {}", reader.position()).unwrap();
                writeln!(code, "    assert {method}remaining(reader) == {}", reader.remaining()).unwrap();
            }};
        }
        read!(get_i8, |v: i8| format!("v.to_i64() == {v}i64"));
        read!(get_i16, |v: i16| format!("v == {v}i16"));
        read!(get_u16, |v: u16| format!("v == {v}u16"));
        read!(get_i32, |v: i32| format!("v == {v}i32"));
        read!(get_i64, |v: i64| format!("v == {v}i64"));
        read!(get_f32, |v: f32| format!("v.to_bits() == {}u32", v.to_bits()));
        read!(get_f64, |v: f64| format!("v.to_bits() == {}u64", v.to_bits()));
        read!(get_bool, |v: bool| format!("v == {v}"));
        read!(get_bool, |v: bool| format!("v == {v}"));
        writeln!(code, "}}").unwrap();
    }
    code
}

fn unicode_readers() -> (String, String, String) {
    use pz_classfile::class::decode_modified_utf8;
    use pz_lua_api::bind_misc::split_string;
    use pz_sqlite::{TextEncoding, Value, record::decode_record};

    let mut class = String::from("namespace ba_pz_classfile\n");
    for (i, input) in [
        &[][..], b"a\xc0\x80b", b"\xed\xa0\xbd\xed\xb8\x80", b"\xed\xb8\x80",
        b"\xed\xa0\xbdA", b"\xe0\x81", b"\xf0\x90\x80\x80",
    ].into_iter().enumerate() {
        writeln!(class, "test \"modified UTF-8 {i}\" {{").unwrap();
        writeln!(class, "    let bytes: Vec<u8> = {input:?}").unwrap();
        let call = "try decode_modified_utf8(bytes[..])";
        match decode_modified_utf8(input) {
            Ok(value) => writeln!(class, "    assert match ({call}) {{ .Ok(s) => s == \"{}\", _ => false }}", value.escape_unicode()),
            Err(pz_classfile::Error::BadUtf8) => writeln!(class, "    assert match ({call}) {{ .Err(e) => e.value is .BadUtf8, _ => false }}"),
            Err(error) => panic!("{error:?}"),
        }.unwrap();
        writeln!(class, "}}").unwrap();
    }

    let mut lua = String::from("namespace ba_pz_lua_api\n");
    for (i, (text, limit)) in [
        ("", 0), ("A𐀀B", 2), ("A𐀀B", 3), ("abc def", 4), ("x,yz", 2), ("é猫", 8),
    ].into_iter().enumerate() {
        let (first, rest) = split_string(Some(text), limit);
        writeln!(lua, "test \"UTF-16 split {i}\" {{").unwrap();
        writeln!(lua, "    let parts = split_string(Option<str>.Some({text:?}), {limit})").unwrap();
        writeln!(lua, "    assert parts.0 == \"{}\"", first.escape_unicode()).unwrap();
        writeln!(lua, "    assert parts.1 == \"{}\"", rest.escape_unicode()).unwrap();
        writeln!(lua, "}}").unwrap();
    }

    let mut sqlite = String::from("namespace ba_pz_sqlite\n");
    for enc in [TextEncoding::Utf16le, TextEncoding::Utf16be] {
        for (i, units) in [
            &[0x41u16, 0, 0xfffd][..], &[0xd83d, 0xde00], &[0xd801, 0xd800, 0xdc00, 0xdcff],
        ].into_iter().enumerate() {
            // Two-byte record header with one variable-width text column.
            let mut bytes = vec![2, 13 + 4 * units.len() as u8];
            for unit in units {
                bytes.extend(if enc == TextEncoding::Utf16le { unit.to_le_bytes() } else { unit.to_be_bytes() });
            }
            let values = decode_record(&bytes, enc).unwrap();
            let [Value::Text(text)] = values.as_slice() else { panic!("expected one text field") };
            writeln!(sqlite, "test \"SQLite {enc:?} {i}\" {{").unwrap();
            writeln!(sqlite, "    let bytes: Vec<u8> = {bytes:?}").unwrap();
            writeln!(sqlite, "    assert match (try decode_record(bytes[..], TextEncoding.{enc:?})) {{").unwrap();
            writeln!(sqlite, "        .Ok(row) => row.len() == 1 && (match row[0] {{ .Text {{ field0: s }} => s == \"{}\", _ => false }}),", text.escape_unicode()).unwrap();
            writeln!(sqlite, "        _ => false\n    }}\n}}").unwrap();
        }
    }
    (class, lua, sqlite)
}

fn json_integers() -> String {
    use pz_text::json::{JsonObject, JsonValue};

    let mut tests = String::from("namespace ba_pz_text\n");
    for (i, text) in [
        "0", "4294967297", "-4294967297", "-42.75", "1e3",
        "170141183460469231731687303715884105727",
        "-170141183460469231731687303715884105728",
        "170141183460469231731687303715884105728",
        "-170141183460469231731687303715884105729",
        "bad",
    ].into_iter().enumerate() {
        let mut object = JsonObject::default();
        object.map.insert("value".into(), JsonValue::Number(text.into()));
        object.map.insert("text".into(), JsonValue::String(text.into()));
        writeln!(tests, "test \"JSON integer {i}\" {{").unwrap();
        writeln!(tests, "    let entries: Map<str, JsonValue> = Map.new()").unwrap();
        writeln!(tests, "    entries.insert(\"value\", JsonValue.Number {{ field0: {text:?} }})").unwrap();
        writeln!(tests, "    entries.insert(\"text\", JsonValue.String {{ field0: {text:?} }})").unwrap();
        writeln!(tests, "    let obj = JsonObject {{ map: move entries }}").unwrap();
        for key in ["value", "text", "missing"] {
            let result = object.opt_int(key, 37);
            writeln!(tests, "    assert json__JsonObject_opt_int(obj, {key:?}, 37) == {result}").unwrap();
        }
        writeln!(tests, "}}").unwrap();
    }
    tests
}

fn paths_and_lua_strings() -> (String, String) {
    use pz_kahlua::value::LuaObject;
    use pz_lua_api::{bind_misc::is_valid_steam_id, bind_misc_classes::Vector2, savefile};

    let mut fs = String::from("namespace ba_pz_fs\ntest \"normalize separators\" {\n");
    let mut api = String::from("namespace ba_pz_lua_api\ntest \"file name after normalization\" {\n");
    for path in ["", "/", "///", "a/", "a//b///", "//a/b", "abc", "//𝄞/é//", "中//a/é",
                 "a\\b", "x/..//", "././"] {
        let normalized = pz_fs::jfile::normalize(path);
        let name = savefile::file_name(path);
        writeln!(fs, "    assert normalize({path:?}) == {normalized:?}").unwrap();
        writeln!(api, "    assert file_name_2({path:?}) == {name:?}").unwrap();
    }
    fs.push_str("}\n");
    api.push_str("}\ntest \"Steam ID signs and u64 bounds\" {\n");
    for id in ["", "0", "00", "-0", "-00", "+0", "+", "-", "1", "++1", "01",
               "0018446744073709551615", "18446744073709551615", "18446744073709551616",
               "-1", " 0", "7 ", "０", "𝄞", "12345678901234567890123456789"] {
        writeln!(api, "    assert is_valid_steam_id({id:?}) == {}", is_valid_steam_id(id)).unwrap();
    }
    api.push_str("}\ntest \"Vector2 formatted coordinates, length and direction\" {\n    provide { BaFfi } {\n");
    for (x, y) in [(0., 0.), (1., 0.), (0., -1.), (3., 4.), (-2.5, 3.25), (-0., 1.)] {
        let expected = Vector2::new(x, y).to_lua_string();
        let vector = format!("bind_misc_classes__Vector2_new(f32.from_bits({}u32), f32.from_bits({}u32))",
                             x.to_bits(), y.to_bits());
        writeln!(api, "        assert bind_misc_classes__Vector2_to_lua_string({vector}) == {expected:?}").unwrap();
    }
    api.push_str("    }\n}\n");
    (fs, api)
}

fn double_formats() -> (String, String) {
    use pz_core::debug::{FmtArg, java_format};
    use pz_text::{JavaArg, jfmt::{self, FormatError}};

    let mut core = String::from("namespace ba_pz_core\ntest \"hexadecimal mantissas\" {\n");
    let mut text = String::from("namespace ba_pz_text\n");
    let values = [
        0., -0., 1., 3.25, -0.125, 1.9999, std::f64::consts::PI,
        f64::MIN_POSITIVE, f64::from_bits(1), f64::MAX, f64::INFINITY, f64::NEG_INFINITY, f64::NAN,
    ];
    for (case, d) in values.into_iter().enumerate() {
        // The debug formatter handles the sign and non-finite values before calling double_to_hex.
        if d.is_finite() {
            let bits = d.abs().to_bits();
            let expected = java_format("%a", &[FmtArg::Double(d.abs())]).unwrap();
            writeln!(core, "    assert double_to_hex(f64.from_bits({bits}u64)) == {expected:?}").unwrap();
        }
        writeln!(text, "test \"double formatting {case}\" {{").unwrap();
        writeln!(text, "    let d = f64.from_bits({}u64)", d.to_bits()).unwrap();
        writeln!(text, "    assert double_to_hex_string(d) == {:?}", jfmt::double_to_hex_string(d)).unwrap();
        for fmt in ["%a", "%.3a", "%A", "%f", "%.2f", "%g", "%e", "%+016.4a", "é %a 𝄞", "%d", "%", "%2$f"] {
            let expected = match jfmt::format(fmt, &[JavaArg::Double(d)]) {
                Ok(s) => format!(".Ok(s) => s == {s:?}"),
                Err(FormatError::IllegalFormatConversion(c)) => format!(
                    ".Err(e) => match e.value {{ .IllegalFormatConversion(v) => v == {}u32, _ => false }}", c as u32
                ),
                Err(FormatError::UnknownFormatConversion(s)) => format!(
                    ".Err(e) => match e.value {{ .UnknownFormatConversion(v) => v == {s:?}, _ => false }}"
                ),
                Err(FormatError::MissingFormatArgument(s)) => format!(
                    ".Err(e) => match e.value {{ .MissingFormatArgument(v) => v == {s:?}, _ => false }}"
                ),
                Err(error) => panic!("unexpected error for {fmt}: {error:?}"),
            };
            let call = format!("format({fmt:?}, [JavaArg.Double {{ field0: d }}])");
            let assertion = format!("    assert match (try {call}) {{ {expected}, _ => false }}");
            writeln!(text, "{}", assertion.replace('$', "$$")).unwrap();
        }
        text.push_str("}\n");
    }
    core.push_str("}\n");
    (core, text)
}

mod pz_geometry;
mod pz_bytes;
mod pz_metadata;
mod pz_reads;
mod pz_writes;
mod pz_operations;
mod pz_display;
mod pz_slice_ends;
mod pz_lookup_tables;
mod pz_anim_events;
mod pz_clipper_proof;
mod pz_fall_proof;
mod pz_lighting_proof;
mod pz_action_context_proof;
mod pz_action_callers_proof;
mod pz_btree_debug;
mod pz_private_state;
mod pz_raknet_control;
mod pz_core_defaults;
mod pz_translator_credits;
mod pz_text_placeholders;
mod pz_zones;
mod pz_constructors;
mod pz_vehicle_render;
mod pz_basements;
mod pz_pass_target;
mod pz_class_names;
mod pz_lua_world_keys;
mod pz_text_manager;
mod pz_font_metrics;
mod pz_digit_escapes;
mod pz_camera_frame;
mod pz_controller_input;
fn blood_string(value: &str) -> String {
    format!("{value:?}").replace('$', "\\u{24}")
}

mod pz_anim_float_calls;
mod pz_core_float_calls;
mod pz_lua_float_calls;
mod pz_tooltip_air;
mod pz_float_text;
mod pz_input_callers;
mod pz_bullet_cone;
mod pz_bullet_impulses;
mod pz_bullet_vehicle;
mod pz_bullet_velocity;
mod pz_bullet_pose;
mod pz_bullet_transforms;
mod pz_file_names;
mod pz_hearing;
mod pz_lighting_levels;
mod pz_vehicle_chunks;
mod pz_zone_contacts;
mod pz_text_case;
mod pz_client_spawn;
mod pz_audio_guid;
mod pz_path_filters;
mod pz_option_callbacks;
#[path = "pz_worldmap.rs"]
mod worldmap_probe;

// Extract the private functions from the same checkout as the translation.
include!("numeric.rs");

fn numeric_methods(output: &Path) -> std::io::Result<()> {
    let mut tests = String::from("namespace ba_pz_input\ntest \"binding name suffixes\" {\n");
    for text in [
        "", "_", "A_0", "_-1", "A_B_+7", "É_-2", "A_ 12 ", "A_1.2", "A_2147483647",
        "A_2147483648", "中_-2147483648", "A_-2147483649", "A_--1", "key_2_3",
    ] {
        writeln!(tests, "    assert trim_trailing_number({text:?}) == {:?}", trim_trailing_number(text)).unwrap();
    }
    tests.push_str("}\n");
    std::fs::write(output.join("binding_suffix_test.blood"), tests)?;

    let mut tests = String::from("namespace ba_pz_lua_api\ntest \"Java radio division\" {\n");
    for a in [i32::MIN, -37, -1, 0, 1, 37, i32::MAX] {
        for b in [i32::MIN, -3, -1, 1, 3, i32::MAX] {
            writeln!(tests, "    assert java_div({a}, {b}) == {}", java_div(a, b)).unwrap();
        }
    }
    tests.push_str("}\n");
    std::fs::write(output.join("radio_division_test.blood"), tests)?;

    let mut tests = String::from("namespace ba_pz_vehicles\n");
    for seed in [-1, 0, 123456789, i64::MAX] {
        let rng = pz_vehicles::rand::JavaRandom::new(seed);
        writeln!(tests, "test \"bounded random draws {seed}\" {{\n    let rng = rand__JavaRandom_new({seed}i64)").unwrap();
        for bound in [1, 2, 3, 16, 31, 256, 1 << 30, (1 << 30) + 1, i32::MAX, 10] {
            writeln!(tests, "    assert rand__JavaRandom_next_int(mut rng, {bound}) == {}", rng.next_int(bound)).unwrap();
        }
        tests.push_str("}\n");
    }
    std::fs::write(output.join("bounded_random_test.blood"), tests)
}

fn cached_revision(output: &Path) -> std::io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_core/mod.blood"))?;
    let state = view_record(&types, "CoreView", &[]);
    let mut tests = String::from("namespace ba_pz_core\n");
    for first in ["git_sha", "git_revision"] {
        let mut core = pz_core::core::Core::new();
        writeln!(tests, "test \"cache {first} first\" {{\n    let core = {state}").unwrap();
        let mut sha = false;
        let mut revision = false;
        for method in [first, first, "git_revision", "git_sha"] {
            let (field, expected) = if method == "git_sha" {
                sha = true;
                ("git_sha", core.get_git_sha())
            } else {
                revision = true;
                ("git_revision_string", core.get_git_revision())
            };
            writeln!(tests, "    assert core__Core_get_{method}(mut core) == {expected:?}").unwrap();
            writeln!(tests, "    assert match core.{field} {{ .Some(text) => text == {expected:?}, .None => false }}").unwrap();
            writeln!(tests, "    assert core.git_sha.is_some() == {sha}").unwrap();
            writeln!(tests, "    assert core.git_revision_string.is_some() == {revision}").unwrap();
        }
        tests.push_str("}\n");
    }
    std::fs::write(output.join("cached_revision_test.blood"), tests)
}

fn optional_vectors(output: &Path) -> std::io::Result<()> {
    use pz_scripts::objects::entity::components::crafting::CraftRecipe;
    use pz_scripts::objects::recipes::{Fixing, Recipe};
    use pz_scripts::{ScriptManager, ScriptObject};
    use pz_server_settings::ServerSettings;

    let types = std::fs::read_to_string(output.join("pz_scripts/mod.blood"))?;
    let base = |kind: &str| view_record(&types, "BaseScriptObjectView", &[
        ("script_object_type", format!(".{kind}")),
        ("script_version", "-1i64".into()),
        ("enabled", "true".into()),
    ]);
    let recipe = view_record(&types, "RecipeView", &[("base", base("Recipe"))]);
    let craft = view_record(&types, "CraftRecipeView", &[
        ("base", base("CraftRecipe")),
        ("lua_calls", "[.None, .None, .None, .None, .None]".into()),
    ]);
    let mut tests = format!("namespace ba_pz_scripts\ntest \"required skills\" {{\n    let recipe = {recipe}\n    let craft = {craft}\n");
    let mut recipe = Recipe::new();
    let mut craft = CraftRecipe::new();
    for (perk, level) in [("Woodwork", 1), ("Électricité", 0), ("Woodwork", -1)] {
        recipe.add_required_skill(perk, level);
        craft.add_required_skill(perk, level);
        writeln!(tests, "    objects__recipes__recipe__Recipe_add_required_skill(mut recipe, {perk:?}, {level})").unwrap();
        writeln!(tests, "    objects__entity__components__crafting__craft_recipe__CraftRecipe_add_required_skill(mut craft, {perk:?}, {level})").unwrap();
        for (owner, count) in [("recipe", recipe.required_skill_count()), ("craft", craft.required_skill_count())] {
            writeln!(tests, "    assert match {owner}.skill_required {{ .Some(v) => v.len() == {count}, .None => false }}").unwrap();
            for i in 0..count {
                let (name, value) = if owner == "recipe" {
                    let skill = recipe.required_skill(i as i32).unwrap();
                    (skill.perk(), skill.level())
                } else {
                    let skill = &craft.skill_required.as_ref().unwrap()[i];
                    (skill.perk(), skill.level())
                };
                writeln!(tests, "    assert match {owner}.skill_required {{ .Some(v) => v[{i}].perk == {name:?} && v[{i}].level == {value}, .None => false }}").unwrap();
            }
        }
    }
    tests.push_str("}\n");

    let state = view_record(&types, "FixingView", &[
        ("base", base("Fixing")),
        ("condition_modifier", "1.0f32".into()),
    ]);
    let scripts = ScriptManager::new();
    for (case, values) in [
        vec!["Require = Tape ; 木 ", "Require=Tape", "ConditionModifier=0.5"],
        vec!["ignored", "Require=Glue", "ConditionModifier=bad", "Require=Skipped"],
    ].iter().enumerate() {
        let mut fixing = Fixing::new();
        fixing.add_required_item("First");
        let body = format!("fixing Repair {{ {} }}", values.join(","));
        let success = fixing.load(&scripts, "Repair", &body).is_ok();
        writeln!(tests, "test \"repair requirements {case}\" {{\n    let f = {state}").unwrap();
        writeln!(tests, "    objects__recipes__fixing__Fixing_add_required_item(mut f, \"First\")").unwrap();
        writeln!(tests, "    let values: Vec<str> = {values:?}").unwrap();
        writeln!(tests, "    assert (try objects__recipes__fixing__Fixing_load_values(mut f, \"Repair\", values)).is_ok() == {success}").unwrap();
        writeln!(tests, "    assert f.condition_modifier == {:?}f32", fixing.condition_modifier()).unwrap();
        let items = fixing.required_item().unwrap();
        writeln!(tests, "    assert match f.require {{ .Some(v) => v.len() == {}, .None => false }}", items.len()).unwrap();
        for (i, item) in items.iter().enumerate() {
            writeln!(tests, "    assert match f.require {{ .Some(v) => v[{i}] == {item:?}, .None => false }}").unwrap();
        }
        tests.push_str("}\n");
    }
    std::fs::write(output.join("requirements_test.blood"), tests)?;

    let types = std::fs::read_to_string(output.join("pz_server_settings/mod.blood"))?;
    let state = view_record(&types, "ServerSettings", &[("valid", "true".into())]);
    let mut settings = ServerSettings::new("", &[], None, str::to_owned);
    let mut tests = format!("namespace ba_pz_server_settings\ntest \"spawn region paths\" {{\n    let s = {state}\n");
    for (name, file) in [("Town", "media/maps/town.lua"), ("城", "server.lua"), ("Town", "Media")] {
        settings.add_spawn_region(name, file);
        writeln!(tests, "    settings__ServerSettings_add_spawn_region(mut s, {name:?}, {file:?})").unwrap();
        let regions = settings.spawn_regions.as_ref().unwrap();
        writeln!(tests, "    assert match s.spawn_regions {{ .Some(v) => v.len() == {}, .None => false }}", regions.len()).unwrap();
        for (i, region) in regions.iter().enumerate() {
            writeln!(tests, "    assert match s.spawn_regions {{ .Some(v) => v[{i}].name == {:?}, .None => false }}", region.name).unwrap();
            for (field, path) in [("file", &region.file), ("serverfile", &region.serverfile)] {
                let check = match path {
                    Some(text) => format!("match v[{i}].{field} {{ .Some(p) => p == {text:?}, .None => false }}"),
                    None => format!("v[{i}].{field}.is_none()"),
                };
                writeln!(tests, "    assert match s.spawn_regions {{ .Some(v) => {check}, .None => false }}").unwrap();
            }
        }
    }
    tests.push_str("}\n");
    std::fs::write(output.join("spawn_regions_test.blood"), tests)
}

fn indexed_loans(output: &Path) -> std::io::Result<()> {
    use pz_characters::character::BodyDamage;
    use pz_scripts::{ScriptManager, registry::builtin::BodyPartDecl};

    let types = std::fs::read_to_string(output.join("pz_characters/mod.blood"))?;
    let scripts = ScriptManager::new();
    scripts.builtin_tables.borrow_mut().body_parts = ["Hand_L", "Hand_R"]
        .map(|field| BodyPartDecl { field: field.into(), ..Default::default() }).into();
    let mut damage = BodyDamage::new(&scripts, false);
    let part = view_record(&types, "BodyPart", &[("health", "100.0f32".into())]);
    let state = view_record(&types, "BodyDamage", &[("parts", format!("[{part}, {part}]"))]);
    let mut body = format!("namespace ba_pz_characters\ntest \"body part writeback\" {{\n    let d = {state}\n");
    for i in [1, 2, 0] {
        let found = damage.body_part_mut(i).map(|p| p.set_health(32.0 + i as f32)).is_some();
        writeln!(body, "    assert match character__body_damage__BodyDamage_body_part_mut(mut d, {i}u64) {{ .Some(v) => {{ v[0].health = {}.0f32; true }}, .None => false }} == {found}", 32 + i).unwrap();
        for j in 0..2 {
            writeln!(body, "    assert d.parts[{j}].health == {:?}f32", damage.body_part(j).unwrap().health()).unwrap();
        }
    }
    body.push_str("}\n");
    std::fs::write(output.join("body_part_loan_test.blood"), body)?;

    let types = std::fs::read_to_string(output.join("pz_render/mod.blood"))?;
    let mut textures = pz_render::TextureManager::new();
    let mut render = String::from("namespace ba_pz_render\ntest \"texture data writeback\" {\n    let t = manager__TextureManager_new()\n");
    for name in ["a", "b"] {
        textures.render_texture(name, 1, 1, 0);
        writeln!(render, "    t.data.push({})", view_record(&types, "TextureData", &[])).unwrap();
    }
    for i in [1, u32::MAX, 0] {
        let found = textures.data_mut(i).map(|t| t.flags = 42).is_some();
        writeln!(render, "    assert match manager__TextureManager_data_mut(mut t, {i}u32) {{ .Some(v) => {{ v[0].flags = 42; true }}, .None => false }} == {found}").unwrap();
        for j in 0..2 {
            writeln!(render, "    assert t.data[{j}].flags == {}", textures.data(j).unwrap().flags).unwrap();
        }
    }
    render.push_str("}\n");
    std::fs::write(output.join("texture_loan_test.blood"), render)?;

    let types = std::fs::read_to_string(output.join("pz_worldmap/mod.blood"))?;
    let mut renderer = pz_worldmap::WorldMapRenderer::new();
    let count = renderer.get_option_count();
    let options = (0..count).map(|i| {
        let option = renderer.get_option_by_index(i).unwrap();
        format!("ba_pz_core.config__ConfigOption_boolean({:?}, {})", option.name(), option.get_bool())
    }).collect::<Vec<_>>().join(", ");
    let state = view_record(&types, "WorldMapRenderer", &[
        ("projection", "ba_pz_joml.Matrix4f_identity()".into()),
        ("model_view", "ba_pz_joml.Matrix4f_identity()".into()),
        ("model_view_projection", "ba_pz_joml.Matrix4f_identity()".into()),
        ("model_view_change", "ba_pz_joml.Quaternionf { x: 0.0f32, y: 0.0f32, z: 0.0f32, w: 1.0f32 }".into()),
        ("options", format!("[{options}]")),
    ]);
    let mut map = format!("namespace ba_pz_worldmap\ntest \"map option writeback\" {{\n    let r = {state}\n");
    for i in [count - 1, count, 0] {
        let found = renderer.get_option_by_index_mut(i).map(|o| o.set_bool(!o.get_bool())).is_some();
        writeln!(map, "    assert match renderer__WorldMapRenderer_get_option_by_index_mut(mut r, {i}u64) {{ .Some(v) => {{ let old = ba_pz_core.config__ConfigOption_get_bool(v[0]); ba_pz_core.config__ConfigOption_set_bool(mut v[0], !old); true }}, .None => false }} == {found}").unwrap();
        for j in 0..count {
            writeln!(map, "    assert ba_pz_core.config__ConfigOption_get_bool(r.options[{j}]) == {}", renderer.get_option_by_index(j).unwrap().get_bool()).unwrap();
        }
    }
    map.push_str("}\n");
    std::fs::write(output.join("option_loan_test.blood"), map)
}

// Compile the pinned parser in this module to call its private methods.
#[allow(dead_code)]
mod xml_probe {
    include!("xml.rs");
    pub mod pz_char_patterns;
    use std::fmt::Write;

    pub fn prologs() -> String {
        let mut tests = String::from("namespace ba_pz_anim\n");
        for (case, text) in [
            "", " ", "<", "<root/>", "\u{feff}<a/>", "\u{feff} \t<?xml version='1.0'?>\n<a/>",
            "<?one?><?two?><r/>", "\r\n<!--é中--> \t<!DOCTYPE root>\n<root/>",
            "<!-- first --><!--second-->é", "<!DOC", "<!doctype r>", "<?",
            "  <!--unfinished", "\u{feff}<?x?>\n<!DOCTYPE", "<!--x--> <?unfinished",
        ].iter().enumerate() {
            let mut parser = Parser { s: text.as_bytes(), i: 0 };
            writeln!(tests, "test \"XML prolog {case}\" {{").unwrap();
            writeln!(tests, "    let bytes: Vec<u8> = {:?}", parser.s).unwrap();
            writeln!(tests, "    let p = Parser {{ s: bytes, i: 0u64 }}").unwrap();
            let expected = match parser.skip_prolog() {
                Ok(()) => ".Ok(_) => true".to_owned(),
                Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
            };
            writeln!(tests, "    assert match (try xml__Parser_____skip_prolog(mut p)) {{ {expected}, _ => false }}").unwrap();
            writeln!(tests, "    assert p.i == {}u64", parser.i).unwrap();
            for pat in ["", "<", "<root", "é", "<!--", "<?"] {
                writeln!(tests, "    assert xml__Parser_____starts(p, {pat:?}) == {}", parser.starts(pat)).unwrap();
            }
            writeln!(tests, "}}").unwrap();
        }
        tests
    }
}


// Compile the pinned JSON parser in this module to call its private methods.
// The implementation below is crates/pz-text/src/json.rs at
// H4ZM47/pz-rs 1049195dbbef05fd72a2dead13ce44478d17441f.
#[allow(dead_code)]
mod json_tokener {
    include!("json.rs");

    use std::fmt::Write as _;

    fn blood_string(text: &str) -> String {
        format!("{text:?}")
    }

    fn blood_tokener(t: &Tokener) -> String {
        format!(
            "Tokener {{ s: {:?}, pos: {}u64, eof: {}, use_previous: {}, previous: {}, index: {}i64, character: {}i64, character_previous_line: {}i64, line: {}i64, strict: {} }}",
            t.s, t.pos, t.eof, t.use_previous, t.previous, t.index, t.character,
            t.character_previous_line, t.line, t.strict
        )
    }

    fn write_state(tests: &mut String, t: &Tokener) {
        writeln!(tests, "    assert t.pos == {}u64", t.pos).unwrap();
        writeln!(tests, "    assert t.eof == {}", t.eof).unwrap();
        writeln!(tests, "    assert t.use_previous == {}", t.use_previous).unwrap();
        writeln!(tests, "    assert t.previous == {}", t.previous).unwrap();
        writeln!(tests, "    assert t.index == {}i64", t.index).unwrap();
        writeln!(tests, "    assert t.character == {}i64", t.character).unwrap();
        writeln!(tests, "    assert t.character_previous_line == {}i64", t.character_previous_line).unwrap();
        writeln!(tests, "    assert t.line == {}i64", t.line).unwrap();
        writeln!(tests, "    assert t.strict == {}", t.strict).unwrap();
    }

    fn primed(src: &str, strict: bool) -> (Tokener, u16) {
        let mut t = Tokener::new(src, strict);
        let first = t.next();
        (t, first)
    }

    fn string_pattern(result: &Result<String, JsonError>) -> String {
        match result {
            Ok(value) => format!(".Ok(v) => v == {}", blood_string(value)),
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        }
    }

    fn value_pattern(result: &Result<JsonValue, JsonError>) -> String {
        match result {
            Ok(JsonValue::String(value)) => format!(
                ".Ok(v) => match v {{ .String {{ field0: s }} => s == {}, _ => false }}",
                blood_string(value)
            ),
            Ok(JsonValue::Number(value)) => format!(
                ".Ok(v) => match v {{ .Number {{ field0: s }} => s == {}, _ => false }}",
                blood_string(value)
            ),
            Ok(JsonValue::Bool(value)) => format!(
                ".Ok(v) => match v {{ .Bool {{ field0: b }} => b == {value}, _ => false }}"
            ),
            Ok(JsonValue::Null) => ".Ok(v) => match v { .Null => true, _ => false }".into(),
            Ok(JsonValue::Object(_) | JsonValue::Array(_)) => unreachable!("simple values are never composite"),
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        }
    }

    fn string_case(tests: &mut String, case: usize, src: &str, quote: u16, strict: bool) {
        let (mut tokener, first) = primed(src, strict);
        assert_eq!(first, quote, "string case {case} does not start with its quote");
        let before = blood_tokener(&tokener);
        let result = tokener.next_string(quote);
        let expected = string_pattern(&result);
        writeln!(tests, "test \"JSON token string {case}\" {{").unwrap();
        writeln!(tests, "    let t = {before}").unwrap();
        writeln!(tests, "    assert match (try json__Tokener_next_string(mut t, {quote})) {{ {expected}, _ => false }}").unwrap();
        write_state(tests, &tokener);
        writeln!(tests, "}}").unwrap();
    }

    fn simple_case(tests: &mut String, case: usize, src: &str, strict: bool) {
        let (mut tokener, first) = primed(src, strict);
        let before = blood_tokener(&tokener);
        let result = tokener.next_simple_value(first);
        let expected = value_pattern(&result);
        writeln!(tests, "test \"JSON simple value {case}\" {{").unwrap();
        writeln!(tests, "    let t = {before}").unwrap();
        writeln!(tests, "    assert match (try json__Tokener_next_simple_value(mut t, {first})) {{ {expected}, _ => false }}").unwrap();
        write_state(tests, &tokener);
        writeln!(tests, "}}").unwrap();
    }

    fn value_condition(expr: &str, value: &JsonValue, serial: &mut usize) -> String {
        let n = *serial;
        *serial += 1;
        match value {
            JsonValue::String(text) => format!(
                "match {expr} {{ .String {{ field0: s{n} }} => s{n} == {}, _ => false }}",
                blood_string(text)
            ),
            JsonValue::Number(text) => format!(
                "match {expr} {{ .Number {{ field0: s{n} }} => s{n} == {}, _ => false }}",
                blood_string(text)
            ),
            JsonValue::Bool(b) => format!("match {expr} {{ .Bool {{ field0: b{n} }} => b{n} == {b}, _ => false }}"),
            JsonValue::Null => format!("match {expr} {{ .Null => true, _ => false }}"),
            JsonValue::Object(object) => format!(
                "match {expr} {{ .Object {{ field0: o{n} }} => {}, _ => false }}",
                object_condition(&format!("o{n}"), object, serial)
            ),
            JsonValue::Array(values) => {
                let array = format!("a{n}");
                let mut parts = vec![format!("{array}.len() == {}", values.len())];
                for (index, item) in values.iter().enumerate() {
                    parts.push(value_condition(&format!("{array}[{index}]"), item, serial));
                }
                format!(
                    "match {expr} {{ .Array {{ field0: {array} }} => {}, _ => false }}",
                    parts.join(" && ")
                )
            }
        }
    }

    fn object_condition(expr: &str, object: &JsonObject, serial: &mut usize) -> String {
        let mut parts = vec![format!("{expr}.map.len() == {}", object.map.len())];
        let mut keys: Vec<_> = object.map.keys().collect();
        keys.sort();
        for key in keys {
            let n = *serial;
            *serial += 1;
            let value = &object.map[key];
            parts.push(format!(
                "match (try {expr}.map.get({})) {{ .Ok(v{n}) => {}, .Err(_) => false }}",
                blood_string(key),
                value_condition(&format!("v{n}"), value, serial)
            ));
        }
        parts.join(" && ")
    }

    fn direct_case(
        tests: &mut String,
        case: usize,
        method: &str,
        result_text: &str,
        src: &str,
        strict: bool,
        depth: usize,
        after: &Tokener,
    ) {
        let tokener = Tokener::new(src, strict);
        let before = blood_tokener(&tokener);
        writeln!(tests, "test \"JSON {method} direct {case}\" {{").unwrap();
        writeln!(tests, "    let t = {before}").unwrap();
        writeln!(
            tests,
            "    assert match (try json__Tokener_{method}(mut t, {depth}u64)) {{ {result_text}, _ => false }}"
        )
        .unwrap();
        write_state(tests, after);
        writeln!(tests, "}}").unwrap();
    }

    fn object_result(result: &Result<JsonObject, JsonError>) -> String {
        match result {
            Ok(object) => {
                let mut serial = 1000;
                format!(".Ok(v) => {}", object_condition("v", object, &mut serial))
            }
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        }
    }

    fn array_result(result: &Result<Vec<JsonValue>, JsonError>) -> String {
        match result {
            Ok(values) => {
                let mut serial = 2000;
                let mut parts = vec![format!("v.len() == {}", values.len())];
                for (index, item) in values.iter().enumerate() {
                    parts.push(value_condition(&format!("v[{index}]"), item, &mut serial));
                }
                format!(".Ok(v) => {}", parts.join(" && "))
            }
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        }
    }

    fn value_result(result: &Result<JsonValue, JsonError>) -> String {
        match result {
            Ok(value) => {
                let mut serial = 3000;
                format!(".Ok(v) => {}", value_condition("v", value, &mut serial))
            }
            Err(error) => format!(".Err(e) => e.value.field0 == {:?}", error.0),
        }
    }

    pub fn parser_cases() -> String {
        let mut tests = String::from("namespace ba_pz_text\n");
        let object_sources = [
            (0, r#"{"s":"é中😀","n":-42.75e+2,"b":TRUE,"z":null,"o":{"x":'y'},"a":[1,,false,{"u":"😀"}]}"#, false),
            (1, r#"{"s":"é","a":[true,null,{"x":"y"}]}"#, true),
            (2, r#"{"a":1,"a":2}"#, false),
            (3, r#"{"a" 1}"#, false),
            (4, r#"{a:1;b:2}"#, true),
            (5, r#"{"a":1,}"#, true),
            (6, r#"{a:1}"#, true),
            (7, r#"{"a":1"#, false),
            (8, r#"{} x"#, true),
            (9, "{\r\n\"é😀\":\"\\u0041\\n中\"\r\n}", false),
        ];
        for (case, src, strict) in object_sources {
            let mut tokener = Tokener::new(src, strict);
            let result = tokener.object(0);
            let expected = object_result(&result);
            direct_case(&mut tests, case, "object", &expected, src, strict, 0, &tokener);
        }
        let array_sources = [
            (0, r#"[1,"é😀",TRUE,null,{"x":'y'},[false,2.5e+1]]"#, false),
            (1, r#"[]"#, true),
            (2, r#"[true,null,{"x":"y"}]"#, true),
            (3, r#"[1,,2]"#, false),
            (4, r#"[1,,2]"#, true),
            (5, r#"[1,]"#, true),
            (6, r#"[1"#, false),
            (7, r#"[1 2]"#, false),
        ];
        for (case, src, strict) in array_sources {
            let mut tokener = Tokener::new(src, strict);
            let result = tokener.array(0);
            let expected = array_result(&result);
            direct_case(&mut tests, case, "array", &expected, src, strict, 0, &tokener);
        }
        let value_sources = [
            (0, r#"{"x":["é",null]}"#, false, 0),
            (1, r#"[{"x":"😀"},2]"#, true, 0),
            (2, r#"'abc'"#, false, 0),
            (3, r#"'abc'"#, true, 0),
            (4, "abc", false, 0),
            (5, "abc", true, 0),
            (6, "null", true, 7),
            (7, "-12.5e+1", true, 3),
            (8, "", false, 0),
        ];
        for (case, src, strict, depth) in value_sources {
            let mut tokener = Tokener::new(src, strict);
            let result = tokener.next_value(depth);
            let expected = value_result(&result);
            direct_case(&mut tests, case, "next_value", &expected, src, strict, depth, &tokener);
        }
        for (case, src, strict) in [
            (0, r#"{"language_name":"Français 😀","version":1,"base":"EN","azerty":false}"#, false),
            (1, r#"{language_name:'Nested é',version:1,azerty:TRUE,base:null}"#, false),
            (2, r#"{"a":1,"a":2}"#, false),
            (3, r#"{"a":1"#, false),
            (4, r#"{}"#, true),
        ] {
            let result = parse_object(src, strict);
            let expected = object_result(&result);
            writeln!(tests, "test \"JSON parse_object {case}\" {{").unwrap();
            writeln!(
                tests,
                "    assert match (try parse_object({}, {strict})) {{ {expected}, _ => false }}",
                blood_string(src)
            )
            .unwrap();
            writeln!(tests, "}}").unwrap();
        }
        tests
    }

    pub fn token_cases() -> String {
        let mut tests = String::from("namespace ba_pz_text\n");
        for (case, src, quote, strict) in [
            (0, "\"abc\"rest", 0x22, false),
            (1, "'é中😀'rest", 0x27, false),
            (2, "\"a\\t\\n\\r\\b\\f\\/\\\\\\'\\\"\\u0041z\"rest", 0x22, false),
            (3, "\"\\u+041\"rest", 0x22, false),
            (4, "\"\\u-041\"rest", 0x22, false),
            (5, "\"\\uzzzz\"rest", 0x22, false),
            (6, "\"a\\u12", 0x22, false),
            (7, "\"\\q\"rest", 0x22, false),
            (8, "\"ab\ncd\"", 0x22, false),
            (9, "\"ab\rcd\"", 0x22, false),
            (10, "\"abc", 0x22, false),
            (11, "\"ab\r\ncd\"", 0x22, false),
            (12, "\"ab\0cd\"", 0x22, false),
            (13, "\"\"rest", 0x22, false),
            (14, "\"é😀中\"rest", 0x22, true),
            (15, "\"\\u+41\"rest", 0x22, false),
        ] {
            string_case(&mut tests, case, src, quote, strict);
        }
        for (case, src, strict) in [
            (0, "\"abc\",rest", false),
            (1, "\"abc\",rest", true),
            (2, "'abc',rest", false),
            (3, "'abc',rest", true),
            (4, "abc,next", false),
            (5, "abc,next", true),
            (6, "TRUE,next", false),
            (7, "TRUE,next", true),
            (8, "false]rest", false),
            (9, "null}rest", true),
            (10, "-42.75e+2,rest", true),
            (11, "-bad,rest", false),
            (12, "-bad,rest", true),
            (13, "abc \t", false),
            (14, ",rest", false),
            (15, "abc", false),
            (16, "abc\0def", false),
            (17, "abc\nnext", false),
            (18, "123", true),
            (19, "null", true),
        ] {
            simple_case(&mut tests, case, src, strict);
        }
        tests
    }
}

// Compile the pinned pathfinding request decoder in this module to call its
// crate-private method. `request.rs` is verbatim apart from stripping the
// inner `//!` comments; its byte reader, path, pool and utility dependencies
// are the pinned files. `TransId` and `LevelRef` are type-only scaffolding
// here: decode constructs both vectors empty and never inspects their payloads.
mod bytes {
    include!("pathfind_bytes.rs");
}
mod util {
    include!("pathfind_util.rs");
}
mod chunk_level {
    use super::pool::Id;
    use pz_pathfind::high_level::{RegionId, TransId};
    use pz_pathfind::square::Square;
    use pz_pathfind::world::Chunk;
    use std::fmt::Write;

    include!("hl_chunk_level.rs");
    include!("chunk_level.rs");

    pub fn cases() -> String {
        let mut tests = String::from("namespace ba_pz_pathfind\n");
        for (raw, z) in [(0, 0), (37, 32), (u32::MAX, -1)] {
            let level = ChunkLevel::new(Id::new(raw), z);
            writeln!(tests, "test \"pathfinder chunk level {raw}\" {{").unwrap();
            writeln!(tests, "    let chunk = Id<BaMarker_Chunk> {{ raw: {raw}u32, _marker: () }}").unwrap();
            writeln!(tests, "    let level = world__ChunkLevel_new(chunk, {z}i32)").unwrap();
            writeln!(tests, "    assert level.chunk.raw == {}u32", level.chunk.raw()).unwrap();
            writeln!(tests, "    assert level.z == {}i32", level.z).unwrap();
            for (x, column) in level.squares.iter().enumerate() {
                for (y, square) in column.iter().enumerate() {
                    writeln!(tests, "    assert level.squares[{x}][{y}].is_none() == {}", square.is_none()).unwrap();
                }
            }
            let hl = level.hl;
            writeln!(tests, "    assert level.hl.modification_count == {}i32", hl.modification_count).unwrap();
            writeln!(tests, "    assert level.hl.modification_count_stairs == {}i32", hl.modification_count_stairs).unwrap();
            writeln!(tests, "    assert level.hl.regions.len() == {}u64", hl.regions.len()).unwrap();
            writeln!(tests, "    assert level.hl.stairs.len() == {}u64", hl.stairs.len()).unwrap();
            writeln!(tests, "    assert level.hl.sloped_surfaces.len() == {}u64", hl.sloped_surfaces.len()).unwrap();
            tests.push_str("}\n");
        }
        tests
    }
}

mod pool {
    include!("pathfind_pool.rs");
}
mod path {
    include!("pathfind_path.rs");
}
mod high_level {
    pub struct HlLevelTransition;
    pub type TransId = crate::pool::Id<HlLevelTransition>;
}
mod world {
    pub struct Chunk;
    pub type ChunkId = crate::pool::Id<Chunk>;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub struct LevelRef {
        pub chunk: ChunkId,
        pub z: i32,
    }
}

#[allow(dead_code)]
mod native_request {
    include!("pathfind_request.rs");

    use std::fmt::Write as _;

    fn packet(
        float_bits: [u32; 6],
        mover: i32,
        flags: [u8; 8],
        min_level: i32,
        max_level: i32,
        render: u8,
        tall_fences: u8,
        avoid_plants: u8,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for bits in float_bits {
            out.extend_from_slice(&f32::from_bits(bits).to_be_bytes());
        }
        out.extend_from_slice(&mover.to_be_bytes());
        out.extend_from_slice(&flags);
        out.extend_from_slice(&min_level.to_be_bytes());
        out.extend_from_slice(&max_level.to_be_bytes());
        out.extend_from_slice(&[render, tall_fences, avoid_plants]);
        assert_eq!(out.len(), 47);
        out
    }

    fn blood_bytes(bytes: &[u8]) -> String {
        format!(
            "[{}]",
            bytes
                .iter()
                .map(|byte| format!("{byte}u8"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    fn mover_pattern(kind: MoverKind) -> &'static str {
        match kind {
            MoverKind::Animal => ".Animal => true",
            MoverKind::Player => ".Player => true",
            MoverKind::Zombie => ".Zombie => true",
        }
    }

    fn success_condition(req: &NativeRequest, mover: &PmMover, render: bool) -> String {
        let floats = [
            ("out.0.start_x", req.start_x),
            ("out.0.start_y", req.start_y),
            ("out.0.start_z", req.start_z),
            ("out.0.target_x", req.target_x),
            ("out.0.target_y", req.target_y),
            ("out.0.target_z", req.target_z),
        ];
        let mut parts: Vec<String> = floats
            .iter()
            .map(|(field, value)| format!("{field}.to_bits() == {}u32", value.to_bits()))
            .collect();
        parts.push(format!("out.0.path.nodes.len() == {}u64", req.path.len()));
        parts.push(format!(
            "(match out.1.kind {{ {}, _ => false }})",
            mover_pattern(mover.kind)
        ));
        for (field, value) in [
            ("is_npc", mover.is_npc),
            ("can_crawl", mover.can_crawl),
            ("crawling", mover.crawling),
            ("ignore_crawl_cost", mover.ignore_crawl_cost),
            ("can_thump", mover.can_thump),
            ("can_climb_fences", mover.can_climb_fences),
            ("has_target", mover.has_target),
            ("can_bend", mover.can_bend),
            ("can_climb_tall_fences", mover.can_climb_tall_fences),
            ("avoid_farming_plants", mover.avoid_farming_plants),
        ] {
            parts.push(format!("out.1.{field} == {value}"));
        }
        parts.push(format!("out.1.min_level == {}i32", mover.min_level));
        parts.push(format!("out.1.max_level == {}i32", mover.max_level));
        parts.push(format!(
            "out.1.allowed_chunk_levels.len() == {}u64",
            mover.allowed_chunk_levels.len()
        ));
        parts.push(format!(
            "out.1.allowed_level_transitions.len() == {}u64",
            mover.allowed_level_transitions.len()
        ));
        parts.push(format!("out.2 == {render}"));
        parts.join(" && ")
    }

    fn write_case(tests: &mut String, case: usize, label: &str, bytes: &[u8]) {
        let result = NativeRequest::decode(bytes);
        writeln!(tests, "test \"native request {case} {label}\" {{").unwrap();
        writeln!(
            tests,
            "    let packet{case}: Vec<u8> = {}",
            blood_bytes(bytes)
        )
        .unwrap();
        match result {
            Ok((req, mover, render)) => {
                let condition = success_condition(&req, &mover, render);
                writeln!(
                    tests,
                    "    assert match (try request__NativeRequest_decode(packet{case}[..])) {{ .Ok(out) => {condition}, .Err(_) => false }}"
                )
                .unwrap();
            }
            Err(error) => {
                assert_eq!(error, PathfindError::BufferUnderflow);
                writeln!(
                    tests,
                    "    assert match (try request__NativeRequest_decode(packet{case}[..])) {{ .Err(e) => match e.value {{ .BufferUnderflow => true, _ => false }}, .Ok(_) => false }}"
                )
                .unwrap();
            }
        }
        writeln!(tests, "}}").unwrap();
    }

    pub fn decode_cases() -> String {
        let mut tests = String::from("namespace ba_pz_pathfind\n");
        let ordinary = [
            10.5f32.to_bits(),
            (-11.25f32).to_bits(),
            32.0f32.to_bits(),
            20.25f32.to_bits(),
            3.5f32.to_bits(),
            33.0f32.to_bits(),
        ];
        let base = packet(ordinary, 2, [0, 1, 1, 0, 1, 0, 1, 1], -4, 7, 1, 1, 0);
        let mut case = 0;
        write_case(&mut tests, case, "valid mixed flags", &base);
        case += 1;

        let special = [
            1,
            0x8000_0000,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0001,
            0x0040_0000,
        ];
        let special_packet = packet(
            special,
            1,
            [2, 255, 3, 4, 5, 6, 7, 8],
            i32::MIN,
            i32::MAX,
            2,
            255,
            9,
        );
        write_case(
            &mut tests,
            case,
            "float bits nonzero flags",
            &special_packet,
        );
        case += 1;

        for (code, label) in [
            (0, "animal"),
            (1, "player"),
            (7, "unknown positive"),
            (-1, "unknown negative"),
        ] {
            let bytes = packet(ordinary, code, [0; 8], 0, 63, 0, 0, 0);
            write_case(&mut tests, case, label, &bytes);
            case += 1;
        }

        for extra in [1, 3, 53] {
            let mut bytes = base.clone();
            bytes.extend(std::iter::repeat_n(0xa5, extra));
            write_case(&mut tests, case, "extra bytes", &bytes);
            case += 1;
        }

        for len in 0..47 {
            write_case(&mut tests, case, "truncated", &base[..len]);
            case += 1;
        }
        tests
    }
}


mod language_file {
    use pz_text::translator::LanguageFile;
    use std::fmt::Write as _;
    use std::fs;
    use std::path::Path;

    fn blood_string(text: &str) -> String {
        format!("{text:?}")
    }

    fn path_input(path: &Path) -> String {
        format!(
            "Ext_std__path__Path {{ encoded: {:?} }}",
            path.as_os_str().as_encoded_bytes()
        )
    }

    fn path_checks(path: &Path) -> String {
        let bytes = path.as_os_str().as_encoded_bytes();
        let mut out = format!("    assert path.len() == {}\n", bytes.len());
        for (index, byte) in bytes.iter().enumerate() {
            writeln!(out, "    assert path[{index}] == {byte}").unwrap();
        }
        out
    }

    fn file_result(path: &Path) -> String {
        match fs::read_to_string(path) {
            Ok(text) => format!(".Ok({})", blood_string(&text)),
            Err(error) => format!(
                ".Err(BaIoError {{ kind: BaIoErrorKind.{:?}, message: {:?} }})",
                error.kind(),
                error.to_string()
            ),
        }
    }

    fn write_case(
        tests: &mut String,
        case: usize,
        label: &str,
        language: &str,
        path: &Path,
    ) {
        let result = LanguageFile::read(language, path);
        let fixture_path = Path::new("language_oracle").join(label);
        let checks = path_checks(&fixture_path);
        let reply = file_result(path);
        writeln!(tests, "service LanguageReads{case} {{ fn total() -> u64; }}").unwrap();
        writeln!(tests, "layer LanguageReader{case}: BaFileRead, LanguageReads{case} {{").unwrap();
        writeln!(tests, "    let seen: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)").unwrap();
        writeln!(tests, "    fn total() -> u64 {{ seen.load(std.sync.Ordering.Acquire) }}").unwrap();
        writeln!(tests, "    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError> {{ assert false }}").unwrap();
        writeln!(tests, "    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError> {{").unwrap();
        writeln!(tests, "        assert seen.fetch_add(1u64, std.sync.Ordering.AcqRel) == 0").unwrap();
        write!(tests, "{checks}").unwrap();
        writeln!(tests, "        {reply}").unwrap();
        writeln!(tests, "    }}\n}}").unwrap();
        writeln!(tests, "test \"language file {case} {label}\" {{").unwrap();
        writeln!(tests, "    provide {{ LanguageReader{case} }} {{").unwrap();
        let call = format!(
            "translator__LanguageFile_read({}, {})",
            blood_string(language),
            path_input(&fixture_path)
        );
        match result {
            Ok(file) => {
                let base = match &file.base {
                    Some(base) => format!("match f.base {{ .Some(b) => b == {}, .None => false }}", blood_string(base)),
                    None => "f.base.is_none()".into(),
                };
                writeln!(
                    tests,
                    "        assert match (try {call}) {{ .Ok(f) => f.name == {} && f.language_name == {} && {base} && f.azerty == {}, .Err(_) => false }}",
                    blood_string(&file.name),
                    blood_string(&file.language_name),
                    file.azerty
                )
                .unwrap();
            }
            Err(error) => {
                writeln!(
                    tests,
                    "        assert match (try {call}) {{ .Err(e) => e.value == {:?}, .Ok(_) => false }}",
                    error
                )
                .unwrap();
            }
        }
        writeln!(tests, "        assert LanguageReads{case}.total() == 1").unwrap();
        writeln!(tests, "    }}\n}}").unwrap();
    }

    pub fn cases(output: &Path) -> std::io::Result<String> {
        let root = output.join("language_oracle");
        fs::create_dir(&root)?;
        let files: [(&str, &str, &[u8]); 9] = [
            ("valid.json", "EN", br#"{"version":1,"language_name":"English","base":"EN","azerty":false}"#),
            ("unicode.json", "fr", "{language_name:'Français 😀',version:1,azerty:TRUE,base:null}".as_bytes()),
            ("default_version.json", "it", br#"{"language_name":"Italiano"}"#),
            ("wrong_version.json", "EN", br#"{"version":2,"language_name":"English"}"#),
            ("missing_name.json", "de", br#"{"version":1}"#),
            ("blank_name.json", "es", br#"{"version":1,"language_name":" \t\n"}"#),
            ("malformed.json", "EN", br#"{"version":1,"language_name":"English""#),
            ("duplicate.json", "EN", br#"{"version":1,"version":1,"language_name":"English"}"#),
            ("invalid_utf8.json", "EN", &[b'{', b'"', b'v', b'"', b':', b'1', b',', b'"', b'l', b'"', b':', b'"', 0xff, b'"', b'}']),
        ];
        let mut tests = String::from("namespace ba_pz_text\n");
        for (case, (file, language, bytes)) in files.into_iter().enumerate() {
            let path = root.join(file);
            fs::write(&path, bytes)?;
            write_case(&mut tests, case, file, language, &path);
        }
        write_case(&mut tests, files.len(), "absent.json", "EN", &root.join("absent.json"));
        fs::remove_dir_all(root)?;
        Ok(tests)
    }
}

include!("split_lines_extracted.rs");

fn split_line_tests(output: &Path) -> std::io::Result<()> {
    let mut test = String::from("namespace ba_pz_lua_api\ntest \"split lines with CR lookahead\" {\n");
    for (i, input) in [
        "", "\r", "\n", "\r\n", "a\r\nb\rc\n", "雪\r猫", "\r\r\n", "a\n\nb",
        "𐍈\r\n\nè", "last\r", "\r\n\r\n", "\r\t\n", "a\r\"b\\c",
    ].iter().enumerate() {
        let expected = split_lines(input);
        writeln!(test, "    let lines{i} = split_lines({input:?})").unwrap();
        writeln!(test, "    assert lines{i}.len() == {}u64", expected.len()).unwrap();
        for (j, line) in expected.iter().enumerate() {
            writeln!(test, "    assert lines{i}[{j}] == {line:?}").unwrap();
        }
    }
    test.push_str("}\n");
    std::fs::write(output.join("split_lines_test.blood"), test)
}

fn main() -> std::io::Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .expect("pass the translated workspace directory");
    let output = Path::new(&output);
    numeric_methods(output)?;
    pz_geometry::generate(output)?;
    pz_bytes::generate(output)?;
    pz_metadata::generate(output)?;
    pz_display::generate(output)?;
    pz_slice_ends::generate(output)?;
    pz_lookup_tables::generate(output)?;
    pz_anim_events::generate(output)?;
    pz_clipper_proof::generate(output)?;
    pz_fall_proof::generate(output)?;
    pz_lighting_proof::generate(output)?;
    pz_action_context_proof::generate(output)?;
    pz_action_callers_proof::generate(output)?;
    pz_btree_debug::generate(output)?;
    pz_private_state::generate(output)?;
    std::fs::write(output.join("chunk_level_test.blood"), chunk_level::cases())?;
    pz_raknet_control::generate(output)?;
    pz_core_defaults::generate(output)?;
    pz_translator_credits::generate(output)?;
    pz_text_placeholders::generate(output)?;
    pz_zones::generate(output)?;
    pz_constructors::generate(output)?;
    pz_vehicle_render::generate(output)?;
    pz_basements::generate(output)?;
    pz_pass_target::generate(output)?;
    pz_class_names::generate(output)?;
    pz_lua_world_keys::generate(output)?;
    pz_text_manager::generate(output)?;
    pz_font_metrics::generate(output)?;
    pz_digit_escapes::generate(output)?;
    pz_camera_frame::generate(output)?;
    pz_controller_input::generate(output)?;
    pz_anim_float_calls::generate(output)?;
    pz_core_float_calls::generate(output)?;
    pz_lua_float_calls::generate(output)?;
    pz_tooltip_air::generate(output)?;
    pz_float_text::generate(output)?;
    pz_input_callers::generate(output)?;
    pz_bullet_cone::generate(output)?;
    pz_bullet_impulses::generate(output)?;
    pz_bullet_vehicle::generate(output)?;
    pz_bullet_velocity::generate(output)?;
    pz_bullet_pose::generate(output)?;
    pz_bullet_transforms::generate(output)?;
    split_line_tests(output)?;
    pz_file_names::generate(output)?;
    pz_hearing::generate(output)?;
    pz_lighting_levels::generate(output)?;
    pz_vehicle_chunks::generate(output)?;
    pz_zone_contacts::generate(output)?;
    pz_text_case::generate(output)?;
    pz_client_spawn::generate(output)?;
    pz_audio_guid::generate(output)?;
    pz_path_filters::generate(output)?;
    pz_option_callbacks::generate(output)?;
    xml_probe::pz_char_patterns::generate(output)?;
    worldmap_probe::generate(output)?;
    optional_vectors(output)?;
    cached_revision(output)?;
    indexed_loans(output)?;
    std::fs::write(output.join("xml_prolog_test.blood"), xml_probe::prologs())?;
    std::fs::write(output.join("json_tokener_test.blood"), json_tokener::token_cases())?;
    std::fs::write(output.join("json_parser_test.blood"), json_tokener::parser_cases())?;
    std::fs::write(output.join("language_file_test.blood"), language_file::cases(output)?)?;
    std::fs::write(output.join("native_request_test.blood"), native_request::decode_cases())?;
    let (paths, lua_strings) = paths_and_lua_strings();
    std::fs::write(output.join("normalize_test.blood"), paths)?;
    std::fs::write(output.join("lua_strings_test.blood"), lua_strings)?;
    let (hex, formats) = double_formats();
    std::fs::write(output.join("debug_hex_test.blood"), hex)?;
    std::fs::write(output.join("double_formats_test.blood"), formats)?;
    let (items, chat) = absent_handles();
    std::fs::write(output.join("absent_items_test.blood"), items)?;
    std::fs::write(output.join("absent_chat_test.blood"), chat)?;
    std::fs::write(output.join("java_primitive_test.blood"), java_primitive_reads())?;
    let (class, lua, sqlite) = unicode_readers();
    std::fs::write(output.join("class_utf_test.blood"), class)?;
    std::fs::write(output.join("lua_utf_test.blood"), lua)?;
    std::fs::write(output.join("sqlite_utf_test.blood"), sqlite)?;
    std::fs::write(output.join("json_int_test.blood"), json_integers())?;
    std::fs::write(output.join("virtual_test.blood"), virtual_context())?;
    std::fs::write(output.join("migration_test.blood"), migration_draws())?;
    std::fs::write(output.join("genes_test.blood"), animal_genes())?;
    std::fs::write(output.join("random_test.blood"), dynamic_random())?;
    std::fs::write(output.join("static_states_test.blood"), static_states())?;
    #[cfg(unix)]
    {
        std::fs::write(output.join("model_paths_test.blood"), model_paths())?;
        let (chunks, objects, controllers) = save_paths();
        std::fs::write(output.join("controllers_test.blood"), controllers)?;
        std::fs::write(output.join("chunks_test.blood"), chunks)?;
        std::fs::write(output.join("objects_test.blood"), objects)?;
    }
    std::fs::write(output.join("texture_test.blood"), texture_regions())?;
    std::fs::write(output.join("any_test.blood"), any_views())?;
    std::fs::write(output.join("attachment_test.blood"), attachment_bones())?;
    std::fs::write(output.join("inventory_strings_test.blood"), inventory_strings())?;
    std::fs::write(output.join("location_test.blood"), attached_locations())?;
    let (ui, vehicles) = cell_setters(
        &std::fs::read_to_string(output.join("pz_ui/mod.blood"))?,
        &std::fs::read_to_string(output.join("pz_vehicles/mod.blood"))?,
    );
    std::fs::write(output.join("ui_setters_test.blood"), ui)?;
    std::fs::write(output.join("vehicle_setters_test.blood"), vehicles)?;
    std::fs::write(output.join("pool_test.blood"), pool_reads())?;
    std::fs::write(output.join("rigid_test.blood"), rigid_body())?;
    std::fs::write(output.join("math_test.blood"), native_math())?;
    let animation = std::fs::read_to_string(output.join("pz_anim/mod.blood"))?;
    std::fs::write(output.join("track_test.blood"), track_times(&animation))?;
    std::fs::write(output.join("animation_test.blood"), shared_animation(&animation))?;
    std::fs::write(output.join("skeleton_test.blood"), shared_skeleton())?;
    let (vm, api) = runtime_errors();
    std::fs::write(output.join("vm_errors_test.blood"), vm)?;
    std::fs::write(output.join("api_errors_test.blood"), api)?;
    std::fs::write(output.join("unused_borrows_test.blood"), unused_borrows())?;
    std::fs::write(output.join("vehicle_test.blood"), vehicle_bounds())?;
    let env = std::fs::read_to_string(output.join("pz_vehicles/env/mod.blood"))?;
    std::fs::write(output.join("clock_test.blood"), vehicle_clock(&env))?;
    std::fs::write(output.join("options_test.blood"), vehicle_options(&env))?;
    let standard = std::fs::read_to_string(output.join("pz_core/random/mod.blood"))?;
    let outfit = std::fs::read_to_string(output.join("pz_core/random/outfit_rng/mod.blood"))?;
    std::fs::write(output.join("rng_sequences_test.blood"), random_sequences(&standard, &outfit))?;
    let misc = std::fs::read_to_string(output.join("pz_lua_api/bind_misc/mod.blood"))?;
    std::fs::write(output.join("transition_test.blood"), transition_clock(&misc))?;
    let players = std::fs::read_to_string(output.join("pz_lua_api/bind_players/mod.blood"))?;
    let window = std::fs::read_to_string(output.join("pz_lua_api/bind_game_window/mod.blood"))?;
    std::fs::write(output.join("save_requests_test.blood"), save_requests(&window))?;
    std::fs::write(output.join("forced_state_test.blood"), forced_state(&window))?;
    std::fs::write(output.join("player_count_test.blood"), player_count(&players))?;
    let render = std::fs::read_to_string(output.join("pz_lua_api/bind_fbo_anim_debug/mod.blood"))?;
    std::fs::write(output.join("render_queue_test.blood"), render_queue(&render))?;
    std::fs::write(output.join("depth_pixels_test.blood"), depth_pixels())?;
    std::fs::write(output.join("lot_intensity_test.blood"), lot_intensity())?;
    std::fs::write(output.join("layered_noise_test.blood"), layered_noise())?;
    std::fs::write(output.join("population_rng_test.blood"), population_rng())?;
    let spawn = std::fs::read_to_string(output.join("pz_lua_api/bind_world/lua_world/mod.blood"))?;
    std::fs::write(output.join("spawn_queue_test.blood"), spawn_queue(&spawn))?;
    let world = std::fs::read_to_string(output.join("pz_lua_api/bind_world/mod.blood"))?;
    std::fs::write(output.join("splash_queue_test.blood"), splash_queue(&world))?;
    let lua = std::fs::read_to_string(output.join("pz_vehicles/lua/mod.blood"))?;
    let physics = std::fs::read_to_string(output.join("pz_vehicles/physics/mod.blood"))?;
    std::fs::write(output.join("vehicle_queues_test.blood"), vehicle_queues(&lua, &physics))?;
    let maps = std::fs::read_to_string(output.join("pz_lua_api/bind_basements/mod.blood"))?;
    std::fs::write(output.join("registry_test.blood"), basement_registry(&maps))?;
    let visited = std::fs::read_to_string(output.join("pz_lua_api/worldmap/visited/mod.blood"))?;
    std::fs::write(output.join("visited_test.blood"), visited_map(&visited))?;
    std::fs::write(output.join("value_tags_test.blood"), value_tags())?;
    std::fs::write(output.join("utf16_order_test.blood"), utf16_order())?;
    std::fs::write(output.join("constructors_test.blood"), value_constructors())?;
    std::fs::write(output.join("square_test.blood"), square_value())?;
    std::fs::write(output.join("categories_test.blood"), debug_categories())?;
    std::fs::write(output.join("debug_definitions_test.blood"), debug_definitions())?;
    std::fs::write(output.join("zone_outfits_test.blood"), zone_outfits())?;
    std::fs::write(output.join("perk_names_test.blood"), perk_names())?;
    std::fs::write(output.join("spawn_buildings_test.blood"), spawn_buildings())?;
    std::fs::write(output.join("grid_buildings_test.blood"), grid_buildings())?;
    std::fs::write(output.join("erosion_names_test.blood"), erosion_names())?;
    std::fs::write(output.join("timestamps_test.blood"), log_timestamps())?;
    std::fs::write(output.join("accounts_test.blood"), account_timestamps())?;
    std::fs::write(output.join("mover_requests_test.blood"), mover_requests())?;
    std::fs::write(output.join("alarms_test.blood"), alarm_updates())?;
    let core = std::fs::read_to_string(output.join("pz_core/mod.blood"))?;
    std::fs::write(output.join("config_log_test.blood"), config_log(&core))?;
    std::fs::write(
        output.join("scanline_test.blood"),
        scanlines("ba_pz_clipper", "engine__Clipper64_new()", "engine__Clipper64", "scanline"),
    )?;
    std::fs::write(
        output.join("scanbeam_test.blood"),
        scanlines("ba_pz_clipper6", "clipper__engine__Clipper_new(0)", "clipper__engine__Clipper", "scanbeam"),
    )?;
    let inventory_types = std::fs::read_to_string(output.join("pz_inventory/mod.blood"))?;
    std::fs::write(output.join("floor_test.blood"), floor_items())?;
    std::fs::write(
        output.join("inventory_test.blood"),
        inventory(&inventory_types),
    )?;
    std::fs::write(output.join("scans_test.blood"), script_scans())?;
    std::fs::write(output.join("sprite_test.blood"), sprite_model())?;
    std::fs::write(output.join("floats_test.blood"), float_packets())?;
    std::fs::write(output.join("writers_test.blood"), writer_forwarding())?;
    for (namespace, packet) in [("ba_pz_network", true), ("ba_pz_core", false)] {
        std::fs::write(output.join(format!("{namespace}_split_test.blood")), split_fields(namespace, packet))?;
    }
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
    std::fs::write(output.join("grapple_loans_test.blood"), grapple_loans(output)?)?;
    std::fs::write(output.join("wire_test.blood"), writers())?;
    std::fs::write(output.join("hud_test.blood"), camera())
}
