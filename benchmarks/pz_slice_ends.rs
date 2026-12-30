use std::{fmt::Write, path::Path};

fn datagrams() -> String {
    let mut tests = String::from("namespace ba_pz_network\n");
    for (case, numbers) in [
        &[][..],
        &[9],
        &[0, 1, 2, 5, 7, 8],
        &[1, 1, 2, 4],
        &[u32::MAX - 1, u32::MAX],
        &[u32::MAX, 0, 1, 4],
    ]
    .into_iter()
    .enumerate()
    {
        let ranges = pz_network::raknet::datagram::ranges_from_sorted(numbers);
        writeln!(tests, "test \"datagram ranges {case}\" {{").unwrap();
        writeln!(tests, "    let numbers: Vec<u32> = {numbers:?}").unwrap();
        writeln!(tests, "    let ranges = ranges_from_sorted(numbers)").unwrap();
        writeln!(tests, "    assert ranges.len() == {}", ranges.len()).unwrap();
        for (i, range) in ranges.iter().enumerate() {
            writeln!(
                tests,
                "    assert ranges[{i}].min == {} && ranges[{i}].max == {}",
                range.min, range.max
            )
            .unwrap();
        }
        tests.push_str("}\n");
    }
    tests
}

// The two XML modules have different Element types. Run the original
// private close function in each, including a nonempty list of siblings.
macro_rules! xml_tests {
    ($module:ident, $file:literal, $extra:literal, $($field:ident: $value:expr),*) => {
        mod $module {
            use std::fmt::Write;
            include!($file);

            fn element(name: &str) -> Element {
                Element { name: name.into(), attrs: vec![], children: vec![], $($field: $value,)* }
            }

            pub fn tests() -> String {
                let mut tests = format!("namespace ba_pz_{}\n", stringify!($module));
                let extra = $extra;
                for depth in 0..=2 {
                    let mut root = Some(element("old"));
                    let mut stack = Vec::new();
                    writeln!(tests, "test \"close XML at depth {depth}\" {{").unwrap();
                    writeln!(tests, "    let root: Option<Element> = .Some(Element {{ name: \"old\", {extra}attrs: [], children: [] }})").unwrap();
                    tests.push_str("    let stack: Vec<Element> = []\n");
                    for i in 0..depth {
                        let mut parent = element(&format!("parent{i}"));
                        parent.children.push(Node::Text("before".into()));
                        writeln!(tests, "    stack.push(Element {{ name: \"parent{i}\", {extra}attrs: [], children: [Node.Text {{ field0: \"before\" }}] }})").unwrap();
                        stack.push(parent);
                    }
                    close(&mut stack, &mut root, element("child"));
                    writeln!(tests, "    close(mut stack, mut root, Element {{ name: \"child\", {extra}attrs: [], children: [] }})").unwrap();
                    writeln!(tests, "    assert match root {{ .Some(r) => r.name == {:?}, .None => false }}", root.unwrap().name).unwrap();
                    for (i, parent) in stack.iter().enumerate() {
                        writeln!(tests, "    assert stack[{i}].children.len() == {}", parent.children.len()).unwrap();
                        for (j, node) in parent.children.iter().enumerate() {
                            let expected = match node {
                                Node::Text(t) => format!(".Text {{ field0: t }} => t == {t:?}"),
                                Node::Element(e) => format!(".Element {{ field0: e }} => e.name == {:?}", e.name),
                            };
                            writeln!(tests, "    assert match stack[{i}].children[{j}] {{ {expected}, _ => false }}").unwrap();
                        }
                    }
                    tests.push_str("}\n");
                }
                tests
            }
        }
    };
}

xml_tests!(radio, "radio.rs", "",);
xml_tests!(characters, "characters.rs", "namespaced: true, ", namespaced: true);

#[allow(dead_code)]
mod gpu {
    use pz_render::{
        gl,
        model::{MeshKind, ModelPass, VehicleShader},
    };
    use std::fmt::Write;
    include!("frame.rs");

    // The extracted methods only access these fields of FrameBuilder.
    struct FrameBuilder {
        batches: Vec<Batch>,
        passes: Vec<PassDesc>,
        indices: Vec<u32>,
        target: PassTarget,
        viewport: (u32, u32),
        origin: (u32, u32),
    }

    fn check(tests: &mut String, frame: &FrameBuilder) {
        writeln!(tests, "    assert f.passes.len() == {}", frame.passes.len()).unwrap();
        writeln!(
            tests,
            "    assert f.batches.len() == {}",
            frame.batches.len()
        )
        .unwrap();
        for (i, pass) in frame.passes.iter().enumerate() {
            writeln!(
                tests,
                "    assert f.passes[{i}].batches.0 == {} && f.passes[{i}].batches.1 == {}",
                pass.batches.start, pass.batches.end
            )
            .unwrap();
        }
        let i = frame.batches.len() - 1;
        let batch = &frame.batches[i];
        writeln!(
            tests,
            "    assert f.batches[{i}].indices.0 == {} && f.batches[{i}].indices.1 == {}",
            batch.indices.start, batch.indices.end
        )
        .unwrap();
        writeln!(
            tests,
            "    assert f.batches[{i}].stencil_ref == {}",
            batch.stencil_ref
        )
        .unwrap();
        for (name, present) in [
            ("vehicle", batch.vehicle.is_some()),
            ("model", batch.model.is_some()),
            ("outline", batch.outline.is_some()),
            ("vision", batch.vision.is_some()),
        ] {
            writeln!(
                tests,
                "    assert f.batches[{i}].{name}.is_some() == {present}"
            )
            .unwrap();
        }
    }

    pub fn tests() -> String {
        let mut tests = String::from("namespace ba_pz_gpu\n");
        for switch in [false, true] {
            let mut frame = FrameBuilder {
                batches: vec![],
                passes: vec![],
                indices: vec![2, 4, 6],
                target: PassTarget::Main,
                viewport: (0, 0),
                origin: (0, 0),
            };
            let st = GlState {
                stencil_ref: 17,
                ..GlState::default()
            };
            writeln!(tests, "test \"draw batches switch target {switch}\" {{").unwrap();
            tests.push_str("    let f = FrameBuilder_default()\n    f.indices = [2, 4, 6]\n    let st = state__GlState_default()\n    st.stencil_ref = 17\n");
            let vehicle = vehicle::VehicleKey {
                kind: MeshKind::Static,
                shader: VehicleShader::Wheel,
                reflect: false,
                invert_x: true,
                target: TargetKind::Main,
            };
            frame.push_vehicle(vehicle, 123, 4, [7; 10], &st);
            tests.push_str("    let vehicle = VehicleKey { kind: .Static, shader: .Wheel, reflect: false, invert_x: true, target: .Main }\n    FrameBuilder_push_vehicle(mut f, vehicle, 123, 4, [7u32; 10], st)\n");
            check(&mut tests, &frame);
            frame.push_outline(
                outline::Op::Thicken {
                    vertical: true,
                    uniform: 5,
                },
                &st,
            );
            tests.push_str("    FrameBuilder_push_outline(mut f, Op.Thicken { vertical: true, uniform: 5 }, st)\n");
            check(&mut tests, &frame);
            if switch {
                frame.target = PassTarget::Offscreen;
                tests.push_str("    f.target = PassTarget.Offscreen\n");
            }
            frame.push_vision(
                vispoly::Op::Polygon {
                    start: 3,
                    end: 6,
                    uniform: 8,
                },
                &st,
            );
            tests.push_str("    FrameBuilder_push_vision(mut f, Op_2.Polygon { start: 3, end: 6, uniform: 8 }, st)\n");
            check(&mut tests, &frame);
            frame.target = PassTarget::Main;
            let model = model::ModelKey {
                kind: MeshKind::Static,
                pass: ModelPass::AnimatedModelCullBack,
                target: TargetKind::Main,
            };
            frame.push_model(model, 23, 42, Some(57), &st);
            tests.push_str("    f.target = PassTarget.Main\n    let model = ModelKey { kind: .Static, pass: .AnimatedModelCullBack, target: .Main }\n    FrameBuilder_push_model(mut f, model, 23, 42, .Some(57), st)\n");
            check(&mut tests, &frame);
            writeln!(
                tests,
                "    assert f.batches[3].texture == Option<u32>.Some({})",
                frame.batches[3].texture.unwrap()
            )
            .unwrap();
            tests.push_str("}\n");
        }
        tests
    }
}

pub fn generate(output: &Path) -> std::io::Result<()> {
    for (name, tests) in [
        ("datagrams", datagrams()),
        ("radio", radio::tests()),
        ("characters", characters::tests()),
        ("frame", gpu::tests()),
    ] {
        std::fs::write(output.join(format!("slice_{name}_test.blood")), tests)?;
    }
    Ok(())
}
