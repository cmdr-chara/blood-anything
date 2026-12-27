//! Rust-oracle proofs for PZ bodies unlocked by named `Option` callbacks.
//!
//! Private helpers are extracted byte-for-byte by `pz_option_callbacks.sh`.
//! For private containers that Rust visibility rules prevent the oracle from
//! constructing directly, the extraction is placed in a local replica with
//! the fields read by each method; the oracle output is then compared against the real
//! translated Blood body and state layout.

fn q(text: &str) -> String {
    format!("{text:?}").replace('$', r"\u{24}")
}

fn blood_f32_bits(value: f32) -> String {
    format!("{}u32", value.to_bits())
}

mod text_callbacks {
    use std::fmt::Write as _;
    include!("trim_trailing_empty_extracted.rs");
    include!("java_split_newlines_extracted.rs");

    fn u16_vec_text(values: &[u16]) -> String {
        format!("{:?}", values)
    }

    fn nested_u16_vec_text(values: &[Vec<u16>]) -> String {
        let inner = values
            .iter()
            .map(|v| u16_vec_text(v))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{inner}]")
    }

    pub fn tests() -> String {
        let cases: Vec<Vec<u16>> = vec![
            b"a\nb".iter().map(|&b| b as u16).collect(),
            b"a\r\nb\r\n".iter().map(|&b| b as u16).collect(),
            b"\n\n".iter().map(|&b| b as u16).collect(),
            b"a\rb".iter().map(|&b| b as u16).collect(),
            "猫\r\n🙂\n\nend".encode_utf16().collect(),
            vec![],
            b"a\n\n\n".iter().map(|&b| b as u16).collect(),
            b"\r\n".iter().map(|&b| b as u16).collect(),
        ];
        let mut out = String::from("namespace ba_pz_text\n");
        for (n, input) in cases.iter().enumerate() {
            let expected = java_split_newlines(input);
            write!(
                out,
                "test \"java split newlines {n}\" {{\n    let input: Vec<u16> = {}\n    let expected: Vec<Vec<u16>> = {}\n    assert java_split_newlines(input) == expected\n}}\n",
                u16_vec_text(input),
                nested_u16_vec_text(&expected),
            )
            .unwrap();
        }
        let trim_cases: Vec<Vec<Vec<u16>>> = vec![
            vec![],
            vec![vec![]],
            vec![vec![], vec![]],
            vec![vec![97], vec![]],
            vec![vec![97], vec![], vec![]],
            vec![vec![], vec![98]],
            vec![vec![0x732b], vec![], vec![0xd83d, 0xde42], vec![]],
        ];
        for (n, input) in trim_cases.iter().enumerate() {
            let copy = trim_trailing_empty(input.clone());
            write!(
                out,
                "test \"trim trailing empty {n}\" {{\n    let input: Vec<Vec<u16>> = {}\n    let expected: Vec<Vec<u16>> = {}\n    assert trim_trailing_empty(move input.clone()) == expected\n    assert input == {}\n}}\n",
                nested_u16_vec_text(input),
                nested_u16_vec_text(&copy),
                nested_u16_vec_text(input),
            )
            .unwrap();
        }
        out
    }
}

mod cell_callbacks {
    use pz_world::java::parse_int;
    pub type JavaResult<T> = Result<T, String>;
    include!("cell_int_extracted.rs");

    pub fn tests() -> String {
        let cases: Vec<Option<&str>> = vec![
            None,
            Some(""),
            Some("0"),
            Some("42"),
            Some("-42"),
            Some("+42"),
            Some(" 42"),
            Some("42 "),
            Some("2147483647"),
            Some("-2147483648"),
            Some("2147483648"),
            Some("-2147483649"),
            Some("0042"),
            Some("4x2"),
            Some("猫"),
        ];
        let mut out = String::from("namespace ba_pz_world\n");
        for (n, input) in cases.iter().enumerate() {
            let expected = int(*input);
            let arg = match input {
                Some(s) => format!("Option<str>.Some({})", super::q(s)),
                None => "Option<str>.None".to_string(),
            };
            let assertion = match expected {
                Ok(v) => format!(
                    "    assert match (try int({arg})) {{ .Ok(v) => v == {v}i32, .Err(e) => false }}\n"
                ),
                Err(e) => format!(
                    "    assert match (try int({arg})) {{ .Err(err) => err.value == {}, .Ok(v) => false }}\n",
                    super::q(&e)
                ),
            };
            out.push_str(&format!("test \"cell int {n}\" {{\n{assertion}}}\n"));
        }
        out
    }
}

mod population_callbacks {
    use pz_characters::population::beard_styles::BeardStyle;
    use pz_characters::population::clothing_decals::ClothingDecal;
    use pz_characters::population::hair_styles::{HairStyle, HairStyleAlternate};

    fn opt_text(value: &Option<String>) -> String {
        match value {
            Some(s) => format!("Option<str>.Some({})", super::q(s)),
            None => "Option<str>.None".to_string(),
        }
    }

    fn strings(values: &[String]) -> String {
        format!(
            "[{}]",
            values
                .iter()
                .map(|s| super::q(s))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    pub fn tests() -> String {
        let mut out = String::from("namespace ba_pz_characters\n");
        for (n, model, texture) in [
            (0, None, ""),
            (1, Some(""), "tex"),
            (2, Some("   "), "tex"),
            (3, Some("model"), ""),
            (4, Some("model"), "  "),
            (5, Some("model"), "tex"),
            (6, Some("猫🙂"), "texture"),
            (7, Some("model"), "猫🙂"),
        ] {
            let b = BeardStyle {
                name: format!("beard{n}"),
                model: model.map(str::to_string),
                texture: texture.to_string(),
                level: n,
                trim_choices: vec!["x".into(), "猫".into()],
                grow_reference: n % 2 == 0,
            };
            let expected = b.is_valid();
            out.push_str(&format!(
                "test \"beard valid {n}\" {{\n    let value = BeardStyle {{ name: {}, model: {}, texture: {}, level: {}i32, trim_choices: {}, grow_reference: {} }}\n    assert population__beard_styles__BeardStyle_is_valid(value) == {}\n}}\n",
                super::q(&b.name), opt_text(&b.model), super::q(&b.texture), b.level, strings(&b.trim_choices), b.grow_reference, expected
            ));
        }
        for (n, texture, x, y, w, h) in [
            (0, None, 0, 0, 1, 1),
            (1, Some(""), 0, 0, 1, 1),
            (2, Some("tex"), -1, 0, 1, 1),
            (3, Some("tex"), 0, -1, 1, 1),
            (4, Some("tex"), 0, 0, 0, 1),
            (5, Some("tex"), 0, 0, 1, 0),
            (6, Some("tex"), 0, 0, 1, 1),
            (7, Some("猫🙂"), 7, 0, 2, 3),
        ] {
            let d = ClothingDecal {
                name: Some(format!("decal{n}")),
                texture: texture.map(str::to_string),
                x,
                y,
                width: w,
                height: h,
            };
            let expected = d.is_valid();
            out.push_str(&format!(
                "test \"clothing decal valid {n}\" {{\n    let value = ClothingDecal {{ name: {}, texture: {}, x: {}i32, y: {}i32, width: {}i32, height: {}i32 }}\n    assert population__clothing_decals__ClothingDecal_is_valid(value) == {}\n}}\n",
                opt_text(&d.name), opt_text(&d.texture), d.x, d.y, d.width, d.height, expected
            ));
        }
        for (n, model, texture) in [
            (0, None, ""),
            (1, Some(""), "tex"),
            (2, Some("   "), "tex"),
            (3, Some("model"), ""),
            (4, Some("model"), "  "),
            (5, Some("model"), "tex"),
            (6, Some("猫🙂"), "texture"),
        ] {
            let h = HairStyle {
                name: format!("hair{n}"),
                model: model.map(str::to_string),
                texture: texture.to_string(),
                alternate: vec![HairStyleAlternate {
                    category: Some("cat".into()),
                    style: Some("style".into()),
                }],
                level: n,
                trim_choices: vec![],
                grow_reference: false,
                attached_hair: true,
                no_choose: n % 2 == 0,
            };
            let expected = h.is_valid();
            let alt = h
                .alternate
                .iter()
                .map(|a| {
                    format!(
                        "HairStyleAlternate {{ category: {}, style: {} }}",
                        opt_text(&a.category),
                        opt_text(&a.style)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "test \"hair valid {n}\" {{\n    let value = HairStyle {{ name: {}, model: {}, texture: {}, alternate: [{}], level: {}i32, trim_choices: {}, grow_reference: {}, attached_hair: {}, no_choose: {} }}\n    assert population__hair_styles__HairStyle_is_valid(value) == {}\n}}\n",
                super::q(&h.name), opt_text(&h.model), super::q(&h.texture), alt, h.level, strings(&h.trim_choices), h.grow_reference, h.attached_hair, h.no_choose, expected
            ));
        }
        out
    }
}

mod erosion_callbacks {
    use pz_erosion::data::{CategoryData, SquareData};
    use pz_world::erosion_data::{
        ErosionCategoryData, ErosionExtra, ErosionSquareData, ErosionTop,
    };

    fn blood_i8(v: i8) -> String {
        format!("{v}i8")
    }
    fn blood_i16(v: i16) -> String {
        format!("{v}i16")
    }
    fn blood_i32(v: i32) -> String {
        format!("{v}i32")
    }
    fn blood_extra(extra: &ErosionExtra) -> String {
        match extra {
            ErosionExtra::Grown {
                game_obj,
                max_stage,
                spawn_time,
            } => format!(
                "ba_pz_world.ErosionExtra.Grown {{ game_obj: {}, max_stage: {}, spawn_time: {} }}",
                blood_i8(*game_obj),
                blood_i8(*max_stage),
                blood_i16(*spawn_time)
            ),
            ErosionExtra::NatureGeneric {
                game_obj,
                max_stage,
                spawn_time,
                not_grass,
            } => format!(
                "ba_pz_world.ErosionExtra.NatureGeneric {{ game_obj: {}, max_stage: {}, spawn_time: {}, not_grass: {} }}",
                blood_i8(*game_obj),
                blood_i8(*max_stage),
                blood_i16(*spawn_time),
                not_grass
            ),
            ErosionExtra::NaturePlants {
                game_obj,
                spawn_time,
            } => format!(
                "ba_pz_world.ErosionExtra.NaturePlants {{ game_obj: {}, spawn_time: {} }}",
                blood_i8(*game_obj),
                blood_i16(*spawn_time)
            ),
            ErosionExtra::StreetCracks {
                game_obj,
                max_stage,
                spawn_time,
                cur_id,
                has_grass,
            } => format!(
                "ba_pz_world.ErosionExtra.StreetCracks {{ game_obj: {}, max_stage: {}, spawn_time: {}, cur_id: {}, has_grass: {} }}",
                blood_i8(*game_obj),
                blood_i8(*max_stage),
                blood_i16(*spawn_time),
                blood_i32(*cur_id),
                has_grass
            ),
            ErosionExtra::WallVines {
                game_obj,
                max_stage,
                spawn_time,
                cur_id,
                top,
            } => format!(
                "ba_pz_world.ErosionExtra.WallVines {{ game_obj: {}, max_stage: {}, spawn_time: {}, cur_id: {}, top: {} }}",
                blood_i8(*game_obj),
                blood_i8(*max_stage),
                blood_i16(*spawn_time),
                blood_i32(*cur_id),
                blood_top(top)
            ),
            ErosionExtra::WallCracks {
                game_obj,
                spawn_time,
                cur_id,
                alpha,
                top,
            } => format!(
                "ba_pz_world.ErosionExtra.WallCracks {{ game_obj: {}, spawn_time: {}, cur_id: {}, alpha: {}f32, top: {} }}",
                blood_i8(*game_obj),
                blood_i16(*spawn_time),
                blood_i32(*cur_id),
                alpha,
                blood_top(top)
            ),
            ErosionExtra::Flowerbed { game_obj } => format!(
                "ba_pz_world.ErosionExtra.Flowerbed {{ game_obj: {} }}",
                blood_i8(*game_obj)
            ),
        }
    }

    fn blood_top(top: &Option<ErosionTop>) -> String {
        match top {
            None => "Option<ba_pz_world.ErosionTop>.None".into(),
            Some(t) => format!(
                "Option<ba_pz_world.ErosionTop>.Some(ba_pz_world.ErosionTop {{ game_obj: {}i8, spawn_time: {}i16, cur_id: {}i32, alpha: {}f32 }})",
                t.game_obj, t.spawn_time, t.cur_id, t.alpha
            ),
        }
    }

    fn blood_saved_category(s: &ErosionCategoryData) -> String {
        format!(
            "ba_pz_world.ErosionCategoryData {{ region_id: {}, category_id: {}, do_nothing: {}, has_spawned: {}, stage: {}, disp_season: {}, disp_bloom: {}, extra: {} }}",
            blood_i8(s.region_id),
            blood_i8(s.category_id),
            s.do_nothing,
            s.has_spawned,
            blood_i32(s.stage),
            blood_i8(s.disp_season),
            s.disp_bloom,
            blood_extra(&s.extra)
        )
    }

    fn category_assertions(out: &mut String, value: &CategoryData, prefix: &str) {
        use std::fmt::Write as _;
        writeln!(
            out,
            "    assert {prefix}.region_id == {}i32",
            value.region_id
        )
        .unwrap();
        writeln!(
            out,
            "    assert {prefix}.category_id == {}i32",
            value.category_id
        )
        .unwrap();
        writeln!(
            out,
            "    assert {prefix}.do_nothing == {}",
            value.do_nothing
        )
        .unwrap();
        writeln!(
            out,
            "    assert {prefix}.has_spawned == {}",
            value.has_spawned
        )
        .unwrap();
        writeln!(out, "    assert {prefix}.stage == {}i32", value.stage).unwrap();
        writeln!(
            out,
            "    assert {prefix}.disp_season == {}i32",
            value.disp_season
        )
        .unwrap();
        writeln!(
            out,
            "    assert {prefix}.disp_bloom == {}",
            value.disp_bloom
        )
        .unwrap();
        writeln!(out, "    assert {prefix}.game_obj == {}i32", value.game_obj).unwrap();
        writeln!(
            out,
            "    assert {prefix}.max_stage == {}i32",
            value.max_stage
        )
        .unwrap();
        writeln!(
            out,
            "    assert {prefix}.spawn_time == {}i32",
            value.spawn_time
        )
        .unwrap();
        writeln!(out, "    assert {prefix}.cur_id == {}i32", value.cur_id).unwrap();
        writeln!(out, "    assert {prefix}.has_grass == {}", value.has_grass).unwrap();
        writeln!(out, "    assert {prefix}.not_grass == {}", value.not_grass).unwrap();
        writeln!(
            out,
            "    assert {prefix}.alpha.to_bits() == {}",
            super::blood_f32_bits(value.alpha)
        )
        .unwrap();
        match &value.has_top {
            None => writeln!(
                out,
                "    assert match {prefix}.has_top {{ .Some(topbox) => false, .None => true }}"
            )
            .unwrap(),
            Some(top) => {
                writeln!(
                    out,
                    "    assert match {prefix}.has_top {{ .Some(topbox) => true, .None => false }}"
                )
                .unwrap();
                writeln!(out, "    assert match {prefix}.has_top {{ .Some(topbox) => topbox.get().game_obj == {}i32, .None => false }}", top.game_obj).unwrap();
            }
        }
    }

    pub fn tests() -> String {
        let saved_cases = vec![
            ErosionCategoryData {
                region_id: 0,
                category_id: 0,
                do_nothing: true,
                has_spawned: true,
                stage: -3,
                disp_season: 2,
                disp_bloom: true,
                extra: ErosionExtra::Grown {
                    game_obj: -5,
                    max_stage: 7,
                    spawn_time: -123,
                },
            },
            ErosionCategoryData {
                region_id: 0,
                category_id: 3,
                do_nothing: false,
                has_spawned: false,
                stage: 9,
                disp_season: -1,
                disp_bloom: false,
                extra: ErosionExtra::NatureGeneric {
                    game_obj: 11,
                    max_stage: 4,
                    spawn_time: 321,
                    not_grass: true,
                },
            },
            ErosionCategoryData {
                region_id: 0,
                category_id: 2,
                do_nothing: false,
                has_spawned: true,
                stage: 1,
                disp_season: 0,
                disp_bloom: true,
                extra: ErosionExtra::NaturePlants {
                    game_obj: -2,
                    spawn_time: 55,
                },
            },
            ErosionCategoryData {
                region_id: 1,
                category_id: 0,
                do_nothing: false,
                has_spawned: true,
                stage: 4,
                disp_season: 1,
                disp_bloom: false,
                extra: ErosionExtra::StreetCracks {
                    game_obj: 3,
                    max_stage: 8,
                    spawn_time: 99,
                    cur_id: -77,
                    has_grass: true,
                },
            },
            ErosionCategoryData {
                region_id: 2,
                category_id: 0,
                do_nothing: false,
                has_spawned: false,
                stage: 2,
                disp_season: 3,
                disp_bloom: true,
                extra: ErosionExtra::WallVines {
                    game_obj: 4,
                    max_stage: 6,
                    spawn_time: 77,
                    cur_id: 88,
                    top: Some(ErosionTop {
                        game_obj: 9,
                        spawn_time: 10,
                        cur_id: 11,
                        alpha: 0.25,
                    }),
                },
            },
            ErosionCategoryData {
                region_id: 2,
                category_id: 1,
                do_nothing: true,
                has_spawned: false,
                stage: 0,
                disp_season: 0,
                disp_bloom: false,
                extra: ErosionExtra::WallCracks {
                    game_obj: 5,
                    spawn_time: 66,
                    cur_id: 44,
                    alpha: -0.5,
                    top: None,
                },
            },
            ErosionCategoryData {
                region_id: 3,
                category_id: 0,
                do_nothing: false,
                has_spawned: true,
                stage: 6,
                disp_season: -2,
                disp_bloom: true,
                extra: ErosionExtra::Flowerbed { game_obj: -9 },
            },
        ];
        let mut out = String::from("namespace ba_pz_erosion\n");
        for (n, saved) in saved_cases.iter().enumerate() {
            let converted = CategoryData::from_saved(saved);
            out.push_str(&format!("test \"category from saved {n}\" {{\n    let converted = data__CategoryData_from_saved({})\n", blood_saved_category(saved)));
            category_assertions(&mut out, &converted, "converted");
            out.push_str("}\n");
        }
        for (n, init, do_nothing, noise, soil, magic) in [
            (0, false, false, 0i8, 0i8, 0i8),
            (1, true, false, 127, -128, 33),
            (2, true, true, -1, 42, -17),
        ] {
            let regions = if n == 0 {
                vec![]
            } else {
                vec![saved_cases[n % saved_cases.len()].clone()]
            };
            let saved = ErosionSquareData {
                init,
                do_nothing,
                noise_main_byte: noise,
                soil,
                magic_num_byte: magic,
                regions,
            };
            let converted = SquareData::from_saved(&saved);
            let region_text = saved
                .regions
                .iter()
                .map(blood_saved_category)
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!("test \"square from saved {n}\" {{\n    let converted = data__SquareData_from_saved(ba_pz_world.ErosionSquareData {{ init: {}, do_nothing: {}, noise_main_byte: {}, soil: {}, magic_num_byte: {}, regions: [{}] }})\n", init, do_nothing, blood_i8(noise), blood_i8(soil), blood_i8(magic), region_text));
            use std::fmt::Write as _;
            writeln!(out, "    assert converted.init == {}", converted.init).unwrap();
            writeln!(
                out,
                "    assert converted.do_nothing == {}",
                converted.do_nothing
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.noise_main_byte == {}i8",
                converted.noise_main_byte
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.noise_main.to_bits() == {}",
                super::blood_f32_bits(converted.noise_main)
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.noise_main_int == {}i32",
                converted.noise_main_int
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.noise_kudzu.to_bits() == {}",
                super::blood_f32_bits(converted.noise_kudzu)
            )
            .unwrap();
            writeln!(out, "    assert converted.soil == {}i32", converted.soil).unwrap();
            writeln!(
                out,
                "    assert converted.magic_num_byte == {}i8",
                converted.magic_num_byte
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.magic_num.to_bits() == {}",
                super::blood_f32_bits(converted.magic_num)
            )
            .unwrap();
            writeln!(
                out,
                "    assert converted.regions.len() == {}u64",
                converted.regions.len()
            )
            .unwrap();
            for (i, region) in converted.regions.iter().enumerate() {
                category_assertions(&mut out, region, &format!("converted.regions[{i}]"));
            }
            out.push_str("}\n");
        }
        out
    }
}

mod skeleton_callbacks {
    use pz_anim::skeleton::{Skeleton, SkinningBone};
    use pz_ragdoll::skeleton_bone::{self as sb, COUNT};

    struct RagdollBuilderReplica {
        bone_hierarchy: Vec<i32>,
    }

    include!("ragdoll_hierarchy_method_extracted.rs");

    fn skeleton_case() -> Skeleton {
        let names = [
            Some("Dummy01"),
            Some("Bip01"),
            Some("Bip01_Pelvis"),
            Some("Bip01_Pelvis"),
            Some("unknown"),
            None,
            Some("Bip01_Head"),
        ];
        let parents = [None, Some(0), Some(1), Some(1), Some(2), Some(2), Some(4)];
        let bones = names
            .iter()
            .zip(parents)
            .enumerate()
            .map(|(i, (name, parent))| SkinningBone {
                name: name.map(str::to_string),
                index: i,
                parent,
                children: vec![],
            })
            .collect();
        Skeleton {
            bones,
            root_bones: vec![0],
            bone_indices: std::collections::HashMap::new(),
            bind_pose: vec![],
            inverse_bind_pose: vec![],
            bone_offset: vec![],
        }
    }

    fn blood_skeleton(skeleton: &Skeleton) -> String {
        let bones = skeleton.bones.iter().map(|b| {
            let name = match &b.name { Some(n) => format!("Option<str>.Some({})", super::q(n)), None => "Option<str>.None".into() };
            let parent = match b.parent { Some(p) => format!("Option<u64>.Some({p}u64)"), None => "Option<u64>.None".into() };
            let children = b.children.iter().map(|c| format!("{c}u64")).collect::<Vec<_>>().join(", ");
            format!("ba_pz_anim.SkinningBone {{ name: {name}, index: {}u64, parent: {parent}, children: [{children}] }}", b.index)
        }).collect::<Vec<_>>().join(", ");
        let roots = skeleton
            .root_bones
            .iter()
            .map(|r| format!("{r}u64"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "ba_pz_anim.Skeleton {{ bones: [{bones}], root_bones: [{roots}], bone_indices: Map.new(), bind_pose: [], inverse_bind_pose: [], bone_offset: [] }}"
        )
    }

    pub fn tests() -> String {
        let skeleton = skeleton_case();
        let skel = blood_skeleton(&skeleton);
        let mut out = String::from("namespace ba_pz_ragdoll\n");
        for sbv in [0usize, 1, 2, 6, 34, 35] {
            let expected = sb::find_bone(&skeleton, sbv);
            let expected_text = match expected {
                Some(v) => format!("Option<u64>.Some({v}u64)"),
                None => "Option<u64>.None".into(),
            };
            out.push_str(&format!("test \"find bone {sbv}\" {{\n    let skeleton = {skel}\n    assert find_bone(skeleton, {sbv}u64) == {expected_text}\n}}\n"));
        }
        for bone in [0usize, 1, 2, 3, 6, 99] {
            let expected = sb::parent_skeleton_bone_index(&skeleton, bone);
            out.push_str(&format!("test \"parent skeleton bone {bone}\" {{\n    let skeleton = {skel}\n    assert parent_skeleton_bone_index(skeleton, {bone}u64) == {expected}i32\n}}\n"));
        }
        let mut builder = RagdollBuilderReplica {
            bone_hierarchy: vec![99; COUNT * 7],
        };
        builder.skeleton_hierarchy(&skeleton);
        let initial = vec![99; COUNT * 7]
            .iter()
            .map(|v| format!("{v}i32"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("test \"ragdoll skeleton hierarchy state\" {{\n    let skeleton = {skel}\n    let builder = RagdollBuilder {{ bone_hierarchy: [{initial}], bone_transform_data: [], pelvis_bone: Option<u64>.None, head_bone: Option<u64>.None, left_shoulder: Option<u64>.None, right_shoulder: Option<u64>.None, mass: 70.0f32, vehicle_body_dynamics_params: [0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32] }}\n    builder__RagdollBuilder_skeleton_hierarchy(mut builder, skeleton)\n    assert builder.bone_hierarchy.len() == {}u64\n", builder.bone_hierarchy.len()));
        for (i, value) in builder.bone_hierarchy.iter().enumerate() {
            out.push_str(&format!(
                "    assert builder.bone_hierarchy[{i}] == {value}i32\n"
            ));
        }
        out.push_str("}\n");
        out
    }
}

mod anim_transition_callbacks {
    use pz_anim::vars::is_null_or_whitespace;

    struct AnimTransitionReplica {
        anim_name: Option<String>,
    }

    include!("has_anim_method_extracted.rs");

    fn blood_refcell_vec() -> &'static str {
        "Ext_std__cell__RefCell { borrow: 0i64, value: Ext_std__cell__UnsafeCell { value: [] } }"
    }

    pub fn tests() -> String {
        let cases: Vec<Option<&str>> = vec![
            None,
            Some(""),
            Some(" "),
            Some("\t\n"),
            Some("\u{a0}"),
            Some("walk"),
            Some("猫🙂"),
            Some(" walk "),
            Some("\u{a0}x"),
        ];
        let mut out = String::from("namespace ba_pz_anim\n");
        for (n, name) in cases.iter().enumerate() {
            let replica = AnimTransitionReplica {
                anim_name: name.map(str::to_string),
            };
            let expected = replica.has_anim();
            let opt = match name {
                Some(s) => format!("Option<str>.Some({})", super::q(s)),
                None => "Option<str>.None".into(),
            };
            let none = "Option<str>.None";
            out.push_str(&format!("test \"anim transition has anim {n}\" {{\n    let transition = AnimTransition {{ source: {none}, target: {none}, anim_name: {opt}, deferred_bone_name: {none}, deferred_bone_axis: BoneAxis.Y, use_defered_rotation: false, use_deferred_movement: true, deferred_rotation_scale: 1.0f32, sync_adjust_time: 0.0f32, blend_in_time: 1.0f32, blend_out_time: 1.0f32, speed_scale: 1.0f32, parsed: false, conditions: {} }}\n    assert animset__AnimTransition_has_anim(transition) == {expected}\n    assert animset__AnimTransition_has_anim(transition.clone()) == {expected}\n}}\n", blood_refcell_vec()));
        }
        out
    }
}

mod moodle_callbacks {
    use pz_scripts::ScriptResult;
    use pz_scripts::registry::{RegistryKey, ResourceLocation};

    const MAX: i32 = pz_characters::character::moodles::MoodleLevel::MaxMoodleLevel as i32;

    struct MoodleReplica {
        moodle_type: RegistryKey,
        moodle_level: i32,
    }
    include!("moodle_level_method_extracted.rs");
    type Moodle = MoodleReplica;

    struct MoodlesReplica {
        moodles: Vec<MoodleReplica>,
    }
    include!("moodle_methods_extracted.rs");

    fn key(namespace: &str, path: &str) -> RegistryKey {
        RegistryKey {
            location: ResourceLocation::new(namespace, path).unwrap(),
            name: path.into(),
            item_key: None,
        }
    }

    fn blood_key(path: &str) -> String {
        format!(
            "ba_pz_scripts.RegistryKey {{ location: ba_pz_scripts.ResourceLocation {{ r#namespace: \"moodle\", path: {} }}, name: {}, item_key: Option<str>.None }}",
            super::q(path),
            super::q(path)
        )
    }

    fn blood_moodle(path: &str, level: i32) -> String {
        format!(
            "Moodle {{ moodle_type: {}, type_field: Option<str>.None, moodle_level: {level}i32, pain_timer: 0i32, chevron_color: ChevronColor.White, chevron_is_up: true, chevron_count: 0i32, cant_sprint_timer: 120i32 }}",
            blood_key(path)
        )
    }

    pub fn tests() -> String {
        let moodles = MoodlesReplica {
            moodles: vec![
                MoodleReplica {
                    moodle_type: key("moodle", "alpha"),
                    moodle_level: 1,
                },
                MoodleReplica {
                    moodle_type: key("moodle", "beta"),
                    moodle_level: 4,
                },
                MoodleReplica {
                    moodle_type: key("moodle", "alpha"),
                    moodle_level: 3,
                },
            ],
        };
        let list = [
            blood_moodle("alpha", 1),
            blood_moodle("beta", 4),
            blood_moodle("alpha", 3),
        ]
        .join(", ");
        let mut out = String::from("namespace ba_pz_characters\n");
        for (n, query) in [None, Some("alpha"), Some("beta"), Some("gamma")]
            .iter()
            .enumerate()
        {
            let keyv = query.map(|p| key("moodle", p));
            let level = moodles.moodle_level(keyv.as_ref());
            let max = moodles.is_max_moodle_level(keyv.as_ref());
            let arg = match query {
                Some(p) => format!("Option<ba_pz_scripts.RegistryKey>.Some({})", blood_key(p)),
                None => "Option<ba_pz_scripts.RegistryKey>.None".into(),
            };
            let level_assert = match level {
                Ok(v) => format!(
                    "    assert match (try character__moodles__Moodles_moodle_level(state.clone(), {arg})) {{ .Ok(v) => v == {v}i32, .Err(e) => false }}\n"
                ),
                Err(e) => format!(
                    "    assert match (try character__moodles__Moodles_moodle_level(state.clone(), {arg})) {{ .Err(err) => err.value.field0 == {}, .Ok(v) => false }}\n",
                    super::q(&e.0)
                ),
            };
            let max_assert = match max {
                Ok(v) => format!(
                    "    assert match (try character__moodles__Moodles_is_max_moodle_level(state.clone(), {arg})) {{ .Ok(v) => v == {v}, .Err(e) => false }}\n"
                ),
                Err(e) => format!(
                    "    assert match (try character__moodles__Moodles_is_max_moodle_level(state.clone(), {arg})) {{ .Err(err) => err.value.field0 == {}, .Ok(v) => false }}\n",
                    super::q(&e.0)
                ),
            };
            out.push_str(&format!("test \"moodle option level {n}\" {{\n    let state = Moodles {{ moodles_state_changed: false, moodles: [{list}] }}\n{level_assert}{max_assert}    assert state.moodles.len() == 3u64\n    assert state.moodles_state_changed == false\n}}\n"));
        }
        out
    }
}

mod pack_callbacks {
    use pz_anim::math::{Quaternion, Vector3f};
    use pz_anim::player::AnimationPlayer;
    use pz_engine::world_ragdolls::pack_target_skeleton;
    use pz_model::SkinningData;
    use pz_ragdoll::skeleton_bone::SKELETON_BONES;
    use std::collections::HashMap;
    use std::rc::Rc;

    fn bf(v: f32) -> String {
        format!("f32.from_bits({}u32)", v.to_bits())
    }

    fn vec3(v: Vector3f) -> String {
        format!(
            "ba_pz_anim.Vector3f {{ x: {}, y: {}, z: {} }}",
            bf(v.x),
            bf(v.y),
            bf(v.z)
        )
    }

    fn quat(v: Quaternion) -> String {
        format!(
            "ba_pz_anim.Quaternion {{ x: {}, y: {}, z: {}, w: {} }}",
            bf(v.x),
            bf(v.y),
            bf(v.z),
            bf(v.w)
        )
    }

    fn bone_transform(pos: Vector3f, rot: Quaternion) -> String {
        let zero = bf(0.0);
        let one = bf(1.0);
        let matrix = format!(
            "ba_pz_anim.Matrix4f {{ m00: {one}, m01: {zero}, m02: {zero}, m03: {zero}, m10: {zero}, m11: {one}, m12: {zero}, m13: {zero}, m20: {zero}, m21: {zero}, m22: {one}, m23: {zero}, m30: {zero}, m31: {zero}, m32: {zero}, m33: {one} }}"
        );
        format!(
            "ba_pz_anim.BoneTransform {{ matrix_valid: false, matrix: {matrix}, prs_valid: true, pos: {}, rot: {}, scale: ba_pz_anim.Vector3f {{ x: {one}, y: {one}, z: {one} }} }}",
            vec3(pos),
            quat(rot)
        )
    }

    fn animator_transform(pos: Vector3f, rot: Quaternion) -> String {
        let t = bone_transform(pos, rot);
        format!(
            "ba_pz_anim.AnimatorsBoneTransform {{ transform: {t}, blend_weight: 0.0f32, twist: 0.0f32, time_delta: -1.0f32, previous: {t}, previous_blend_weight: 0.0f32, previous_twist: 0.0f32 }}"
        )
    }

    pub struct PackCase {
        pub player: AnimationPlayer,
        pub positions: Vec<Vector3f>,
        pub rotations: Vec<Quaternion>,
    }

    fn make_case(angle: f32, present: usize, customize: bool) -> PackCase {
        let mut indices = HashMap::new();
        let hierarchy: Vec<i32> = (0..present)
            .map(|i| if i == 0 { -1 } else { i as i32 - 1 })
            .collect();
        for i in 0..present {
            indices.insert(SKELETON_BONES[i].to_string(), i as i32);
        }
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let skinning = SkinningData {
            bind_pose: vec![identity; present],
            inverse_bind_pose: vec![identity; present],
            bone_offset: vec![identity; present],
            skeleton_hierarchy: hierarchy,
            bone_indices: indices,
            animation_clips: HashMap::new(),
        };
        let mut player = AnimationPlayer::new(Rc::new(skinning));
        player.set_angle(angle);
        let mut positions = vec![Vector3f::ZERO; present];
        let mut rotations = vec![Quaternion::IDENTITY; present];
        if customize {
            let values = [
                (1.25f32, -2.5f32, 3.75f32),
                (-0.0f32, 0.5f32, -7.0f32),
                (123456.0f32, -0.25f32, 8.0f32),
            ];
            let rots = [
                (0.1f32, -0.2f32, 0.3f32, 0.9f32),
                (-0.0f32, 0.0f32, -1.5f32, 2.0f32),
                (1.0f32, 2.0f32, 3.0f32, -4.0f32),
            ];
            for (i, (p, r)) in values.into_iter().zip(rots).enumerate() {
                positions[i] = Vector3f {
                    x: p.0,
                    y: p.1,
                    z: p.2,
                };
                rotations[i] = Quaternion {
                    x: r.0,
                    y: r.1,
                    z: r.2,
                    w: r.3,
                };
            }
        }
        for i in 0..present {
            player.bone_transforms[i]
                .transform
                .set_prs(positions[i], rotations[i], Vector3f::ONE);
        }
        PackCase {
            player,
            positions,
            rotations,
        }
    }

    fn blood_skeleton(player: &AnimationPlayer) -> String {
        let skel = player.skeleton();
        let bones = skel.bones.iter().map(|b| {
            let name = match &b.name { Some(n) => format!("Option<str>.Some({})", super::q(n)), None => "Option<str>.None".into() };
            let parent = match b.parent { Some(p) => format!("Option<u64>.Some({p}u64)"), None => "Option<u64>.None".into() };
            let children = b.children.iter().map(|c| format!("{c}u64")).collect::<Vec<_>>().join(", ");
            format!("ba_pz_anim.SkinningBone {{ name: {name}, index: {}u64, parent: {parent}, children: [{children}] }}", b.index)
        }).collect::<Vec<_>>().join(", ");
        let roots = skel
            .root_bones
            .iter()
            .map(|r| format!("{r}u64"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "ba_pz_anim.Skeleton {{ bones: [{bones}], root_bones: [{roots}], bone_indices: Map.new(), bind_pose: [], inverse_bind_pose: [], bone_offset: [] }}"
        )
    }

    fn blood_player(case: &PackCase) -> String {
        let player = &case.player;
        let hierarchy = player
            .skinning_data()
            .skeleton_hierarchy
            .iter()
            .map(|v| format!("{v}i32"))
            .collect::<Vec<_>>()
            .join(", ");
        let transforms = (0..case.positions.len())
            .map(|i| animator_transform(case.positions[i], case.rotations[i]))
            .collect::<Vec<_>>()
            .join(", ");
        let v0 = "ba_pz_anim.Vector2 { x: 0.0f32, y: 0.0f32 }";
        let v3z = "ba_pz_anim.Vector3f { x: 0.0f32, y: 0.0f32, z: 0.0f32 }";
        format!(
            "ba_pz_anim.AnimationPlayerView {{ skinning: ba_pz_model.SkinningData {{ bind_pose: [], inverse_bind_pose: [], bone_offset: [], skeleton_hierarchy: [{hierarchy}], bone_indices: Map.new(), animation_clips: Map.new() }}, skeleton: {}, bone_transforms_need_first_frame: false, bone_transforms_time_delta: 0.0f32, bone_transforms: [{transforms}], model_transforms: [], ragdoll_animation_clip: .None, ragdoll_animation_weight: 0.0f32, ragdolling: false, ragdoll_simulation_active: false, shared_skele_repo: .None, current_shared_track: .None, angle: {}, target_angle: 0.0f32, character_allows_twist: false, twist_angle: 0.0f32, shoulder_twist_angle: 0.0f32, shoulder_twist_weight: 0.0f32, target_twist_angle: 0.0f32, max_twist_angle: 0.0f32, excess_twist: 0.0f32, angle_step_delta: 0.0f32, angle_twist_delta: 0.0f32, do_blending: false, update_bones: false, target_dir: {v0}, reparented_bone_bindings: [], twist_bones: [], counter_rotation_bone: Option<str>.None, dismembered: [], live_entries: ba_pz_anim.LiveAnimationTrackEntries {{ entries: [] }}, deferred_movement: {v0}, deferred_movement_accum: {v0}, deferred_movement_from_ragdoll: {v3z}, deferred_rotation_weight: 0.0f32, deferred_angle_delta: 0.0f32, target_grapple_pos: {v3z}, target_grapple_rotation: {v0}, grapple_offset: {v3z}, next_track_id: 0u32, events: [], is_aiming: false, debug: ba_pz_anim.AnimDebugOptions {{ no_bone_masks: false, no_bone_twists: false, zero_counter_rotation_bone: false, deferred_rotations_only: false, shared_skeles_enabled: false, shared_skeles_allow_lerping: false, allow_early_transition_out: false, disable_animation_blends: false, allow_anim_node_override: false, keep_at_origin: false }}, interpolate_anims: false, multiplier_bias: 0.0f32, motion_scale: 0.0f32, rotation_scale: 0.0f32, tracks: 0u64 }}",
            blood_skeleton(player),
            bf(player.angle())
        )
    }

    pub fn tests() -> String {
        let cases = [
            ("partial custom", make_case(0.25, 7, true)),
            ("empty skeleton", make_case(-1.5, 0, false)),
        ];
        let mut out = String::from("namespace ba_pz_engine\n");
        for (name, case) in &cases {
            let packed = pack_target_skeleton(&case.player);
            let player_text = blood_player(case);
            out.push_str(&format!("test \"pack target skeleton {name}\" {{\n    let player = {player_text}\n    let packed = pack_target_skeleton(player)\n    assert packed.bone_count == {}i32\n    assert packed.angle.to_bits() == {}\n    assert packed.packed.len() == {}u64\n", packed.bone_count, packed.angle.to_bits(), packed.packed.len()));
            for (i, value) in packed.packed.iter().enumerate() {
                out.push_str(&format!(
                    "    assert packed.packed[{i}].to_bits() == {}u32\n",
                    value.to_bits()
                ));
            }
            out.push_str("}\n");
        }
        out
    }
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(
        output.join("option_text_callbacks_test.blood"),
        text_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_cell_callbacks_test.blood"),
        cell_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_population_callbacks_test.blood"),
        population_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_erosion_callbacks_test.blood"),
        erosion_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_skeleton_callbacks_test.blood"),
        skeleton_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_anim_callbacks_test.blood"),
        anim_transition_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_moodle_callbacks_test.blood"),
        moodle_callbacks::tests(),
    )?;
    std::fs::write(
        output.join("option_pack_callbacks_test.blood"),
        pack_callbacks::tests(),
    )?;
    Ok(())
}
