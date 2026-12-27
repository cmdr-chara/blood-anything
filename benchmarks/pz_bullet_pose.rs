//! Rust/Blood probes for pz-bullet skeleton poses, ragdoll body anchoring and
//! ballistics muzzle rotations. Floating-point expectations are emitted from
//! the real Rust implementation as exact bits.

use pz_bullet::bt::collision_object::CollisionObject;
use pz_bullet::bt::dynamics::world::DiscreteDynamicsWorld;
use pz_bullet::bt::linear_math::{Mat3, Quat, Transform, Vec3};
use pz_bullet::pz::ballistics::PzBallistics;
use pz_bullet::pz::ragdoll::Ragdoll;
use pz_bullet::pz::ragdoll_builder::{BodyPartShape, BoneInfo};
use pz_bullet::pz::ragdoll_script::RagdollScript;
use pz_bullet::pz::ragdoll_skeleton::{Skeleton, SkeletonPose};
use std::fmt::Write;
use std::io;
use std::path::Path;
use std::sync::Arc as Rc;

include!("pose_extracted.rs");

fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

struct StructDecl<'a> {
    params: Vec<String>,
    fields: Vec<(String, String)>,
    text: &'a str,
}

fn struct_decl<'a>(types: &'a str, name: &str) -> Option<StructDecl<'a>> {
    let plain = format!("pub struct {name} {{ ");
    let generic = format!("pub struct {name}<");
    for line in types.lines() {
        let (params, rest) = if let Some(rest) = line.strip_prefix(&plain) {
            (Vec::new(), rest)
        } else if line.starts_with(&generic) {
            let close = line.find('>')?;
            let params = line[generic.len()..close]
                .split(',')
                .map(|part| part.trim().to_string())
                .collect();
            let rest = line[close + 1..].strip_prefix(" { ")?;
            (params, rest)
        } else {
            continue;
        };
        let body = rest.strip_suffix(" }")?;
        let fields = split_top(body)
            .into_iter()
            .map(|field| {
                let (key, ty) = field.split_once(": ").expect("view field");
                (key.to_string(), ty.to_string())
            })
            .collect();
        return Some(StructDecl { params, fields, text: types });
    }
    None
}

fn type_parts(ty: &str) -> (&str, Vec<&str>) {
    let ty = ty.trim();
    let base_end = ty.find(['<', '[', '(']).unwrap_or(ty.len());
    let base = &ty[..base_end];
    if ty[base_end..].starts_with('<') && ty.ends_with('>') {
        (base, split_top(&ty[base_end + 1..ty.len() - 1]))
    } else {
        (base, Vec::new())
    }
}

fn constructor_name(ty: &str, base: &str, args: &[String]) -> String {
    if args.is_empty() {
        base.to_string()
    } else if ty.contains('<') {
        format!("{}<{}>", base, args.join(", "))
    } else {
        base.to_string()
    }
}

fn render_value(
    types: &str,
    ty: &str,
    substitutions: &[(String, String)],
    path: &str,
) -> String {
    let mut ty = ty.trim().to_string();
    for (param, replacement) in substitutions {
        if ty == *param {
            ty = replacement.clone();
        } else {
            ty = ty.replace(&format!("<{param}>"), &format!("<{replacement}>"));
        }
    }
    match ty.as_str() {
        "bool" => return "false".into(),
        "str" => return "\"\"".into(),
        "f32" => return "0.0f32".into(),
        "f64" => return "0.0f64".into(),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => {
            return format!("0{ty}");
        }
        _ => {}
    }
    if ty.starts_with("Vec<") {
        return "[]".into();
    }
    if ty.starts_with("Set<") {
        return "Set.new()".into();
    }
    if ty.starts_with("Map<") {
        return "Map.new()".into();
    }
    if ty.starts_with("Option<") {
        return ".None".into();
    }
    if let Some(inner) = ty
        .strip_prefix("std.Box<")
        .and_then(|s| s.strip_suffix('>'))
    {
        return format!(
            "std.Box.new({})",
            render_value(types, inner, substitutions, path)
        );
    }
    if ty.starts_with('[') && ty.ends_with(']') {
        let inner = &ty[1..ty.len() - 1];
        if let Some((item, count)) = inner.rsplit_once("; ") {
            let value = render_value(types, item, substitutions, path);
            return format!("[{}]", vec![value; count.parse().unwrap()].join(", "));
        }
        return "[]".into();
    }
    if ty.starts_with('(') && ty.ends_with(')') {
        let inner = &ty[1..ty.len() - 1];
        if inner.trim().is_empty() {
            return "()".into();
        }
        let values = split_top(inner)
            .into_iter()
            .map(|part| render_value(types, part, substitutions, path))
            .collect::<Vec<_>>();
        return format!("({})", values.join(", "));
    }

    let (base, args) = type_parts(&ty);
    let decl = struct_decl(types, base)
        .unwrap_or_else(|| panic!("missing view {base} at {path}: {ty}"));
    let args = args.into_iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let child_substitutions = decl
        .params
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect::<Vec<_>>();
    let mut result = format!("{} {{ ", constructor_name(&ty, base, &args));
    for (index, (field, field_ty)) in decl.fields.iter().enumerate() {
        if index != 0 {
            result.push_str(", ");
        }
        let value = render_value(
            decl.text,
            field_ty,
            &child_substitutions,
            &format!("{path}.{field}"),
        );
        write!(result, "{field}: {value}").unwrap();
    }
    result.push_str(" }");
    result
}


fn blood_f32(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn blood_f64(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn vec3_value(v: Vec3) -> String {
    format!(
        "Vec3 {{ x: {}, y: {}, z: {}, w: {} }}",
        blood_f64(v.x), blood_f64(v.y), blood_f64(v.z), blood_f64(v.w)
    )
}

fn mat3_value(m: Mat3) -> String {
    format!(
        "Mat3 {{ el: [{}, {}, {}] }}",
        vec3_value(m.el[0]), vec3_value(m.el[1]), vec3_value(m.el[2])
    )
}

fn transform_value(t: Transform) -> String {
    format!(
        "Transform {{ basis: {}, origin: {} }}",
        mat3_value(t.basis),
        vec3_value(t.origin)
    )
}

fn emit_vec3_assert(test: &mut String, expr: &str, expected: Vec3) {
    for (field, value) in [
        ("x", expected.x),
        ("y", expected.y),
        ("z", expected.z),
        ("w", expected.w),
    ] {
        writeln!(
            test,
            "    assert {expr}.{field}.to_bits() == {}u64",
            value.to_bits()
        )
        .unwrap();
    }
}

fn emit_transform_assert(test: &mut String, expr: &str, expected: Transform) {
    for row in 0..3 {
        emit_vec3_assert(
            test,
            &format!("{expr}.basis.el[{row}]"),
            expected.basis.el[row],
        );
    }
    emit_vec3_assert(test, &format!("{expr}.origin"), expected.origin);
}

fn emit_transforms_assert(test: &mut String, expr: &str, expected: &[Transform]) {
    writeln!(test, "    assert {expr}.len() == {}u64", expected.len()).unwrap();
    for (index, transform) in expected.iter().enumerate() {
        emit_transform_assert(test, &format!("{expr}[{index}]"), *transform);
    }
}

fn rotation_transform(axis: Vec3, angle: f64, origin: Vec3) -> Transform {
    let q = Quat::from_axis_angle(&axis, angle);
    let mut basis = Mat3::IDENTITY;
    basis.set_rotation(&q);
    Transform::new(basis, origin)
}

fn pose_inputs() -> (Vec<i32>, Vec<Transform>) {
    let hierarchy = vec![-1, 0, 1, 1];
    let bind = vec![
        rotation_transform(Vec3::new(0.0, 0.0, 1.0), 0.375, Vec3::new(1.25, -2.5, 3.75)),
        rotation_transform(Vec3::new(1.0, 0.0, 0.0), -0.625, Vec3::new(0.5, 0.25, -1.0)),
        rotation_transform(Vec3::new(0.0, 1.0, 0.0), 1.125, Vec3::new(-0.75, 2.0, 0.125)),
        rotation_transform(Vec3::new(0.0, 0.0, 1.0), -1.5, Vec3::new(2.0, -0.5, 0.75)),
    ];
    (hierarchy, bind)
}

fn emit_skeleton_input(test: &mut String, name: &str, hierarchy: &[i32], bind: &[Transform]) {
    let hierarchy = hierarchy
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let bind = bind
        .iter()
        .map(|t| transform_value(*t))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        test,
        "    let {name} = pz__ragdoll_skeleton__Skeleton_new([{hierarchy}], [{bind}])"
    )
    .unwrap();
}

fn emit_skeleton_assert(test: &mut String, expr: &str, expected: &Skeleton) {
    writeln!(
        test,
        "    assert {expr}.num_bones == {}",
        expected.num_bones
    )
    .unwrap();
    writeln!(
        test,
        "    assert {expr}.bones.len() == {}u64",
        expected.bones.len()
    )
    .unwrap();
    for (index, bone) in expected.bones.iter().enumerate() {
        writeln!(
            test,
            "    assert {expr}.bones[{index}].parent == {}",
            bone.parent
        )
        .unwrap();
        writeln!(
            test,
            "    assert {expr}.bones[{index}].children.len() == {}u64",
            bone.children.len()
        )
        .unwrap();
        for (child_index, child) in bone.children.iter().enumerate() {
            writeln!(
                test,
                "    assert {expr}.bones[{index}].children[{child_index}] == {child}"
            )
            .unwrap();
        }
    }
    emit_transforms_assert(test, &format!("{expr}.bind"), &expected.bind);
    emit_transforms_assert(
        test,
        &format!("{expr}.inverse_absolute"),
        &expected.inverse_absolute,
    );
}

fn emit_pose_assert(test: &mut String, expr: &str, expected: &SkeletonPose, caches: bool) {
    emit_transforms_assert(test, &format!("{expr}.pose"), &expected.pose);
    if caches {
        emit_transforms_assert(test, &format!("{expr}.absolute"), &expected.absolute);
        emit_transforms_assert(test, &format!("{expr}.relative"), &expected.relative);
    }
}

fn skeleton_tests() -> String {
    let mut test = String::from(
        "test \"skeleton construction and absolute pose mutation\" {\n",
    );
    let (hierarchy, bind) = pose_inputs();
    let rust_skeleton = Skeleton::new(&hierarchy, &bind);
    emit_skeleton_input(&mut test, "skeleton", &hierarchy, &bind);
    writeln!(test, "    let constructed = skeleton").unwrap();
    emit_skeleton_assert(&mut test, "constructed", &rust_skeleton);

    let empty = Skeleton::new(&[], &[]);
    writeln!(
        test,
        "    let empty_skeleton = pz__ragdoll_skeleton__Skeleton_new([], [])"
    )
    .unwrap();
    emit_skeleton_assert(&mut test, "empty_skeleton", &empty);

    let targets = [
        rotation_transform(Vec3::new(0.0, 1.0, 0.0), 0.5, Vec3::new(4.0, 5.0, -6.0)),
        rotation_transform(Vec3::new(1.0, 1.0, 0.0), -0.875, Vec3::new(-3.0, 1.5, 2.5)),
        rotation_transform(Vec3::new(0.0, 0.0, 1.0), 1.75, Vec3::new(0.0, -4.0, 1.0)),
        rotation_transform(Vec3::new(1.0, 0.0, 1.0), 2.25, Vec3::new(7.0, 8.0, 9.0)),
    ];

    for (case, bone) in [("root", 0usize), ("nested", 2usize)] {
        let mut rust_pose = SkeletonPose::new(Rc::new(rust_skeleton.clone()));
        rust_pose.set_bone_pose_absolute(bone, &targets[bone]);
        writeln!(test, "    let pose_{case} = pz__ragdoll_skeleton__SkeletonPose_new(skeleton.clone())").unwrap();
        writeln!(
            test,
            "    pz__ragdoll_skeleton__SkeletonPose_set_bone_pose_absolute(mut pose_{case}, {bone}u64, {})",
            transform_value(targets[bone])
        )
        .unwrap();
        emit_pose_assert(&mut test, &format!("pose_{case}"), &rust_pose, true);
    }

    let mut rust_pose = SkeletonPose::new(Rc::new(rust_skeleton.clone()));
    rust_pose.set_skeleton_pose(&targets);
    writeln!(test, "    let whole_pose = pz__ragdoll_skeleton__SkeletonPose_new(skeleton.clone())").unwrap();
    let target_values = targets
        .iter()
        .map(|t| transform_value(*t))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        test,
        "    pz__ragdoll_skeleton__SkeletonPose_set_skeleton_pose(mut whole_pose, [{target_values}])"
    )
    .unwrap();
    emit_pose_assert(&mut test, "whole_pose", &rust_pose, true);
    test.push_str("}\n");
    test
}

fn ballistics_tests() -> String {
    let mut test = String::from("test \"muzzle aim direction exact rotations\" {\n    provide { BaFfi } {\n");
    let inputs = [
        (0.0f32, 0.0f32, 1.0f32),
        (0.0, 0.0, -1.0),
        (1.0, 0.0, 0.0),
        (0.0, 1.0, 0.0),
        (0.5, -0.25, 2.0),
        (-0.0, f32::from_bits(0x38000001), -1.0),
        (f32::from_bits(0x33800001), 0.0, -1.0),
    ];
    for (index, (x, y, z)) in inputs.into_iter().enumerate() {
        let mut rust = PzBallistics {
            id: 17,
            transform: rotation_transform(
                Vec3::new(1.0, 2.0, 3.0),
                0.25,
                Vec3::new(9.0, -8.0, 7.0),
            ),
            range: 12.5,
            aim: Transform::IDENTITY,
            size: 2.0,
            color: Vec3::new(0.25, 0.5, 0.75),
        };
        rust.update_muzzle_aim_direction(x, y, z);
        writeln!(
            test,
            "    let ballistics{index} = PzBallistics {{ id: 17, transform: {}, range: {} , aim: {}, size: {}, color: {} }}",
            transform_value(rotation_transform(Vec3::new(1.0, 2.0, 3.0), 0.25, Vec3::new(9.0, -8.0, 7.0))),
            blood_f64(12.5),
            transform_value(Transform::IDENTITY),
            blood_f64(2.0),
            vec3_value(Vec3::new(0.25, 0.5, 0.75)),
        )
        .unwrap();
        writeln!(
            test,
            "    pz__ballistics__PzBallistics_update_muzzle_aim_direction(mut ballistics{index}, {}, {}, {})",
            blood_f32(x), blood_f32(y), blood_f32(z)
        )
        .unwrap();
        emit_transform_assert(&mut test, &format!("ballistics{index}.transform"), rust.transform);
        emit_transform_assert(&mut test, &format!("ballistics{index}.aim"), rust.aim);
        emit_vec3_assert(&mut test, &format!("ballistics{index}.color"), rust.color);
        writeln!(test, "    assert ballistics{index}.id == {}", rust.id).unwrap();
        writeln!(
            test,
            "    assert ballistics{index}.range.to_bits() == {}u64",
            rust.range.to_bits()
        )
        .unwrap();
        writeln!(
            test,
            "    assert ballistics{index}.size.to_bits() == {}u64",
            rust.size.to_bits()
        )
        .unwrap();
    }
    test.push_str("    }\n}\n");
    test
}

fn bone_info(index: i32, parent: Option<usize>, local: Transform) -> BoneInfo {
    BoneInfo {
        index,
        absolute: Transform::IDENTITY,
        local,
        parent,
    }
}

fn emit_bone_info(test: &mut String, name: &str, info: BoneInfo) {
    let parent = match info.parent {
        Some(parent) => format!("Option<u64>.Some({parent}u64)"),
        None => "Option<u64>.None".into(),
    };
    writeln!(
        test,
        "    let {name} = BoneInfo {{ index: {}, absolute: {}, local: {}, parent: {parent} }}",
        info.index,
        transform_value(info.absolute),
        transform_value(info.local),
    )
    .unwrap();
}

fn builder_tests(types: &str) -> String {
    let mut test = String::from("test \"default skeleton creation replaces builder state\" {\n");
    let (hierarchy, bind) = pose_inputs();
    let infos = vec![
        bone_info(0, None, bind[0]),
        bone_info(1, Some(0), bind[1]),
        bone_info(2, Some(1), bind[2]),
        bone_info(3, Some(1), bind[3]),
    ];
    for n in [0usize, 1, 3, 4] {
        let mut rust = ExtractedRagdollBuilder {
            script: RagdollScript::new(),
            local_transform: Transform::IDENTITY,
            hierarchy: hierarchy.clone(),
            bone_pairs: Vec::new(),
            bone_infos: infos.clone(),
            default_skeleton: None,
            body_part_shapes: Vec::new(),
            shape_generation: 9,
            mass: 70.0,
            friction: 1.5,
            rolling_friction: 0.5,
            jni_once: [false; 3],
        };
        rust.create_default_skeleton(n);
        let expected = rust.default_skeleton.as_ref().unwrap().as_ref().clone();

        let neutral = render_value(types, "RagdollBuilderView", &[], "builder");
        writeln!(test, "    let builder{n} = {neutral}").unwrap();
        writeln!(test, "    builder{n}.shape_generation = 9u64").unwrap();
        writeln!(test, "    builder{n}.mass = {}", blood_f64(70.0)).unwrap();
        writeln!(test, "    builder{n}.friction = {}", blood_f64(1.5)).unwrap();
        writeln!(test, "    builder{n}.rolling_friction = {}", blood_f64(0.5)).unwrap();
        let hierarchy_text = hierarchy
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(test, "    builder{n}.hierarchy = [{hierarchy_text}]").unwrap();
        for (index, info) in infos.iter().enumerate() {
            emit_bone_info(&mut test, &format!("info{n}_{index}"), *info);
        }
        let info_values = (0..infos.len())
            .map(|index| format!("info{n}_{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(test, "    builder{n}.bone_infos = [{info_values}]").unwrap();
        writeln!(
            test,
            "    pz__ragdoll_builder__RagdollBuilder_create_default_skeleton(mut builder{n}, {n}u64)"
        )
        .unwrap();
        writeln!(
            test,
            "    let built{n} = match builder{n}.default_skeleton {{ .Some(s) => s, .None => {{ assert false }} }}"
        )
        .unwrap();
        emit_skeleton_assert(&mut test, &format!("built{n}"), &expected);
        writeln!(test, "    assert builder{n}.shape_generation == 9u64").unwrap();
        writeln!(test, "    assert builder{n}.mass.to_bits() == {}u64", 70.0f64.to_bits()).unwrap();
        writeln!(test, "    assert builder{n}.friction.to_bits() == {}u64", 1.5f64.to_bits()).unwrap();
        writeln!(test, "    assert builder{n}.rolling_friction.to_bits() == {}u64", 0.5f64.to_bits()).unwrap();
        writeln!(test, "    assert builder{n}.hierarchy.len() == {}u64", hierarchy.len()).unwrap();
        for (index, parent) in hierarchy.iter().enumerate() {
            writeln!(test, "    assert builder{n}.hierarchy[{index}] == {parent}").unwrap();
        }
        writeln!(test, "    assert builder{n}.bone_infos.len() == {}u64", infos.len()).unwrap();
        for (index, info) in infos.iter().enumerate() {
            writeln!(test, "    assert builder{n}.bone_infos[{index}].index == {}", info.index).unwrap();
            emit_transform_assert(&mut test, &format!("builder{n}.bone_infos[{index}].local"), info.local);
        }
    }
    test.push_str("}\n");
    test
}

fn ragdoll_tests(types: &str) -> String {
    let mut test = String::from("test \"ragdoll anchored bodies update skeleton pose\" {\n");
    let (hierarchy, bind) = pose_inputs();
    let skeleton = Skeleton::new(&hierarchy, &bind);
    emit_skeleton_input(&mut test, "ragdoll_skeleton", &hierarchy, &bind);

    let ragdoll_transform = rotation_transform(
        Vec3::new(0.0, 1.0, 0.0),
        -0.4,
        Vec3::new(10.0, 20.0, -30.0),
    );
    let offsets = [
        rotation_transform(Vec3::new(1.0, 0.0, 0.0), 0.2, Vec3::new(0.1, 0.2, 0.3)),
        rotation_transform(Vec3::new(0.0, 0.0, 1.0), -0.3, Vec3::new(-0.4, 0.5, 0.6)),
        rotation_transform(Vec3::new(0.0, 1.0, 0.0), 0.7, Vec3::new(0.7, -0.8, 0.9)),
        rotation_transform(Vec3::new(1.0, 0.0, 1.0), -1.1, Vec3::new(-1.0, 1.1, -1.2)),
    ];
    let body_transforms = [
        rotation_transform(Vec3::new(0.0, 0.0, 1.0), 0.9, Vec3::new(1.0, 2.0, 3.0)),
        rotation_transform(Vec3::new(1.0, 0.0, 0.0), -0.8, Vec3::new(-4.0, 5.0, -6.0)),
        rotation_transform(Vec3::new(0.0, 1.0, 1.0), 1.3, Vec3::new(7.0, -8.0, 9.0)),
    ];

    let anchors = vec![0, -1, 2, 1];
    let bodies = vec![Some(0usize), None, Some(1usize)];
    let mut world = DiscreteDynamicsWorld::default();
    for transform in body_transforms {
        let mut object = CollisionObject::new();
        object.world_transform = transform;
        world.cw.insert_object(object);
    }
    let mut ragdoll = Ragdoll::new();
    ragdoll.transform = ragdoll_transform;
    ragdoll.anchors = anchors.clone();
    ragdoll.bodies = bodies.clone();
    ragdoll.offsets = offsets.to_vec();
    let mut rust_pose = SkeletonPose::new(Rc::new(skeleton.clone()));
    ragdoll.update_skeleton_from_bodies(&world, &mut rust_pose);

    let offset_values = offsets
        .iter()
        .map(|t| transform_value(*t))
        .collect::<Vec<_>>()
        .join(", ");
    let anchor_values = anchors
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let body_values = bodies
        .iter()
        .map(|body| match body {
            Some(id) => format!("Option<u64>.Some({id}u64)"),
            None => "Option<u64>.None".into(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        test,
        "    let ragdoll = Ragdoll {{ add_constraints: true, transform: {}, dbg_draw_size: flt(0.2f32), max_velocity: 10.0f64, in_world: false, anchors: [{anchor_values}], bodies: [{body_values}], offsets: [{offset_values}], constraints: [] }}",
        transform_value(ragdoll_transform)
    )
    .unwrap();

    let world_neutral = render_value(types, "DiscreteDynamicsWorldView", &[], "dw");
    writeln!(test, "    let dw = {world_neutral}").unwrap();
    for (index, transform) in body_transforms.into_iter().enumerate() {
        let object = render_value(types, "CollisionObject", &[], "object");
        writeln!(test, "    let object{index} = {object}").unwrap();
        writeln!(
            test,
            "    object{index}.world_transform = {}",
            transform_value(transform)
        )
        .unwrap();
    }
    let object_values = (0..body_transforms.len())
        .map(|index| format!("Option<CollisionObject>.Some(object{index})"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(test, "    dw.cw.objects = [{object_values}]").unwrap();
    writeln!(test, "    let anchored_pose = pz__ragdoll_skeleton__SkeletonPose_new(ragdoll_skeleton.clone())").unwrap();
    writeln!(
        test,
        "    pz__ragdoll__Ragdoll_update_skeleton_from_bodies(ragdoll, dw, mut anchored_pose)"
    )
    .unwrap();
    emit_pose_assert(&mut test, "anchored_pose", &rust_pose, true);
    test.push_str("}\n");
    test
}

pub fn generate(output: &Path) -> io::Result<()> {
    let types = std::fs::read_to_string(output.join("pz_bullet/mod.blood"))?;
    let mut tests = String::from("namespace ba_pz_bullet\n");
    tests.push_str(&ballistics_tests());
    tests.push_str(&skeleton_tests());
    tests.push_str(&builder_tests(&types));
    tests.push_str(&ragdoll_tests(&types));
    std::fs::write(output.join("bullet_pose_test.blood"), tests)
}
