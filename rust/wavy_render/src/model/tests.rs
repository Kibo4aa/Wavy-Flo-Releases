//! model3d_checks.cpp's: the same test files, built the same, and the same
//! places, turns and weights expected of them.

use std::path::PathBuf;
use std::sync::Arc;

use wavy_core::edit::{add_expression_control, expression_control_curve};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer, Scene};

use super::math::{v3, Mat4, Quat, V3};
use super::*;

fn folder() -> PathBuf {
    let p = std::env::temp_dir().join(format!("wavy_model_tests_{}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write(name: &str, data: &[u8]) -> String {
    let p = folder().join(name);
    std::fs::write(&p, data).unwrap();
    p.to_string_lossy().into_owned()
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(v >> 18) as usize & 63] as char);
        out.push(T[(v >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(v >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[v as usize & 63] as char } else { '=' });
    }
    out
}

fn floats(b: &mut Vec<u8>, v: &[f32]) {
    for x in v {
        b.extend(x.to_le_bytes());
    }
}

fn buffers(b: &[u8]) -> String {
    format!(r#"[{{"uri":"data:application/octet-stream;base64,{}","byteLength":{}}}]"#, base64(b), b.len())
}

fn views(v: &[(usize, usize)]) -> String {
    let items: Vec<String> = v.iter().map(|(o, l)| format!(r#"{{"buffer":0,"byteOffset":{o},"byteLength":{l}}}"#)).collect();
    format!("[{}]", items.join(","))
}

fn accessor(view: usize, component: u32, count: usize, kind: &str) -> String {
    format!(r#"{{"bufferView":{view},"componentType":{component},"count":{count},"type":"{kind}"}}"#)
}

fn list(items: &[String]) -> String {
    format!("[{}]", items.join(","))
}

/// A glTF triangle with two shapes, "Up" and "Wide" (kept sparse), an
/// animation of their weights, "Grow", and VRM 0.x's A and Joy.
fn shapes_file() -> Vec<u8> {
    let mut b = Vec::new();
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut b, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    b.extend([1u8, 0, 0, 0]);
    floats(&mut b, &[1.0, 0.0, 0.0]);
    floats(&mut b, &[0.0, 1.0]);
    floats(&mut b, &[0.0, 0.0, 1.0, 0.0]);
    let sparse = r#"{"componentType":5126,"count":3,"type":"VEC3","sparse":{"count":1,"indices":{"bufferView":2,"componentType":5121},"values":{"bufferView":3}}}"#;
    let accessors = [accessor(0, 5126, 3, "VEC3"), accessor(1, 5126, 3, "VEC3"), sparse.into(), accessor(4, 5126, 2, "SCALAR"), accessor(5, 5126, 4, "SCALAR")];
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"name":"Face"}],
"meshes":[{"name":"Face","primitives":[{"attributes":{"POSITION":0},"targets":[{"POSITION":1},{"POSITION":2}]}],"weights":[0,0],"extras":{"targetNames":["Up","Wide"]}}],
"bufferViews":%V,"accessors":%A,
"animations":[{"name":"Grow","samplers":[{"input":3,"output":4}],"channels":[{"sampler":0,"target":{"node":0,"path":"weights"}}]}],
"extensions":{"VRM":{"blendShapeMaster":{"blendShapeGroups":[
{"name":"A","presetName":"a","binds":[{"mesh":0,"index":0,"weight":100}]},
{"name":"Joy","presetName":"joy","binds":[{"mesh":0,"index":1,"weight":50}]}]}}},"buffers":%B}"#;
    template
        .replace("%V", &views(&[(0, 36), (36, 36), (72, 1), (76, 12), (88, 8), (96, 16)]))
        .replace("%A", &list(&accessors))
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A VRM 1.0 face: six expressions, each one shape.
fn face_file() -> Vec<u8> {
    let mut b = Vec::new();
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut b, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0]);
    let presets = ["aa", "ih", "ou", "ee", "oh", "blink"];
    let targets: Vec<String> = (0..6).map(|_| r#"{"POSITION":1}"#.to_string()).collect();
    let preset: Vec<String> = presets
        .iter()
        .enumerate()
        .map(|(i, p)| format!(r#""{p}":{{"morphTargetBinds":[{{"node":0,"index":{i},"weight":1}}]}}"#))
        .collect();
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"targets":%T}]}],
"bufferViews":%V,"accessors":%A,
"extensions":{"VRMC_vrm":{"specVersion":"1.0","expressions":{"preset":{%P}}}},"buffers":%B}"#;
    template
        .replace("%T", &list(&targets))
        .replace("%V", &views(&[(0, 36), (36, 36)]))
        .replace("%A", &list(&[accessor(0, 5126, 3, "VEC3"), accessor(1, 5126, 3, "VEC3")]))
        .replace("%P", &preset.join(","))
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A humanoid of six bones: a VRM avatar's (`older`: VRM 0.x), or a Mixamo
/// rig's with its upper arm standing turned.
fn body_file(mixamo: bool, older: bool) -> Vec<u8> {
    let joints: [(&str, &str, i32, V3, bool); 6] = [
        ("hips", "Hips", -1, v3(0.0, 1.0, 0.0), false),
        ("head", "Head", 0, v3(0.0, 0.5, 0.0), false),
        ("leftUpperArm", "LeftArm", 0, v3(0.2, 0.4, 0.0), true),
        ("leftLowerArm", "LeftForeArm", 2, v3(0.3, 0.0, 0.0), false),
        ("rightUpperArm", "RightArm", 0, v3(-0.2, 0.4, 0.0), false),
        ("rightLowerArm", "RightForeArm", 4, v3(-0.3, 0.0, 0.0), false),
    ];
    let roll = Quat::from_axis_angle(V3::X, 90.0);
    let mut b = Vec::new();
    let side = if older { -1.0f32 } else { 1.0 };
    floats(&mut b, &[0.0, 1.7, 0.0, 0.6 * side, 1.4, 0.0, -0.6 * side, 1.4, 0.0]);
    floats(&mut b, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let mut world = [Mat4::IDENTITY; 6];
    let mut nodes = vec![r#"{"mesh":0,"skin":0}"#.to_string()];
    let mut human = Vec::new();
    for (j, &(id, rig_name, parent, at, rolled)) in joints.iter().enumerate() {
        let turned = mixamo && rolled;
        let at = v3(at.x * side, at.y, at.z);
        let mut local = Mat4::translation(at);
        if turned {
            local = local.mul(&Mat4::rotation(roll));
        }
        world[j] = if parent >= 0 { world[parent as usize].mul(&local) } else { local };
        let inverse = world[j].inverted();
        for c in 0..4 {
            for r in 0..4 {
                floats(&mut b, &[inverse.m[r][c]]);
            }
        }
        let name = if mixamo { format!("mixamorig:{rig_name}") } else { id.to_string() };
        let mut node = format!(r#"{{"name":"{name}","translation":[{},{},{}]"#, at.x, at.y, at.z);
        if turned {
            node += &format!(r#","rotation":[{},{},{},{}]"#, roll.x, roll.y, roll.z, roll.w);
        }
        let children: Vec<String> = (0..6).filter(|&u| joints[u].2 == j as i32).map(|u| (u + 1).to_string()).collect();
        if !children.is_empty() {
            node += &format!(r#","children":[{}]"#, children.join(","));
        }
        nodes.push(node + "}");
        human.push(format!(r#""{id}":{{"node":{}}}"#, j + 1));
    }
    b.extend([1u8, 0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0]);
    let extensions = if older {
        let listed: Vec<String> = joints.iter().enumerate().map(|(j, joint)| format!(r#"{{"bone":"{}","node":{}}}"#, joint.0, j + 1)).collect();
        format!(r#","extensions":{{"VRM":{{"humanoid":{{"humanBones":{}}}}}}}"#, list(&listed))
    } else if !mixamo {
        format!(r#","extensions":{{"VRMC_vrm":{{"specVersion":"1.0","humanoid":{{"humanBones":{{{}}}}}}}}}"#, human.join(","))
    } else {
        String::new()
    };
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],"nodes":%N,
"skins":[{"joints":[1,2,3,4,5,6],"inverseBindMatrices":2}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":3,"WEIGHTS_0":1}}]}],
"bufferViews":%V,"accessors":%A,"buffers":%B%E}"#;
    template
        .replace("%N", &list(&nodes))
        .replace("%V", &views(&[(0, 36), (36, 48), (84, 384), (468, 12)]))
        .replace("%A", &list(&[accessor(0, 5126, 3, "VEC3"), accessor(1, 5126, 3, "VEC4"), accessor(2, 5126, 6, "MAT4"), accessor(3, 5121, 3, "VEC4")]))
        .replace("%E", &extensions)
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A head with a strand of hair on a spring, and the head moving, "Move".
fn spring_file(older: bool) -> Vec<u8> {
    let joints: [(&str, i32, V3); 4] =
        [("head", -1, v3(0.0, 1.0, 0.0)), ("hair", 0, v3(0.1, 0.0, 0.0)), ("hair2", 1, v3(0.0, -0.3, 0.0)), ("hairTip", 2, v3(0.0, -0.3, 0.0))];
    let mut b = Vec::new();
    floats(&mut b, &[0.0, 1.2, 0.0, 0.1, 0.7, 0.0, 0.1, 0.4, 0.0]);
    floats(&mut b, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let mut place = [V3::ZERO; 4];
    let mut nodes = vec![r#"{"mesh":0,"skin":0}"#.to_string()];
    for (j, &(name, parent, at)) in joints.iter().enumerate() {
        place[j] = if parent >= 0 { place[parent as usize] + at } else { at };
        let p = place[j];
        floats(&mut b, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -p.x, -p.y, -p.z, 1.0]);
        let mut node = format!(r#"{{"name":"{name}","translation":[{},{},{}]"#, at.x, at.y, at.z);
        if j < 3 {
            node += &format!(r#","children":[{}]"#, j + 2);
        }
        nodes.push(node + "}");
    }
    b.extend([0u8, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
    floats(&mut b, &[0.0, 0.5, 1.0]);
    floats(&mut b, &[0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]);
    let extensions = if older {
        r#"{"VRM":{"humanoid":{"humanBones":[{"bone":"head","node":1}]},"secondaryAnimation":{
"boneGroups":[{"comment":"Hair","stiffiness":1,"gravityPower":0,"gravityDir":{"x":0,"y":-1,"z":0},"dragForce":0.4,"hitRadius":0.02,"bones":[2],"colliderGroups":[0]}],
"colliderGroups":[{"node":1,"colliders":[{"offset":{"x":0.13,"y":-0.6,"z":0},"radius":0.1}]}]}}}"#
            .to_string()
    } else {
        let joint = |node: i32| format!(r#"{{"node":{node},"stiffness":1,"gravityPower":0,"dragForce":0.4,"hitRadius":0.02}}"#);
        format!(
            r#"{{"VRMC_vrm":{{"specVersion":"1.0","humanoid":{{"humanBones":{{"head":{{"node":1}}}}}}}},
"VRMC_springBone":{{"specVersion":"1.0","springs":[{{"name":"Hair","joints":[{},{},{{"node":4}}]}}]}}}}"#,
            joint(2),
            joint(3)
        )
    };
    let accessors = [
        accessor(0, 5126, 3, "VEC3"),
        accessor(1, 5126, 3, "VEC4"),
        accessor(2, 5126, 4, "MAT4"),
        accessor(3, 5121, 3, "VEC4"),
        accessor(4, 5126, 3, "SCALAR"),
        accessor(5, 5126, 3, "VEC3"),
    ];
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],"nodes":%N,
"skins":[{"joints":[1,2,3,4],"inverseBindMatrices":2}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":3,"WEIGHTS_0":1}}]}],
"bufferViews":%V,"accessors":%A,
"animations":[{"name":"Move","samplers":[{"input":4,"output":5}],"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}],
"extensions":%E,"buffers":%B}"#;
    template
        .replace("%N", &list(&nodes))
        .replace("%V", &views(&[(0, 36), (36, 48), (84, 256), (340, 12), (352, 12), (364, 36)]))
        .replace("%A", &list(&accessors))
        .replace("%E", &extensions)
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A head and two eyes: VRM 1.0 (0), VRM 0.x (1), or looking by its Look
/// expressions (2).
fn eyes_file(kind: i32) -> Vec<u8> {
    let (older, faces) = (kind == 1, kind == 2);
    let own = move |x: f32, y: f32, z: f32| if older { v3(-x, y, -z) } else { v3(x, y, z) };
    let joints: [(&str, i32, V3); 3] = [("head", -1, own(0.0, 1.5, 0.0)), ("leftEye", 0, own(0.03, 0.06, 0.02)), ("rightEye", 0, own(-0.03, 0.06, 0.02))];
    let mut b = Vec::new();
    let point = |b: &mut Vec<u8>, v: V3| floats(b, &[v.x, v.y, v.z]);
    point(&mut b, own(-0.1, 1.4, 0.0));
    point(&mut b, own(0.1, 1.4, 0.0));
    point(&mut b, own(0.0, 1.5, 0.0));
    for x in [0.03f32, -0.03] {
        point(&mut b, own(x - 0.01, 1.55, 0.07));
        point(&mut b, own(x + 0.01, 1.55, 0.07));
        point(&mut b, own(x, 1.57, 0.07));
    }
    for _ in 0..9 {
        floats(&mut b, &[1.0, 0.0, 0.0, 0.0]);
    }
    let mut place = [V3::ZERO; 3];
    let mut nodes = vec![r#"{"mesh":0,"skin":0}"#.to_string()];
    for (j, &(name, parent, at)) in joints.iter().enumerate() {
        place[j] = if parent >= 0 { place[parent as usize] + at } else { at };
        let p = place[j];
        floats(&mut b, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -p.x, -p.y, -p.z, 1.0]);
        let mut node = format!(r#"{{"name":"{name}","translation":[{},{},{}]"#, at.x, at.y, at.z);
        if j == 0 {
            node += r#","children":[2,3]"#;
        }
        nodes.push(node + "}");
    }
    for p in 0..9u8 {
        b.extend([p / 3, 0, 0, 0]);
    }
    if faces {
        for p in 0..9 {
            point(&mut b, if p < 3 { V3::ZERO } else { own(0.02, 0.0, 0.0) });
        }
        for p in 0..9 {
            point(&mut b, if p < 3 { V3::ZERO } else { own(0.0, 0.02, 0.0) });
        }
    }
    let mut view_list = vec![(0, 108), (108, 144), (252, 192), (444, 36)];
    let mut accessors =
        vec![accessor(0, 5126, 9, "VEC3"), accessor(1, 5126, 9, "VEC4"), accessor(2, 5126, 3, "MAT4"), accessor(3, 5121, 9, "VEC4")];
    let mut targets = String::new();
    if faces {
        view_list.push((480, 108));
        view_list.push((588, 108));
        accessors.push(accessor(4, 5126, 9, "VEC3"));
        accessors.push(accessor(5, 5126, 9, "VEC3"));
        targets = r#","targets":[{"POSITION":4},{"POSITION":5}]"#.into();
    }
    let extensions = if older {
        r#"{"VRM":{"humanoid":{"humanBones":[{"bone":"head","node":1},{"bone":"leftEye","node":2},{"bone":"rightEye","node":3}]},
"firstPerson":{"firstPersonBone":1,"firstPersonBoneOffset":{"x":0,"y":0.06,"z":0.02},"lookAtTypeName":"Bone",
"lookAtHorizontalInner":{"xRange":90,"yRange":45,"curve":[0,0,0,1,1,1,1,0]},"lookAtHorizontalOuter":{"xRange":90,"yRange":90},
"lookAtVerticalDown":{"xRange":90,"yRange":90},"lookAtVerticalUp":{"xRange":90,"yRange":90}}}}"#
            .to_string()
    } else {
        let range = |input: i32, output: i32| format!(r#"{{"inputMaxValue":{input},"outputScale":{output}}}"#);
        let mut look = format!(r#""offsetFromHeadBone":[0,0.06,0.02],"type":"{}""#, if faces { "expression" } else { "bone" });
        if faces {
            look += &format!(r#","rangeMapHorizontalOuter":{},"rangeMapVerticalUp":{}"#, range(90, 1), range(90, 1));
        } else {
            look += &format!(
                r#","rangeMapHorizontalInner":{},"rangeMapHorizontalOuter":{},"rangeMapVerticalDown":{},"rangeMapVerticalUp":{}"#,
                range(90, 45),
                range(90, 90),
                range(90, 90),
                range(90, 90)
            );
        }
        let mut vrm = format!(
            r#""specVersion":"1.0","humanoid":{{"humanBones":{{"head":{{"node":1}},"leftEye":{{"node":2}},"rightEye":{{"node":3}}}}}},"lookAt":{{{look}}}"#
        );
        if faces {
            let bound = |index: i32| format!(r#"{{"morphTargetBinds":[{{"node":0,"index":{index},"weight":1}}]}}"#);
            vrm += &format!(r#","expressions":{{"preset":{{"lookLeft":{},"lookUp":{}}}}}"#, bound(0), bound(1));
        }
        format!(r#"{{"VRMC_vrm":{{{vrm}}}}}"#)
    };
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],"nodes":%N,
"skins":[{"joints":[1,2,3],"inverseBindMatrices":2}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":3,"WEIGHTS_0":1}%T}]}],
"bufferViews":%V,"accessors":%A,"extensions":%E,"buffers":%B}"#;
    template
        .replace("%N", &list(&nodes))
        .replace("%T", &targets)
        .replace("%V", &views(&view_list))
        .replace("%A", &list(&accessors))
        .replace("%E", &extensions)
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A motion capture (.bvh): 0 named as Mixamo's, 1 facing the other way named
/// as CMU's, 2 in an A-pose named as DAZ's.
fn bvh_file(kind: i32) -> Vec<u8> {
    struct Joint {
        name: &'static str,
        parent: i32,
        offset: V3,
        end: V3,
        order: &'static str,
        turn: [f32; 3],
    }
    let j = |name, parent, offset: [f32; 3], end: [f32; 3], order, turn| Joint { name, parent, offset: V3::from_array(offset), end: V3::from_array(end), order, turn };
    let z = [0.0; 3];
    let d = 0.5f32.sqrt();
    let joints: Vec<Joint> = if kind == 2 {
        vec![
            j("hip", -1, [0.0, 0.9, 0.0], z, "ZXY", z),
            j("abdomen", 0, [0.0, 0.05, 0.0], z, "ZXY", z),
            j("chest", 1, [0.0, 0.05, 0.0], z, "ZXY", z),
            j("neck", 2, [0.0, 0.35, 0.0], z, "ZXY", z),
            j("head", 3, [0.0, 0.1, 0.0], [0.0, 0.2, 0.0], "ZXY", [30.0, 0.0, 0.0]),
            j("lCollar", 2, [0.05, 0.3, 0.0], z, "ZXY", z),
            j("lShldr", 5, [0.1, 0.0, 0.0], z, "ZXY", [-25.0, 0.0, 0.0]),
            j("lForeArm", 6, [0.25 * d, -0.25 * d, 0.0], z, "ZXY", z),
            j("lHand", 7, [0.25 * d, -0.25 * d, 0.0], [0.1 * d, -0.1 * d, 0.0], "ZXY", z),
            j("rCollar", 2, [-0.05, 0.3, 0.0], z, "ZXY", z),
            j("rShldr", 9, [-0.1, 0.0, 0.0], z, "YXZ", [40.0, 0.0, -45.0]),
            j("rForeArm", 10, [-0.25 * d, -0.25 * d, 0.0], z, "ZXY", z),
            j("rHand", 11, [-0.25 * d, -0.25 * d, 0.0], [-0.1 * d, -0.1 * d, 0.0], "ZXY", z),
            j("lThigh", 0, [0.1, -0.05, 0.0], z, "ZXY", z),
            j("lShin", 13, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("lFoot", 14, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
            j("rThigh", 0, [-0.1, -0.05, 0.0], z, "ZXY", z),
            j("rShin", 16, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("rFoot", 17, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
        ]
    } else if kind == 1 {
        vec![
            j("Hips", -1, [0.0, 0.9, 0.0], z, "ZXY", z),
            j("LowerBack", 0, [0.0, 0.05, 0.0], z, "ZXY", [0.0, 10.0, 0.0]),
            j("Spine", 1, [0.0, 0.05, 0.0], z, "ZXY", [0.0, -10.0, 0.0]),
            j("Neck", 2, [0.0, 0.35, 0.0], z, "ZXY", z),
            j("Neck1", 3, [0.0, 0.05, 0.0], z, "ZXY", z),
            j("Head", 4, [0.0, 0.05, 0.0], [0.0, 0.2, 0.0], "ZXY", [30.0, 0.0, 0.0]),
            j("LeftShoulder", 2, [0.05, 0.3, 0.0], z, "ZXY", z),
            j("LeftArm", 6, [0.1, 0.0, 0.0], z, "ZXY", [-70.0, 0.0, 0.0]),
            j("LeftForeArm", 7, [0.25, 0.0, 0.0], z, "ZXY", z),
            j("LeftHand", 8, [0.25, 0.0, 0.0], [0.1, 0.0, 0.0], "ZXY", z),
            j("RightShoulder", 2, [-0.05, 0.3, 0.0], z, "ZXY", z),
            j("RightArm", 10, [-0.1, 0.0, 0.0], z, "ZXY", [0.0, 0.0, 40.0]),
            j("RightForeArm", 11, [-0.25, 0.0, 0.0], z, "ZXY", z),
            j("RightHand", 12, [-0.25, 0.0, 0.0], [-0.1, 0.0, 0.0], "ZXY", z),
            j("LHipJoint", 0, [0.05, -0.025, 0.0], z, "ZXY", z),
            j("LeftUpLeg", 14, [0.05, -0.025, 0.0], z, "ZXY", z),
            j("LeftLeg", 15, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("LeftFoot", 16, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
            j("RHipJoint", 0, [-0.05, -0.025, 0.0], z, "ZXY", z),
            j("RightUpLeg", 18, [-0.05, -0.025, 0.0], z, "ZXY", z),
            j("RightLeg", 19, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("RightFoot", 20, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
        ]
    } else {
        vec![
            j("Hips", -1, [0.0, 0.9, 0.0], z, "ZXY", z),
            j("Spine", 0, [0.0, 0.1, 0.0], z, "ZXY", z),
            j("Neck", 1, [0.0, 0.35, 0.0], z, "ZXY", z),
            j("Head", 2, [0.0, 0.1, 0.0], [0.0, 0.2, 0.0], "ZXY", [30.0, 0.0, 0.0]),
            j("LeftShoulder", 1, [0.05, 0.3, 0.0], z, "ZXY", z),
            j("LeftArm", 4, [0.1, 0.0, 0.0], z, "ZXY", [-70.0, 0.0, 0.0]),
            j("LeftForeArm", 5, [0.25, 0.0, 0.0], z, "ZXY", z),
            j("LeftHand", 6, [0.25, 0.0, 0.0], [0.1, 0.0, 0.0], "ZXY", z),
            j("RightShoulder", 1, [-0.05, 0.3, 0.0], z, "ZXY", z),
            j("RightArm", 8, [-0.1, 0.0, 0.0], z, "ZXY", [0.0, 0.0, 40.0]),
            j("RightForeArm", 9, [-0.25, 0.0, 0.0], z, "ZXY", z),
            j("RightHand", 10, [-0.25, 0.0, 0.0], [-0.1, 0.0, 0.0], "ZXY", z),
            j("LeftUpLeg", 0, [0.1, -0.05, 0.0], z, "ZXY", z),
            j("LeftLeg", 12, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("LeftFoot", 13, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
            j("RightUpLeg", 0, [-0.1, -0.05, 0.0], z, "ZXY", z),
            j("RightLeg", 15, [0.0, -0.4, 0.0], z, "ZXY", z),
            j("RightFoot", 16, [0.0, -0.4, 0.0], [0.0, -0.05, 0.1], "ZXY", z),
        ]
    };
    let turned = kind == 1;
    let triple = |v: V3| {
        let v = if turned { v3(-v.x, v.y, -v.z) } else { v };
        format!("{} {} {}", f64::from(v.x), f64::from(v.y), f64::from(v.z))
    };
    fn put(joints: &[Joint], out: &mut String, listed: &mut Vec<usize>, k: usize, indent: &str, triple: &dyn Fn(V3) -> String) {
        let each = &joints[k];
        listed.push(k);
        *out += &format!("{indent}{} {}\n{indent}{{\n", if each.parent < 0 { "ROOT" } else { "JOINT" }, each.name);
        *out += &format!("{indent}  OFFSET {}\n", triple(each.offset));
        *out += indent;
        *out += if each.parent < 0 { "  CHANNELS 6 Xposition Yposition Zposition" } else { "  CHANNELS 3" };
        for axis in each.order.chars() {
            *out += &format!(" {axis}rotation");
        }
        *out += "\n";
        for under in 0..joints.len() {
            if joints[under].parent == k as i32 {
                put(joints, out, listed, under, &format!("{indent}  "), triple);
            }
        }
        if each.end != V3::ZERO {
            *out += &format!("{indent}  End Site\n{indent}  {{\n{indent}    OFFSET {}\n{indent}  }}\n", triple(each.end));
        }
        *out += &format!("{indent}}}\n");
    }
    let mut out = "HIERARCHY\n".to_string();
    let mut listed = Vec::new();
    put(&joints, &mut out, &mut listed, 0, "", &triple);
    out += "MOTION\nFrames: 2\nFrame Time: 1\n";
    for frame in 0..2 {
        out += &triple(if frame == 1 { v3(0.1, 0.95, 0.3) } else { v3(0.0, 0.9, 0.0) });
        for &k in &listed {
            let each = &joints[k];
            for (i, axis) in each.order.chars().enumerate() {
                let mut value = if frame == 1 { each.turn[i] } else { 0.0 };
                if turned && axis != 'Y' {
                    value = -value;
                }
                out += &format!(" {}", f64::from(value));
            }
        }
        out += "\n";
    }
    out.into_bytes()
}

/// A VRM Animation: straight (0) or along splines (1).
fn motion_file(kind: i32) -> Vec<u8> {
    let spline = kind == 1;
    let spine_turn = Quat::from_axis_angle(V3::Y, 90.0);
    let roll = Quat::from_axis_angle(V3::X, 90.0);
    let i = Quat::IDENTITY;
    let joints: [(&str, &str, i32, V3, Quat); 11] = [
        ("Hips", "hips", -1, v3(0.0, 0.9, 0.0), i),
        ("Spine", "spine", 0, v3(0.0, 1.0, 0.0), spine_turn),
        ("Head", "head", 1, v3(0.0, 1.4, 0.0), i),
        ("LeftArm", "leftUpperArm", 1, v3(0.15, 1.3, 0.0), roll),
        ("LeftForeArm", "leftLowerArm", 3, v3(0.4, 1.3, 0.0), i),
        ("RightArm", "rightUpperArm", 1, v3(-0.15, 1.3, 0.0), i),
        ("RightForeArm", "rightLowerArm", 5, v3(-0.4, 1.3, 0.0), i),
        ("aa", "", -1, V3::ZERO, i),
        ("blink", "", -1, V3::ZERO, i),
        ("happy", "", -1, V3::ZERO, i),
        ("Wink", "", -1, V3::ZERO, i),
    ];
    let root_world = Mat4::translation(v3(0.0, 0.05, 0.0)).mul(&Mat4::scaling(V3::splat(0.5)));
    let mut world = [Mat4::IDENTITY; 11];
    let mut local = [V3::ZERO; 11];
    let mut made = Vec::new();
    let mut root_children = Vec::new();
    let mut human = Vec::new();
    for (j, &(name, bone, parent, at, turn)) in joints.iter().enumerate() {
        let above = if parent >= 0 { world[parent as usize] } else { root_world };
        local[j] = above.inverted().map(at);
        let own = Mat4::translation(local[j]).mul(&Mat4::rotation(turn));
        world[j] = above.mul(&own);
        let mut node = format!(r#"{{"name":"{name}","translation":[{},{},{}]"#, local[j].x, local[j].y, local[j].z);
        if !turn.is_identity() {
            node += &format!(r#","rotation":[{},{},{},{}]"#, turn.x, turn.y, turn.z, turn.w);
        }
        made.push(node);
        if !bone.is_empty() {
            human.push(format!(r#""{bone}":{{"node":{}}}"#, j + 1));
        }
        if parent < 0 {
            root_children.push((j + 1).to_string());
        }
    }
    for j in 0..11 {
        let children: Vec<String> = (0..11).filter(|&u| joints[u].2 == j as i32).map(|u| (u + 1).to_string()).collect();
        if !children.is_empty() {
            made[j] += &format!(r#","children":[{}]"#, children.join(","));
        }
        made[j] += "}";
    }
    let mut nodes = vec![format!(r#"{{"name":"Root","translation":[0,0.05,0],"scale":[0.5,0.5,0.5],"children":[{}]}}"#, root_children.join(","))];
    nodes.extend(made);
    let mut b: Vec<u8> = Vec::new();
    let mut view_list: Vec<(usize, usize)> = Vec::new();
    let mut accessors: Vec<String> = Vec::new();
    let mut samplers: Vec<String> = Vec::new();
    let mut channels: Vec<String> = Vec::new();
    let mut add = |b: &mut Vec<u8>, values: &[f32], kind: &str, count: usize| {
        view_list.push((b.len(), values.len() * 4));
        floats(b, values);
        accessors.push(accessor(view_list.len() - 1, 5126, count, kind));
        accessors.len() - 1
    };
    let times = add(&mut b, &[0.0, 1.0], "SCALAR", 2);
    let mut channel = |b: &mut Vec<u8>, node: i32, path: &str, from: Vec<f32>, to: Vec<f32>, mut slopes: Vec<f32>| {
        let width = from.len();
        let values = if spline {
            if slopes.len() != width * 4 {
                slopes = vec![0.0; width * 4];
            }
            [&slopes[..width], &from, &slopes[width..2 * width], &slopes[2 * width..3 * width], &to, &slopes[3 * width..]].concat()
        } else {
            [from, to].concat()
        };
        let output = add(b, &values, if width == 4 { "VEC4" } else { "VEC3" }, if spline { 6 } else { 2 });
        let interpolation = if spline { r#","interpolation":"CUBICSPLINE""# } else { "" };
        samplers.push(format!(r#"{{"input":{times},"output":{output}{interpolation}}}"#));
        channels.push(format!(r#"{{"sampler":{},"target":{{"node":{node},"path":"{path}"}}}}"#, samplers.len() - 1));
    };
    let turned = |j: usize, n: Quat| {
        let q = spine_turn.conjugated() * n * spine_turn * joints[j].4;
        vec![q.x, q.y, q.z, q.w]
    };
    let hips_from = local[0];
    let hips_to = local[0] + v3(0.2, 0.1, 0.6);
    channel(&mut b, 1, "translation", hips_from.array().to_vec(), hips_to.array().to_vec(), vec![0.0, 0.0, 0.0, 0.4, 0.0, 0.0, 0.0, 0.0, 0.2, 0.0, 0.0, 0.0]);
    channel(&mut b, 3, "rotation", turned(2, i), turned(2, Quat::from_axis_angle(V3::Z, 30.0)), vec![]);
    channel(&mut b, 4, "rotation", turned(3, i), turned(3, Quat::from_axis_angle(V3::Z, -70.0)), vec![]);
    channel(&mut b, 6, "rotation", turned(5, i), turned(5, Quat::from_axis_angle(V3::Y, 40.0)), vec![]);
    let weighs = [0.8f32, 0.5, 1.0, 0.5];
    for (e, w) in weighs.iter().enumerate() {
        channel(&mut b, 8 + e as i32, "translation", vec![0.0, 0.0, 0.0], vec![*w, 0.0, 0.0], vec![]);
    }
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":%N,
"bufferViews":%V,"accessors":%A,
"animations":[{"name":"Wave","samplers":%S,"channels":%C}],
"extensionsUsed":["VRMC_vrm_animation"],
"extensions":{"VRMC_vrm_animation":{"specVersion":"1.0","humanoid":{"humanBones":{%H}},
"expressions":{"preset":{"aa":{"node":8},"blink":{"node":9},"happy":{"node":10}},"custom":{"Wink":{"node":11}}}}},"buffers":%B}"#;
    template
        .replace("%N", &list(&nodes))
        .replace("%V", &views(&view_list))
        .replace("%A", &list(&accessors))
        .replace("%S", &list(&samplers))
        .replace("%C", &list(&channels))
        .replace("%H", &human.join(","))
        .replace("%B", &buffers(&b))
        .into_bytes()
}

/// A text as a .glb keeps it in its one chunk.
fn glb(mut text: Vec<u8>) -> Vec<u8> {
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    let mut out = Vec::new();
    for w in [0x4654_6C67u32, 2, 12 + 8 + text.len() as u32, text.len() as u32, 0x4E4F_534A] {
        out.extend(w.to_le_bytes());
    }
    out.extend(text);
    out
}

#[derive(Clone, Copy)]
struct VmdKey {
    name: &'static [u8],
    frame: u32,
    place: V3,
    turn: Quat,
    /// Which of its curves is `curve`; the rest straight.
    curved: Option<usize>,
    curve: [u8; 4],
}

fn key(name: &'static [u8], frame: u32, place: V3, turn: Quat) -> VmdKey {
    VmdKey { name, frame, place, turn, curved: None, curve: [0; 4] }
}

/// An MMD dance as MikuMikuDance writes one.
fn vmd(keys: &[VmdKey], faces: &[(&[u8], u32, f32)], left_reach: &[(u32, bool)], first: bool) -> Vec<u8> {
    let mut out: Vec<u8> = if first { b"Vocaloid Motion Data file".to_vec() } else { b"Vocaloid Motion Data 0002".to_vec() };
    out.resize(30, 0);
    out.resize(30 + if first { 10 } else { 20 }, 0);
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let name = |out: &mut Vec<u8>, text: &[u8], room: usize| {
        let mut n = text.to_vec();
        n.resize(room, 0);
        out.extend(n);
    };
    word(&mut out, keys.len() as u32);
    for k in keys {
        name(&mut out, k.name, 15);
        word(&mut out, k.frame);
        floats(&mut out, &[k.place.x, k.place.y, k.place.z, k.turn.x, k.turn.y, k.turn.z, k.turn.w]);
        let mut curves = [0u8; 64];
        for c in 0..4 {
            (curves[c], curves[c + 4], curves[c + 8], curves[c + 12]) = (20, 20, 107, 107);
        }
        if let Some(at) = k.curved {
            for e in 0..4 {
                curves[at + 4 * e] = k.curve[e];
            }
        }
        for e in 16..64 {
            curves[e] = curves[e % 16];
        }
        out.extend(curves);
    }
    word(&mut out, faces.len() as u32);
    for (face, frame, weight) in faces {
        name(&mut out, face, 15);
        word(&mut out, *frame);
        floats(&mut out, &[*weight]);
    }
    word(&mut out, 0);
    word(&mut out, 0);
    word(&mut out, 0);
    word(&mut out, left_reach.len() as u32);
    for &(frame, on) in left_reach {
        word(&mut out, frame);
        out.push(1);
        word(&mut out, 1);
        name(&mut out, b"\x8D\xB6\x91\xAB\x82\x68\x82\x6A", 20);
        out.push(u8::from(on));
    }
    out
}

fn scene() -> Scene {
    let mut s = Scene::default();
    s.width = 200;
    s.height = 200;
    s.fps = 30;
    s.frames = 60;
    s
}

fn model_layer(path: &str, size: f64) -> Layer {
    let mut l = Layer::new();
    l.kind = "model".into();
    l.path = path.into();
    l.three_d = true;
    l.duration = 60.0;
    l.at_mut(slot::POSITION_X).unwrap().base = 100.0;
    l.at_mut(slot::POSITION_Y).unwrap().base = 100.0;
    let mut o = default_settings(&scene());
    o.insert("size", Json::Double(size));
    l.extra.insert("model", Json::Object(o));
    l
}

fn set(l: &mut Layer, name: &str, value: Json) {
    let mut o = settings(l).cloned().unwrap_or_default();
    o.insert(name, value);
    l.extra.insert("model", Json::Object(o));
}

fn control(l: &mut Layer, kind: &str, part: &str, name: &str, value: f64) {
    let uid = add_expression_control(l, kind, name);
    let at = l.find_extra(&expression_control_curve(&uid, part)).unwrap();
    l.at_mut(at).unwrap().base = value;
}

fn with(layers: Vec<Layer>) -> Scene {
    let mut s = scene();
    s.layers = layers.into_iter().map(Arc::new).collect();
    s
}

fn close(a: V3, b: V3) -> bool {
    (a - b).length() < 1e-4
}

fn turns_of(l: Layer, mesh: &Mesh) -> Vec<Quat> {
    let s = with(vec![l]);
    let f = Frames::new(&s);
    pose::bone_turns(&f, 0, mesh, 0.0)
}

fn weights_of(l: Layer, mesh: &Mesh, clip: Option<&Clip>, seconds: f64) -> Vec<f32> {
    let s = with(vec![l]);
    let f = Frames::new(&s);
    pose::shape_weights(&f, 0, mesh, 0.0, clip, seconds)
}

/// A model that is no VRM avatar, its shapes named as VRChat's visemes and
/// VRoid's eyes are: A, O and Blink made of them -- for Lip Sync and Auto
/// Blink -- and every shape still a slider of its own name.
#[test]
fn shapes_named_by_rigs_make_a_face() {
    let mut b = Vec::new();
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    for k in 0..4 {
        floats(&mut b, &[0.0, 0.0, 0.1 * (k + 1) as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
    let accessors: Vec<String> = (0..5).map(|k| accessor(k, 5126, 3, "VEC3")).collect();
    let template = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"name":"Body"}],
"meshes":[{"name":"Body","primitives":[{"attributes":{"POSITION":0},"targets":[{"POSITION":1},{"POSITION":2},{"POSITION":3},{"POSITION":4}]}],"weights":[0,0,0,0],
"extras":{"targetNames":["vrc.v_aa","vrc.v_oh","Fcl_EYE_Close","Brow_Up"]}}],"bufferViews":%V,"accessors":%A,"buffers":%B}"#;
    let file = template
        .replace("%V", &views(&(0..5).map(|k| (k * 36, 36)).collect::<Vec<_>>()))
        .replace("%A", &list(&accessors))
        .replace("%B", &buffers(&b));
    let path = write("visemes.gltf", file.as_bytes());
    let mesh = model_mesh(&path);
    assert_eq!(mesh.error, "");
    assert_eq!(pose::slider_names(&mesh), ["A", "O", "Blink", "vrc.v_aa", "vrc.v_oh", "Fcl_EYE_Close", "Brow_Up"]);
    let mut spoken = model_layer(&path, 40.0);
    control(&mut spoken, "slider", "Slider", "A", 100.0);
    control(&mut spoken, "slider", "Slider", "Brow_Up", 50.0);
    assert_eq!(weights_of(spoken, &mesh, None, 0.0), [1.0, 0.0, 0.0, 0.5]);
}

#[test]
fn shapes_expressions_and_sliders() {
    let path = write("face.gltf", &shapes_file());
    let face = model_mesh(&path);
    let rig = &face.rig;
    assert_eq!(face.error, "");
    assert_eq!(rig.shapes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Up", "Wide"]);
    assert_eq!((rig.shapes[0].points.len(), rig.shapes[1].points.len(), rig.clips.len()), (1, 1, 1));
    assert_eq!(pose::slider_names(&face), ["A", "Joy"]);
    let shaped = |w: [f32; 2], at: usize| pose::pose_playing(&face, None, 0.0, Some(&w), None).unwrap().positions[at];
    assert!(close(face.positions[2], v3(0.0, -1.0, 0.0)));
    assert!(close(shaped([1.0, 0.0], 2), v3(0.0, -2.0, 0.0)));
    assert!(close(shaped([0.0, 1.0], 1), v3(-2.0, 0.0, 0.0)));
    assert!(close(shaped([0.5, 0.0], 2), v3(0.0, -1.5, 0.0)));
    assert!(close(shaped([0.0, 0.0], 2), v3(0.0, -1.0, 0.0)));
    let grown = pose::pose_playing(&face, Some(&rig.clips[0]), 0.5, None, None).unwrap();
    assert!(close(grown.positions[2], v3(0.0, -1.5, 0.0)));

    let mut layer = model_layer(&path, 40.0);
    set(&mut layer, "animation", Json::Double(-1.0));
    let weighs = |l: &Layer, a: f32, b: f32| {
        let w = weights_of(l.clone(), &face, None, 0.0);
        assert!(w.len() == 2 && (w[0] - a).abs() < 1e-5 && (w[1] - b).abs() < 1e-5, "{w:?}");
    };
    weighs(&layer, 0.0, 0.0);
    control(&mut layer, "slider", "Slider", "A", 100.0);
    weighs(&layer, 1.0, 0.0);
    control(&mut layer, "slider", "Slider", "Joy", 100.0);
    weighs(&layer, 1.0, 0.5);
    control(&mut layer, "slider", "Slider", "Wide", 40.0);
    weighs(&layer, 1.0, 0.9);

    let newer_path = write("face1.gltf", &face_file());
    let newer = model_mesh(&newer_path);
    assert_eq!(pose::slider_names(&newer), ["A", "I", "U", "E", "O", "Blink"]);
    assert_eq!((newer.rig.shapes.len(), newer.rig.shapes[0].name.as_str()), (6, "Mesh 1 1"));
    let mut spoken = model_layer(&newer_path, 40.0);
    control(&mut spoken, "slider", "Slider", "O", 100.0);
    let said = weights_of(spoken, &newer, None, 0.0);
    assert_eq!((said.len(), said[4], said[0]), (6, 1.0, 0.0));
}

#[test]
fn bones_turned_by_angle_controls() {
    let body_path = write("body.gltf", &body_file(false, false));
    let body = model_mesh(&body_path);
    let rigged = model_mesh(&write("mixamo.gltf", &body_file(true, false)));
    let expected = ["Hips", "Head", "Left Upper Arm", "Left Lower Arm", "Right Upper Arm", "Right Lower Arm"];
    assert_eq!(pose::pose_bones(&body, !0), expected);
    assert_eq!(pose::pose_bones(&rigged, !0), expected);
    assert_eq!(pose::pose_bones(&body, rig::part::ARMS).len(), 4);
    assert_eq!(pose::pose_bones(&body, rig::part::HEAD | rig::part::BODY), ["Hips", "Head"]);
    assert_eq!(rigged.rig.bones.len(), 6);
    assert!(rigged.rig.bones[2].rest.w.abs() < 0.99);
    let posed_at = |mesh: &Mesh, angles: &[(&str, f64)], point: usize| {
        let mut l = model_layer(&body_path, 120.0);
        for &(name, degrees) in angles {
            control(&mut l, "angle", "Angle", name, degrees);
        }
        let turns = turns_of(l, mesh);
        pose::pose_playing(mesh, None, 0.0, None, Some(&turns)).map_or(v3(99.0, 99.0, 99.0), |p| p.positions[point])
    };
    assert!(close(body.positions[0], v3(0.0, -1.7, 0.0)));
    assert!(close(body.positions[1], v3(0.6, -1.4, 0.0)));
    assert!(close(rigged.positions[1], v3(0.6, -1.4, 0.0)));
    let tilted = posed_at(&body, &[("Head Z", 90.0)], 0);
    assert!(close(tilted, v3(0.2, -1.5, 0.0)), "{tilted:?}");
    assert!(close(posed_at(&body, &[("head z rotation", 90.0)], 0), tilted));
    let turned = posed_at(&body, &[("Hips Y", 90.0)], 1);
    assert!(close(turned, v3(0.0, -1.4, -0.6)), "{turned:?}");
    let (left, right) = (pose::arms_down_turn(&body, true), pose::arms_down_turn(&body, false));
    assert!((left - 70.0).abs() < 1e-3 && (right + 70.0).abs() < 1e-3, "{left} {right}");
    let seventy = 70f64.to_radians();
    let hangs = v3((0.2 + 0.4 * seventy.cos()) as f32, (-1.4 + 0.4 * seventy.sin()) as f32, 0.0);
    let lowered = posed_at(&body, &[("Left Upper Arm Z", left)], 1);
    assert!(close(lowered, hangs), "{lowered:?}");
    assert!(close(posed_at(&body, &[("Right Upper Arm Z", right)], 2), v3(-hangs.x, hangs.y, 0.0)));
    assert!(close(posed_at(&rigged, &[("Left Upper Arm Z", left)], 1), lowered));
}

#[test]
fn springs_swing() {
    let hair_path = write("hair.gltf", &spring_file(false));
    let older_path = write("hair0.gltf", &spring_file(true));
    let hair = model_mesh(&hair_path);
    let older = model_mesh(&older_path);
    assert_eq!((hair.rig.springs.len(), hair.rig.spring_joints.len(), older.rig.spring_joints.len(), older.rig.colliders.len()), (1, 2, 3, 1));
    assert!((older.rig.spring_joints[2].length - 0.07).abs() < 1e-4);
    assert_eq!((hair.rig.spring_of.len(), hair.rig.spring_of[2], hair.rig.spring_of[4]), (5, 0, -1));

    let tip_at = |l: &Layer, mesh: &Mesh, frame: f64| {
        let s = with(vec![l.clone()]);
        let f = Frames::new(&s);
        let worlds = springs::worlds(&f, 0, mesh, frame, None)?;
        pose::pose_worlds(mesh, &worlds, None).map(|p| p.positions[2])
    };
    let layer = |id: &str, path: &str| {
        let mut l = model_layer(path, 60.0);
        l.id = id.into();
        set(&mut l, "animationLoop", Json::Bool(false));
        l
    };
    let swung = layer("swung", &hair_path);
    let still = tip_at(&swung, &hair, 0.0).unwrap();
    let behind = tip_at(&swung, &hair, 30.0).unwrap();
    let settled = tip_at(&swung, &hair, 120.0).unwrap();
    assert!(close(still, v3(0.1, -0.4, 0.0)), "{still:?}");
    assert!(behind.x > 0.4 && behind.x < 0.8, "{behind:?}");
    assert!((settled - v3(1.1, -0.4, 0.0)).length() < 0.005, "{settled:?}");
    let first = layer("swungFirst", &hair_path);
    let later = layer("swungLater", &hair_path);
    tip_at(&later, &hair, 100.0);
    let direct = tip_at(&first, &hair, 37.0).unwrap();
    let afterwards = tip_at(&later, &hair, 37.0).unwrap();
    assert!(direct == afterwards && direct.x > behind.x && direct.x < 1.1, "{direct:?} {afterwards:?}");
    let handing = layer("swungHanding", &hair_path);
    let fresh = tip_at(&handing, &hair, 100.5).unwrap();
    let seen_later = tip_at(&later, &hair, 100.5).unwrap();
    assert!(fresh == seen_later && (fresh - v3(1.1, -0.4, 0.0)).length() < 0.005, "{fresh:?} {seen_later:?}");
    let far = layer("swungFar", &hair_path);
    let started = std::time::Instant::now();
    let tip = tip_at(&far, &hair, 18000.0).unwrap();
    assert!((tip - v3(1.1, -0.4, 0.0)).length() < 0.005 && started.elapsed().as_millis() < 2000, "{tip:?}");
    let mut stiff = layer("stiff", &hair_path);
    set(&mut stiff, "springs", Json::Bool(false));
    assert!(tip_at(&stiff, &hair, 30.0).is_none());

    let mut kept = layer("kept", &older_path);
    set(&mut kept, "animationLoop", Json::Bool(true));
    set(&mut kept, "animation", Json::Double(-1.0));
    let pushed = tip_at(&kept, &older, 60.0).unwrap();
    let clear = (pushed - v3(-0.13, -0.4, 0.0)).length();
    assert!(clear > 0.115 && clear < 0.125, "{clear}");

    let calm = {
        let mut l = layer("calm", &hair_path);
        set(&mut l, "animationLoop", Json::Bool(true));
        set(&mut l, "animation", Json::Double(-1.0));
        l
    };
    let mut blown = calm.clone();
    blown.id = "blown".into();
    set(&mut blown, "wind", Json::Double(100.0));
    set(&mut blown, "turbulence", Json::Double(0.0));
    let mut leftward = blown.clone();
    leftward.id = "leftward".into();
    set(&mut leftward, "windDirection", Json::Double(180.0));
    let mut twin = blown.clone();
    twin.id = "twin".into();
    let mut other = blown.clone();
    other.id = "other".into();
    set(&mut other, "windSeed", Json::Double(8.0));
    let hanging = tip_at(&calm, &hair, 90.0).unwrap();
    let rightward = tip_at(&blown, &hair, 90.0).unwrap();
    let pulled = tip_at(&leftward, &hair, 90.0).unwrap();
    assert!(close(hanging, v3(0.1, -0.4, 0.0)), "{hanging:?}");
    assert!(rightward.x > hanging.x + 0.05 && rightward.y < hanging.y, "{rightward:?}");
    assert!(pulled.x < hanging.x - 0.05, "{pulled:?}");
    assert_eq!(tip_at(&twin, &hair, 90.0).unwrap(), rightward);
    assert_ne!(tip_at(&other, &hair, 90.0).unwrap(), rightward);
    let (mut least, mut most) = (rightward.x, rightward.x);
    for frame in (60..=240).step_by(10) {
        let x = tip_at(&blown, &hair, f64::from(frame)).unwrap().x;
        least = least.min(x);
        most = most.max(x);
    }
    assert!(most - least > 0.01, "{least} {most}");
}

#[test]
fn eyes_look_at_a_point() {
    let eyes_path = write("eyes.gltf", &eyes_file(0));
    let older_path = write("eyes0.gltf", &eyes_file(1));
    let looking_path = write("looking.gltf", &eyes_file(2));
    let eyes = model_mesh(&eyes_path);
    let older = model_mesh(&older_path);
    let looking = model_mesh(&looking_path);
    let (newer, old, by_face) = (&eyes.rig.look_at, &older.rig.look_at, &looking.rig.look_at);
    assert!(newer.from >= 0 && newer.left_eye >= 0 && newer.right_eye >= 0 && !newer.by_expressions, "{newer:?}");
    assert!(newer.inward.output == 45.0 && (newer.offset.z - 0.02).abs() < 1e-6);
    assert!(old.from >= 0 && older.rig.turned_round && (old.offset.z + 0.02).abs() < 1e-6 && old.inward.curve.len() == 8);
    assert!(by_face.by_expressions && by_face.look_left >= 0 && by_face.look_up >= 0 && by_face.look_right < 0);
    assert_eq!(eyes.triangles.len(), 3);
    let gaze = |mesh: &Mesh, path: &str, target: V3, angles: &[(&str, f64)]| {
        let mut l = model_layer(path, 180.0);
        for &(name, degrees) in angles {
            control(&mut l, "angle", "Angle", name, degrees);
        }
        let mut turns = turns_of(l, mesh);
        let mut shapes = mesh.rig.shape_rest.clone();
        let eye_turns = pose::look_eyes(mesh, None, 0.0, &turns, target, &mut shapes);
        if !eye_turns.is_empty() {
            if turns.is_empty() {
                turns = vec![Quat::IDENTITY; eye_turns.len()];
            }
            for (turn, eye) in turns.iter_mut().zip(&eye_turns) {
                *turn = *eye * *turn;
            }
        }
        let at = pose::pose_playing(mesh, None, 0.0, None, Some(&turns)).map_or_else(|| mesh.positions.clone(), |p| p.positions);
        let facing = |first: usize| (at[first + 1] - at[first]).cross(at[first + 2] - at[first]).normalized();
        (facing(3), facing(6), shapes)
    };
    let apart = |a: V3, b: V3| f64::from(a.normalized().dot(b.normalized()).clamp(-1.0, 1.0)).acos().to_degrees();
    let way = |across: f64, up: f64| {
        let (a, u) = (across.to_radians(), up.to_radians());
        v3((a.sin() * u.cos()) as f32, (-u.sin()) as f32, (-a.cos() * u.cos()) as f32)
    };
    let between = v3(0.0, -1.56, -0.02);
    let toward = |across: f64, up: f64| between + way(across, up) * 100.0;
    let ahead = v3(0.0, 0.0, -1.0);
    let left = gaze(&eyes, &eyes_path, toward(45.0, 0.0), &[]);
    let right = gaze(&eyes, &eyes_path, toward(-45.0, 0.0), &[]);
    assert!(apart(left.0, way(45.0, 0.0)) < 0.25 && apart(left.1, way(22.5, 0.0)) < 0.25, "{:?} {:?}", left.0, left.1);
    assert!(apart(right.1, way(-45.0, 0.0)) < 0.25 && apart(right.0, way(-22.5, 0.0)) < 0.25);
    let up = gaze(&eyes, &eyes_path, toward(0.0, 30.0), &[]);
    let down = gaze(&eyes, &eyes_path, toward(0.0, -30.0), &[]);
    assert!(apart(up.0, way(0.0, 30.0)) < 0.25 && apart(up.1, way(0.0, 30.0)) < 0.25);
    assert!(apart(down.0, way(0.0, -30.0)) < 0.25 && apart(down.1, way(0.0, -30.0)) < 0.25);
    let nodding = gaze(&eyes, &eyes_path, toward(0.0, 0.0), &[("Head X", 25.0)]);
    let turned = gaze(&eyes, &eyes_path, toward(0.0, 0.0), &[("Head Y", 30.0)]);
    let nearer = apart(turned.0, ahead).min(apart(turned.1, ahead));
    let farther = apart(turned.0, ahead).max(apart(turned.1, ahead));
    assert!(apart(nodding.0, ahead) < 0.25 && apart(nodding.1, ahead) < 0.25);
    assert!(nearer < 0.25 && (farther - 15.0).abs() < 0.25, "{nearer} {farther}");
    let old_left = gaze(&older, &older_path, toward(45.0, 0.0), &[]);
    let old_up = gaze(&older, &older_path, toward(0.0, 30.0), &[]);
    assert!(apart(old_left.0, way(45.0, 0.0)) < 0.25 && apart(old_left.1, way(22.5, 0.0)) < 0.25);
    assert!(apart(old_up.0, way(0.0, 30.0)) < 0.25);
    let face_left = gaze(&looking, &looking_path, toward(45.0, 0.0), &[]);
    let face_up = gaze(&looking, &looking_path, toward(-20.0, 30.0), &[]);
    assert!(face_left.2.len() == 2 && (face_left.2[0] - 0.5).abs() < 1e-3 && face_left.2[1] == 0.0, "{:?}", face_left.2);
    assert!(face_up.2[0] == 0.0 && (face_up.2[1] - 1.0 / 3.0).abs() < 1e-3, "{:?}", face_up.2);
    assert!(apart(face_left.0, ahead) < 0.01);
}

fn played(mesh: &Mesh, motion: &motion::Motion, seconds: f64) -> Vec<V3> {
    let Some(clip) = motion::retarget(motion, mesh) else { return Vec::new() };
    pose::pose_playing(mesh, Some(&clip), seconds, None, None).map_or_else(Vec::new, |p| p.positions)
}

/// The motion's pose by the layer's pose controls, the hips' move added.
fn posed(body: &Mesh, body_path: &str, part: f64) -> Vec<V3> {
    let mut l = model_layer(body_path, 120.0);
    control(&mut l, "angle", "Angle", "Head Z", -30.0 * part);
    control(&mut l, "angle", "Angle", "Left Upper Arm Z", 70.0 * part);
    control(&mut l, "angle", "Angle", "Right Upper Arm Y", -40.0 * part);
    let turns = turns_of(l, body);
    let mut out = pose::pose_playing(body, None, 0.0, None, Some(&turns)).map_or_else(Vec::new, |p| p.positions);
    let moved = v3(0.1 / 0.9, -0.05 / 0.9, -0.3 / 0.9) * part as f32;
    for p in &mut out {
        *p += moved;
    }
    out
}

fn same(a: &[V3], b: &[V3]) -> bool {
    a.len() == 3 && b.len() == 3 && a.iter().zip(b).all(|(&x, &y)| close(x, y))
}

struct Dancers {
    body_path: String,
    body: Arc<Mesh>,
    older: Arc<Mesh>,
    rigged: Arc<Mesh>,
    expected: Vec<V3>,
}

fn dancers(tag: &str) -> Dancers {
    let body_path = write(&format!("dancer-{tag}.gltf"), &body_file(false, false));
    let body = model_mesh(&body_path);
    let older = model_mesh(&write(&format!("dancer-older-{tag}.vrm"), &body_file(false, true)));
    let rigged = model_mesh(&write(&format!("dancer-mixamo-{tag}.gltf"), &body_file(true, false)));
    let expected = posed(&body, &body_path, 1.0);
    Dancers { body_path, body, older, rigged, expected }
}

#[test]
fn a_vrm_animation_plays_as_its_pose_does() {
    let wave = motion::motion(&write("wave.vrma", &glb(motion_file(0))));
    let spline = motion::motion(&write("spline.vrma", &motion_file(1)));
    assert_eq!((wave.error.as_str(), spline.error.as_str()), ("", ""));
    assert_eq!((wave.bones.len(), wave.expressions.len(), wave.rig.clips.len()), (7, 4, 1));
    assert!(wave.hips >= 0 && (wave.hips_height - 0.9).abs() < 1e-5);
    assert_eq!((wave.rig.clips[0].first, wave.rig.clips[0].last), (0.0, 1.0));
    assert_eq!(wave.bones[0].id, "hips");
    assert!(!motion::read_vrma(&body_file(false, false), &folder()).error.is_empty());
    assert!(!motion::read_vrma(b"nothing", &folder()).error.is_empty());
    let d = dancers("vrma");
    let danced = played(&d.body, &wave, 1.0);
    for (name, pose) in [
        ("body", danced.clone()),
        ("older", played(&d.older, &wave, 1.0)),
        ("mixamo", played(&d.rigged, &wave, 1.0)),
        ("spline", played(&d.body, &spline, 1.0)),
    ] {
        assert!(same(&pose, &d.expected), "{name}: {pose:?} for {:?}", d.expected);
    }
    assert!((d.expected[0].x + 0.1 - 0.1 / 0.9).abs() < 1e-4);
    let half = played(&d.body, &wave, 0.5);
    assert!(same(&half, &posed(&d.body, &d.body_path, 0.5)), "{half:?}");
    assert!(same(&played(&d.body, &wave, 0.0), &d.body.positions));
    let clip = motion::retarget(&spline, &d.body).unwrap();
    let place = clip.channels.iter().find(|c| c.path == 0 && c.interpolation == 2 && c.values.len() == 18).unwrap();
    let at = |k: usize| v3(place.values[k], place.values[k + 1], place.values[k + 2]);
    assert!(close(at(6), v3(0.2 / 0.9, 0.0, 0.0)), "{:?}", at(6));
    assert!(close(at(9), v3(0.0, 0.0, 0.1 / 0.9)), "{:?}", at(9));
    assert!(close(at(12), v3(0.1 / 0.9, 0.95 / 0.9, 0.3 / 0.9)), "{:?}", at(12));
    let face_path = write("dancer-face.gltf", &face_file());
    let old_path = write("dancer-face-older.vrm", &shapes_file());
    let face = model_mesh(&face_path);
    let old = model_mesh(&old_path);
    let face_clip = motion::retarget(&wave, &face).unwrap();
    let old_clip = motion::retarget(&wave, &old).unwrap();
    let half = weights_of(model_layer(&face_path, 120.0), &face, Some(&face_clip), 0.5);
    let end = weights_of(model_layer(&old_path, 120.0), &old, Some(&old_clip), 1.0);
    assert!(half.len() == 6 && (half[0] - 0.4).abs() < 1e-5 && (half[5] - 0.25).abs() < 1e-5 && half[1] == 0.0, "{half:?}");
    assert!(end.len() == 2 && (end[0] - 0.8).abs() < 1e-5 && (end[1] - 0.5).abs() < 1e-5, "{end:?}");
}

/// The capture of bvh_file(0) as an FBX take of a Mixamo skeleton, in its
/// centimetres: played as the same motion on each dancer.
#[test]
fn an_fbx_take_plays_as_the_same_motion() {
    let joints: Vec<(&str, i32, [f64; 3])> = vec![
        ("mixamorig:Hips", -1, [0.0, 90.0, 0.0]),
        ("mixamorig:Spine", 0, [0.0, 10.0, 0.0]),
        ("mixamorig:Neck", 1, [0.0, 35.0, 0.0]),
        ("mixamorig:Head", 2, [0.0, 10.0, 0.0]),
        ("mixamorig:LeftShoulder", 1, [5.0, 30.0, 0.0]),
        ("mixamorig:LeftArm", 4, [10.0, 0.0, 0.0]),
        ("mixamorig:LeftForeArm", 5, [25.0, 0.0, 0.0]),
        ("mixamorig:LeftHand", 6, [25.0, 0.0, 0.0]),
        ("mixamorig:RightShoulder", 1, [-5.0, 30.0, 0.0]),
        ("mixamorig:RightArm", 8, [-10.0, 0.0, 0.0]),
        ("mixamorig:RightForeArm", 9, [-25.0, 0.0, 0.0]),
        ("mixamorig:RightHand", 10, [-25.0, 0.0, 0.0]),
        ("mixamorig:LeftUpLeg", 0, [10.0, -5.0, 0.0]),
        ("mixamorig:LeftLeg", 12, [0.0, -40.0, 0.0]),
        ("mixamorig:LeftFoot", 13, [0.0, -40.0, 0.0]),
        ("mixamorig:RightUpLeg", 0, [-10.0, -5.0, 0.0]),
        ("mixamorig:RightLeg", 15, [0.0, -40.0, 0.0]),
        ("mixamorig:RightFoot", 16, [0.0, -40.0, 0.0]),
    ];
    let moves = [
        (0, "T", [0.0, 90.0, 0.0], [10.0, 95.0, 30.0]),
        (3, "R", [0.0; 3], [0.0, 0.0, 30.0]),
        (5, "R", [0.0; 3], [0.0, 0.0, -70.0]),
        (9, "R", [0.0; 3], [0.0, 40.0, 0.0]),
    ];
    let take = motion::motion(&write("mixamo-take.fbx", &super::fbx::written::skeleton(&joints, &moves)));
    assert_eq!(take.error, "");
    assert_eq!(take.bones.len(), 18);
    assert!((take.hips_height - 0.9).abs() < 1e-5, "{}", take.hips_height);
    assert_eq!((take.rig.clips.len(), take.rig.clips[0].last, take.rig.clips[0].name.as_str()), (1, 1.0, "mixamo-take"));
    let d = dancers("fbx");
    for (name, mesh) in [("vrm", &d.body), ("older", &d.older), ("mixamo", &d.rigged)] {
        let pose = played(mesh, &take, 1.0);
        assert!(same(&pose, &d.expected), "{name}: {pose:?} for {:?}", d.expected);
    }
    assert!(same(&played(&d.body, &take, 0.0), &d.body.positions));
    // A take whose bones no humanoid has: said so.
    let strange = super::fbx::written::skeleton(&[("Gear", -1, [0.0; 3])], &[(0, "R", [0.0; 3], [0.0, 90.0, 0.0])]);
    assert!(motion::read_fbx_motion(&strange, &folder()).error.contains("humanoid"));
}

/// Rigs' own names for a humanoid's bones: Unreal's, as well as Mixamo's,
/// DAZ's and VRoid's.
#[test]
fn rigs_name_their_bones_their_own_ways() {
    for (name, id) in [
        ("pelvis", "hips"),
        ("spine_01", "spine"),
        ("spine_02", "chest"),
        ("spine_03", "upperChest"),
        ("neck_01", "neck"),
        ("clavicle_l", "leftShoulder"),
        ("upperarm_r", "rightUpperArm"),
        ("lowerarm_l", "leftLowerArm"),
        ("thigh_r", "rightUpperLeg"),
        ("calf_l", "leftLowerLeg"),
        ("ball_r", "rightToes"),
        ("index_01_l", "leftIndexProximal"),
        ("thumb_01_r", "rightThumbMetacarpal"),
        ("pinky_03_l", "leftLittleDistal"),
        ("mixamorig:LeftHandIndex1", "leftIndexProximal"),
        ("lIndex2", "leftIndexIntermediate"),
        ("J_Bip_L_UpperArm", "leftUpperArm"),
        ("Gear", ""),
    ] {
        assert_eq!(motion::bone_id(name), id, "{name}");
    }
    // Cats' and VRChat's legs: leg, knee, ankle -- the leg the upper one where
    // there is a knee; Mixamo's Leg the lower, as it was.
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let cats = names(&["Hips", "Spine", "Chest", "Left leg", "Left knee", "Left ankle", "Left toe", "Right leg", "Right knee", "Right ankle", "Left arm", "Left elbow", "Left wrist"]);
    assert_eq!(
        motion::bone_ids(&cats),
        names(&["hips", "spine", "chest", "leftUpperLeg", "leftLowerLeg", "leftFoot", "leftToes", "rightUpperLeg", "rightLowerLeg", "rightFoot", "leftUpperArm", "leftLowerArm", "leftHand"])
    );
    let mixamo = names(&["mixamorig:LeftUpLeg", "mixamorig:LeftLeg", "mixamorig:LeftFoot", "mixamorig:RightLeg"]);
    assert_eq!(motion::bone_ids(&mixamo), names(&["leftUpperLeg", "leftLowerLeg", "leftFoot", "rightLowerLeg"]));
}

#[test]
fn a_motion_capture_plays_as_the_same_motion() {
    let caught = motion::motion(&write("caught.bvh", &bvh_file(0)));
    let around = motion::read_bvh(&bvh_file(1));
    let a_pose = motion::read_bvh(&bvh_file(2));
    assert_eq!((caught.error.as_str(), around.error.as_str(), a_pose.error.as_str()), ("", "", ""));
    assert_eq!((caught.bones.len(), around.bones.len(), a_pose.bones.len()), (18, 18, 19));
    assert!((caught.hips_height - 0.9).abs() < 1e-5 && (a_pose.hips_height - 0.9).abs() < 1e-5);
    assert_eq!((caught.rig.clips.len(), caught.rig.clips[0].last, caught.rig.clips[0].name.as_str()), (1, 1.0, "caught"));
    let d = dancers("bvh");
    for (name, pose) in [
        ("caught", played(&d.body, &caught, 1.0)),
        ("around", played(&d.body, &around, 1.0)),
        ("a-pose", played(&d.body, &a_pose, 1.0)),
        ("older", played(&d.older, &caught, 1.0)),
        ("mixamo", played(&d.rigged, &caught, 1.0)),
    ] {
        assert!(same(&pose, &d.expected), "{name}: {pose:?} for {:?}", d.expected);
    }
    assert!(same(&played(&d.body, &caught, 0.0), &d.body.positions));
    assert!(!motion::read_bvh(b"nothing").error.is_empty());
    let none = b"HIERARCHY\nROOT Hips\n{\n  OFFSET 0 0 0\n  CHANNELS 3 Zrotation Xrotation Yrotation\n}\nMOTION\nFrames: 0\nFrame Time: 0.1\n";
    assert!(!motion::read_bvh(none).error.is_empty());
}

const VMD_HEAD: &[u8] = b"\x93\xAA";
const VMD_LEFT_ARM: &[u8] = b"\x8D\xB6\x98\x72";
const VMD_RIGHT_ARM: &[u8] = b"\x89\x45\x98\x72";
const VMD_CENTER: &[u8] = b"\x83\x5A\x83\x93\x83\x5E\x81\x5B";
const VMD_LEFT_REACH: &[u8] = b"\x8D\xB6\x91\xAB\x82\x68\x82\x6A";

/// Into MMD's left-handed space.
fn lefty(q: Quat) -> Quat {
    Quat::new(q.w, -q.x, -q.y, q.z)
}

fn dance_keys(tall: f32) -> Vec<VmdKey> {
    let none = Quat::IDENTITY;
    vec![
        key(VMD_HEAD, 0, V3::ZERO, none),
        key(VMD_LEFT_ARM, 0, V3::ZERO, none),
        key(VMD_RIGHT_ARM, 0, V3::ZERO, none),
        key(VMD_CENTER, 0, V3::ZERO, none),
        key(VMD_HEAD, 30, V3::ZERO, lefty(Quat::from_axis_angle(V3::Z, 30.0))),
        key(VMD_LEFT_ARM, 30, V3::ZERO, lefty(Quat::from_axis_angle(V3::Z, -70.0 + 35.0))),
        key(VMD_RIGHT_ARM, 30, V3::ZERO, lefty(Quat::from_axis_angle(V3::Y, 40.0) * Quat::from_axis_angle(V3::Z, -35.0))),
        key(VMD_CENTER, 30, v3(0.1, 0.05, -0.3) * (tall / 0.9), none),
    ]
}

#[test]
#[cfg_attr(target_os = "android", ignore = "Android reads old Japanese text for a program that has a window only")]
fn an_mmd_dance_plays() {
    let tall = motion::read_vmd(&vmd(&[key(VMD_HEAD, 0, V3::ZERO, Quat::IDENTITY)], &[], &[], false)).hips_height;
    assert!((tall - 11.6).abs() < 1e-5, "{tall}");
    let keys = dance_keys(tall);
    let dance = motion::read_vmd(&vmd(&keys, &[], &[], false));
    let dance_first = motion::read_vmd(&vmd(&keys, &[], &[], true));
    assert_eq!((dance.error.as_str(), dance_first.error.as_str()), ("", ""));
    assert_eq!((dance.bones.len(), dance_first.bones.len(), dance.rig.clips.len()), (19, 19, 1));
    assert_eq!((dance.rig.clips[0].first, dance.rig.clips[0].last), (0.0, 1.0));
    assert_eq!(dance.bones[0].id, "hips");
    let d = dancers("vmd");
    for (name, pose) in [("body", played(&d.body, &dance, 1.0)), ("older", played(&d.older, &dance, 1.0)), ("mixamo", played(&d.rigged, &dance, 1.0))] {
        assert!(same(&pose, &d.expected), "{name}: {pose:?} for {:?}", d.expected);
    }
    let start = played(&d.body, &dance, 0.0);
    let arm_down = 35f64.to_radians();
    assert!(close(start[0], d.body.positions[0]));
    assert!(((start[1] - start[2]).length() - (0.4 + 0.8 * arm_down.cos()) as f32).abs() < 1e-4, "{start:?}");
    assert!(((start[1].y - start[0].y).abs() - (0.3 + 0.4 * arm_down.sin()) as f32).abs() < 1e-4, "{start:?}");

    // Its keys' curves.
    let mut head = key(VMD_HEAD, 30, V3::ZERO, lefty(Quat::from_axis_angle(V3::Z, 30.0)));
    (head.curved, head.curve) = (Some(3), [127, 0, 127, 127]);
    let mut centre = key(VMD_CENTER, 30, v3(1.0, 1.0, 0.0), Quat::IDENTITY);
    (centre.curved, centre.curve) = (Some(0), [127, 0, 127, 127]);
    let eased = motion::read_vmd(&vmd(
        &[key(VMD_HEAD, 0, V3::ZERO, Quat::IDENTITY), key(VMD_CENTER, 0, V3::ZERO, Quat::IDENTITY), head, centre],
        &[],
        &[],
        false,
    ));
    let curve_at = 1.0 - 0.5f64.cbrt();
    let half_way = 3.0 * curve_at * curve_at - 2.0 * curve_at * curve_at * curve_at;
    let channel_of = |m: &motion::Motion, id: &str, path: i32| -> Vec<f32> {
        let node = m.bones.iter().find(|b| b.id == id).map(|b| b.node).unwrap();
        m.rig.clips[0].channels.iter().find(|c| c.node == node && c.path == path).unwrap().values.clone()
    };
    let turn_of = |v: &[f32], k: usize| Quat::new(v[4 * k + 3], v[4 * k], v[4 * k + 1], v[4 * k + 2]);
    let place_of = |v: &[f32], k: usize| v3(v[3 * k], v[3 * k + 1], v[3 * k + 2]);
    let q = turn_of(&channel_of(&eased, "head", 1), 15);
    let angle = 2.0 * f64::from(q.vector().length()).atan2(f64::from(q.w)).to_degrees();
    assert!((angle - 30.0 * half_way).abs() < 1e-3 && q.z / q.vector().length() > 0.999, "{angle} {}", 30.0 * half_way);
    let hips_half = place_of(&channel_of(&eased, "hips", 0), 15);
    assert!(close(hips_half, v3(half_way as f32, tall + 0.5, 0.0)), "{hips_half:?}");

    // Its legs reach for their IK targets.
    let none = Quat::IDENTITY;
    let crouch = [
        key(VMD_CENTER, 0, V3::ZERO, none),
        key(VMD_LEFT_REACH, 0, V3::ZERO, none),
        key(VMD_CENTER, 30, v3(0.0, -1.5, 0.0), none),
        key(VMD_LEFT_REACH, 30, v3(0.0, 0.5, -1.0), none),
    ];
    let crouched = motion::read_vmd(&vmd(&crouch, &[], &[], false));
    let stiff = motion::read_vmd(&vmd(&crouch, &[], &[(0, false)], false));
    let ankle = |m: &motion::Motion, side: &str| {
        let hips = turn_of(&channel_of(m, "hips", 1), 30);
        let thigh = hips * turn_of(&channel_of(m, &format!("{side}UpperLeg"), 1), 30);
        let shin = thigh * turn_of(&channel_of(m, &format!("{side}LowerLeg"), 1), 30);
        let foot = shin * turn_of(&channel_of(m, &format!("{side}Foot"), 1), 30);
        let hip = place_of(&channel_of(m, "hips", 0), 30) + hips.rotate(v3(if side == "left" { 0.9 } else { -0.9 }, 10.4 - 11.6, 0.0));
        (hip + thigh.rotate(v3(0.0, -4.6, 0.0)) + shin.rotate(v3(0.0, -4.6, 0.0)), foot)
    };
    let (left, left_foot) = ankle(&crouched, "left");
    let (right, right_foot) = ankle(&crouched, "right");
    let knee_way = (turn_of(&channel_of(&crouched, "hips", 1), 30) * turn_of(&channel_of(&crouched, "leftUpperLeg", 1), 30)).rotate(v3(0.0, -1.0, 0.0));
    let stiff_shin = turn_of(&channel_of(&stiff, "leftLowerLeg", 1), 30);
    let stiff_other = turn_of(&channel_of(&stiff, "rightLowerLeg", 1), 30);
    assert!((left - v3(0.9, 1.7, 1.0)).length() < 1e-3, "{left:?}");
    assert!((right - v3(-0.9, 1.2, 0.0)).length() < 1e-3, "{right:?}");
    assert!(knee_way.z > 0.1 && left_foot.w.abs() > 0.9999 && right_foot.w.abs() > 0.9999, "{knee_way:?}");
    assert!(stiff_shin.w.abs() > 0.9999 && stiff_other.w.abs() < 0.999);

    // Its faces weigh in by name; a wink VRM has no preset for by its own.
    let faces: [(&[u8], u32, f32); 7] = [
        (b"\x82\xA0", 0, 0.0),
        (b"\x82\xA0", 30, 0.8),
        (b"\x82\xDC\x82\xCE\x82\xBD\x82\xAB", 0, 0.0),
        (b"\x82\xDC\x82\xCE\x82\xBD\x82\xAB", 30, 0.5),
        (b"\x8F\xCE\x82\xA2", 0, 0.0),
        (b"\x8F\xCE\x82\xA2", 30, 1.0),
        (b"\x83\x45\x83\x42\x83\x93\x83\x4E\x82\x51", 0, 0.3),
    ];
    let faced = motion::read_vmd(&vmd(&[key(VMD_HEAD, 0, V3::ZERO, none)], &faces, &[], false));
    assert_eq!(faced.error, "");
    assert!(faced.expressions.iter().any(|e| e.custom && e.name == "\u{30a6}\u{30a3}\u{30f3}\u{30af}\u{ff12}"), "{:?}", faced.expressions);
    let face_path = write("dance-face.gltf", &face_file());
    let old_path = write("dance-face-older.vrm", &shapes_file());
    let face = model_mesh(&face_path);
    let old = model_mesh(&old_path);
    let face_clip = motion::retarget(&faced, &face).unwrap();
    let old_clip = motion::retarget(&faced, &old).unwrap();
    let half = weights_of(model_layer(&face_path, 120.0), &face, Some(&face_clip), 0.5);
    let end = weights_of(model_layer(&old_path, 120.0), &old, Some(&old_clip), 1.0);
    assert!(half.len() == 6 && (half[0] - 0.4).abs() < 1e-5 && (half[5] - 0.25).abs() < 1e-5, "{half:?}");
    assert!(end.len() == 2 && (end[0] - 0.8).abs() < 1e-5 && (end[1] - 0.5).abs() < 1e-5, "{end:?}");

    assert!(!motion::read_vmd(b"nothing").error.is_empty());
    assert!(!motion::read_vmd(&vmd(&[], &[], &[], false)).error.is_empty());
    let file = motion::motion(&write("dance.vmd", &vmd(&keys, &[], &[], false)));
    assert_eq!((file.error.as_str(), file.rig.clips[0].name.as_str()), ("", "dance"));

    // A pose (.vpd) held: the dance's end.
    let mut text = b"Vocaloid Pose Data file\r\n\r\nmodel.osm;\t\t// its model\r\n4;\t\t// its bones\r\n\r\n".to_vec();
    for (n, k) in keys.iter().filter(|k| k.frame == 30).enumerate() {
        text.extend(format!("Bone{n}{{").into_bytes());
        text.extend(k.name);
        text.extend(
            format!(
                "\r\n  {:.6},{:.6},{:.6};\t\t// trans x,y,z\r\n  {:.6},{:.6},{:.6},{:.6};\t\t// Quaternion x,y,z,w\r\n}}\r\n\r\n",
                k.place.x, k.place.y, k.place.z, k.turn.x, k.turn.y, k.turn.z, k.turn.w
            )
            .into_bytes(),
        );
    }
    text.extend(b"Morph0{\x82\xA0\r\n  0.800000;\r\n}\r\n");
    let held = motion::read_vpd(&text);
    assert_eq!(held.error, "");
    let now = played(&d.body, &held, 0.0);
    assert!(same(&now, &d.expected), "{now:?} for {:?}", d.expected);
    assert!(same(&played(&d.body, &held, 2.0), &d.expected));
    let clip = motion::retarget(&held, &face).unwrap();
    let weights = weights_of(model_layer(&face_path, 120.0), &face, Some(&clip), 0.0);
    assert!(weights.len() == 6 && (weights[0] - 0.8).abs() < 1e-5, "{weights:?}");
    assert!(!motion::read_vpd(b"nothing").error.is_empty());
    assert!(!motion::read_vpd(b"Vocaloid Pose Data file\r\n\r\nmodel.osm;\r\n0;\r\n").error.is_empty());
    let pose_file = motion::motion(&write("pose.vpd", &text));
    assert_eq!((pose_file.error.as_str(), pose_file.rig.clips[0].name.as_str()), ("", "pose"));
}

// ---- Drawing, as model3d_checks.cpp has it -----------------------------------

use tiny_skia::Pixmap;
use wavy_core::lights as core_lights;
use wavy_core::project::transform::Transform;
use wavy_core::project::Color;

/// A cube two across, its faces turned outward: the front red, the rest blue.
/// A cube, its front red and the rest blue -- written once for every test,
/// so none reads it while another writes it.
fn cube_file() -> String {
    static CUBE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CUBE.get_or_init(|| {
        write("cube.mtl", b"# two colours\nnewmtl red\nKd 1 0 0\nnewmtl blue\nKd 0 0 1\n");
        write(
            "cube.obj",
            b"mtllib cube.mtl\nv -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n\
              usemtl red\nf 5 6 7 8\nusemtl blue\nf 2 1 4 3\nf 6 2 3 7\nf 1 5 8 4\nf 8 7 3 4\nf 1 2 6 5\n",
        )
    })
    .clone()
}

/// A cube of two colours, `size` large.
pub(crate) fn cube_layer(size: f64) -> Layer {
    model_layer(&cube_file(), size)
}

/// The Main the drawing tests use: black, no motion blur.
fn black(layers: Vec<Layer>) -> Scene {
    let mut s = with(layers);
    s.background = Color::BLACK;
    s.motion_blur = false;
    s
}

fn render(s: &Scene, frame: f64) -> Pixmap {
    crate::Renderer::new().render(s, frame, 200, 200)
}

/// The first layer alone over nothing, at the size of the Main.
fn alone(l: &Layer) -> Pixmap {
    let s = black(vec![l.clone()]);
    let frames = Frames::new(&s);
    let mut image = Pixmap::new(200, 200).unwrap();
    super::draw::draw(&mut image, &frames, 0, 10.0, &Transform::identity(), None);
    image
}

/// Red, green, blue and alpha, not premultiplied.
fn px(image: &Pixmap, x: u32, y: u32) -> [i32; 4] {
    let c = image.pixel(x, y).unwrap().demultiply();
    [i32::from(c.red()), i32::from(c.green()), i32::from(c.blue()), i32::from(c.alpha())]
}

fn base(l: &mut Layer, at: usize, value: f64) {
    l.at_mut(at).unwrap().base = value;
}

fn outline_box(l: &Layer) -> [f64; 4] {
    let s = black(vec![l.clone()]);
    let points = super::place::outline_in_main(&Frames::new(&s), 0, 10.0);
    points.iter().fold([1e30, 1e30, -1e30, -1e30], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

#[test]
fn a_model_is_drawn_as_the_camera_sees_it() {
    let cube = cube_file();
    let l = model_layer(&cube, 100.0);
    assert_eq!(super::layer_size(&l), (100.0, 100.0));
    let seen = render(&black(vec![l.clone()]), 10.0);
    let (middle, corner) = (px(&seen, 100, 100), px(&seen, 3, 3));
    assert!(middle[0] > 150 && middle[1] < 40 && middle[2] < 40, "the front, red: {middle:?}");
    assert!(corner[0] < 10 && corner[1] < 10 && corner[2] < 10, "{corner:?}");
    let mut turned = l.clone();
    base(&mut turned, slot::ROTATION_Y, 90.0);
    let (outlined, side_on) = (outline_box(&l), outline_box(&turned));
    assert!(outlined[0] < 100.0 && outlined[2] > 100.0 && outlined[1] < 100.0 && outlined[3] > 100.0, "{outlined:?}");
    assert!(outlined[2] - outlined[0] > 100.0 && side_on[2] - side_on[0] > 100.0, "{outlined:?} {side_on:?}");
    let side = px(&render(&black(vec![turned]), 10.0), 100, 100);
    assert!(side[2] > 120 && side[0] < 40, "turned a quarter, a blue side: {side:?}");
    let mut eighth = l.clone();
    base(&mut eighth, slot::ROTATION_Y, 45.0);
    let both = render(&black(vec![eighth]), 10.0);
    let (left, right) = (px(&both, 82, 100), px(&both, 118, 100));
    let reddish = |c: [i32; 4]| c[0] > 60 && c[0] > c[2] * 2;
    let bluish = |c: [i32; 4]| c[2] > 60 && c[2] > c[0] * 2;
    assert!((reddish(left) && bluish(right)) || (bluish(left) && reddish(right)), "{left:?} {right:?}");
}

#[test]
fn parts_hidden_matte_and_their_shadow() {
    let cube = cube_file();
    let mesh = model_mesh(&cube);
    let mut front = model_layer(&cube, 100.0);
    set(&mut front, "backFaces", Json::Bool(false));
    let whole = alone(&front);
    set(&mut front, "hiddenParts", Json::Array(vec![Json::String("red".into())]));
    let gone = alone(&front);
    assert_eq!(part_names(&mesh), ["red", "blue"]);
    assert_eq!(parts_shown(&front, &mesh), [false, true, true]);
    set(&mut front, "backFaces", Json::Bool(true));
    let inside = alone(&front);
    let (w, o, i) = (px(&whole, 100, 100), px(&gone, 100, 100), px(&inside, 100, 100));
    assert!(w[3] == 255 && w[0] > 150 && o[3] == 0 && i[2] > 60 && i[0] < 40, "{w:?} {o:?} {i:?}");

    let plain_cube = model_layer(&cube, 100.0);
    let mut matte = plain_cube.clone();
    set(&mut matte, "partMatte", Json::Bool(true));
    set(&mut matte, "outline", Json::Double(12.0));
    set(&mut matte, "shading", Json::Double(3.0));
    let (drawn, white) = (alone(&plain_cube), alone(&matte));
    let mut covered = 0;
    for (a, b) in drawn.pixels().iter().zip(white.pixels()) {
        assert_eq!(a.alpha(), b.alpha(), "the same cover");
        assert!(b.red() == b.alpha() && b.green() == b.alpha() && b.blue() == b.alpha(), "all white");
        covered += usize::from(b.alpha() > 0);
    }
    assert!(covered > 5000 && px(&white, 100, 100)[3] == 255, "{covered}");
    set(&mut matte, "hiddenParts", Json::Array(vec![Json::String("red".into()), Json::String("blue".into())]));
    assert!(alone(&matte).pixels().iter().all(|p| p.alpha() == 0), "every part hidden, nothing drawn");

    // Seen along the sun, the nearest surface of what is shown.
    let cast = |l: &Layer| {
        let s = black(vec![l.clone()]);
        let frames = Frames::new(&s);
        super::draw::shadow_caster(&frames, 0, 10.0, core_lights::SUN, v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), 0.0)
    };
    let mut lit = model_layer(&cube, 100.0);
    let with_front = cast(&lit).expect("casts");
    set(&mut lit, "hiddenParts", Json::Array(vec![Json::String("red".into())]));
    let frontless = cast(&lit).expect("casts");
    set(&mut lit, "hiddenParts", Json::Array(vec![Json::String("red".into()), Json::String("blue".into())]));
    assert!(cast(&lit).is_none(), "nothing shown, nothing in the way");
    assert_eq!(with_front.size, frontless.size);
    let middle = (with_front.size / 2 * with_front.size + with_front.size / 2) as usize;
    let (near, far) = (with_front.depth[middle], frontless.depth[middle]);
    assert!(near.is_finite() && far.is_finite() && far > near + 50.0, "{near} {far}");
}

#[test]
fn the_nearer_covers_the_farther_and_stands_among_planes() {
    write("two.mtl", b"newmtl green\nKd 0 1 0\nnewmtl blue\nKd 0 0 1\n");
    let near_quad = "usemtl green\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\nf -4 -3 -2 -1\n";
    let far_quad = "usemtl blue\nv -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nf -4 -3 -2 -1\n";
    let near_first = write("near-first.obj", format!("mtllib two.mtl\n{near_quad}{far_quad}").as_bytes());
    let far_first = write("far-first.obj", format!("mtllib two.mtl\n{far_quad}{near_quad}").as_bytes());
    for file in [near_first, far_first] {
        let c = px(&render(&black(vec![model_layer(&file, 100.0)]), 10.0), 100, 100);
        assert!(c[1] > 120 && c[2] < 40, "{file}: {c:?}");
    }
    let mut plane = Layer::new();
    plane.kind = "shape".into();
    plane.shape_kind = "rect".into();
    plane.duration = 60.0;
    plane.three_d = true;
    plane.color = Color::WHITE;
    base(&mut plane, slot::POSITION_X, 100.0);
    base(&mut plane, slot::POSITION_Y, 100.0);
    base(&mut plane, slot::SHAPE_WIDTH, 180.0);
    base(&mut plane, slot::SHAPE_HEIGHT, 180.0);
    let cube = cube_file();
    let (mut before, mut behind) = (model_layer(&cube, 60.0), model_layer(&cube, 60.0));
    base(&mut before, slot::POSITION_Z, -150.0);
    base(&mut behind, slot::POSITION_Z, 150.0);
    let front = px(&render(&black(vec![plane.clone(), before]), 10.0), 100, 100);
    let back = px(&render(&black(vec![behind, plane]), 10.0), 100, 100);
    assert!(front[0] > 120 && front[1] < 60, "{front:?}");
    assert!(back[0] > 200 && back[1] > 200, "{back:?}");
}

#[test]
fn lit_and_fogged_as_the_main_has_it() {
    let cube = cube_file();
    let lamp = |z: f64| {
        let mut l = Layer::new();
        l.kind = "light".into();
        l.three_d = true;
        l.duration = 60.0;
        l.light_kind = core_lights::POINT;
        l.color = Color::WHITE;
        l.light_shadows = false;
        base(&mut l, slot::POSITION_X, 100.0);
        base(&mut l, slot::POSITION_Y, 100.0);
        base(&mut l, slot::POSITION_Z, z);
        base(&mut l, slot::LIGHT_AIM_X, 100.0);
        base(&mut l, slot::LIGHT_AIM_Y, 100.0);
        base(&mut l, slot::LIGHT_AIM_Z, 0.0);
        l
    };
    let mut l = model_layer(&cube, 100.0);
    base(&mut l, slot::SURFACE_SHINE, 0.0);
    let lit = px(&render(&black(vec![lamp(-400.0), l.clone()]), 10.0), 100, 100);
    let dark = px(&render(&black(vec![lamp(400.0), l.clone()]), 10.0), 100, 100);
    assert!(lit[0] > 200 && dark[0] < 30, "{lit:?} {dark:?}");
    let mut refuses = l;
    refuses.accepts_lights = false;
    let own = px(&render(&black(vec![lamp(400.0), refuses]), 10.0), 100, 100);
    assert!(own[0] > 120, "{own:?}");

    // The camera's Depth Fog, on a model as on a plane.
    let mut lens = Layer::new();
    lens.kind = "camera".into();
    lens.id = "lens".into();
    lens.three_d = true;
    lens.duration = 60.0;
    base(&mut lens, slot::CAMERA_ZOOM, 400.0);
    base(&mut lens, slot::POSITION_X, 100.0);
    base(&mut lens, slot::POSITION_Y, 100.0);
    base(&mut lens, slot::POSITION_Z, -400.0);
    lens.fog_color = Color::rgba8(0, 0, 255, 255);
    let mut block = model_layer(&cube, 100.0);
    block.id = "block".into();
    let fogged = |shown: &Layer, start: f64, end: f64| {
        let mut misty = lens.clone();
        misty.fog_enabled = true;
        misty.fog_start = start;
        misty.fog_end = end;
        misty.fog_amount = 100.0;
        render(&black(vec![misty, shown.clone()]), 10.0)
    };
    let clear = render(&black(vec![lens.clone(), block.clone()]), 10.0);
    assert_eq!(fogged(&block, 5000.0, 9000.0).data(), clear.data(), "nearer than Fog Start: as it was");
    let (own, half) = (px(&clear, 100, 100), px(&fogged(&block, 0.0, 700.0), 100, 100));
    assert!(own[0] > 100, "{own:?}");
    assert!((f64::from(half[0]) - f64::from(own[0]) * 0.5).abs() <= 1.5, "{half:?} from {own:?}");
    assert!((f64::from(half[1]) - f64::from(own[1]) * 0.5).abs() <= 1.5, "{half:?} from {own:?}");
    assert!((f64::from(half[2]) - (f64::from(own[2]) * 0.5 + 127.5)).abs() <= 1.5, "{half:?} from {own:?}");
    let all = fogged(&block, 0.0, 1.0);
    let (mut tinted, mut outside, mut missing) = (0, 0, 0);
    for y in 0..200 {
        for x in 0..200 {
            let (a, c) = (px(&all, x, y), px(&clear, x, y));
            tinted = tinted.max(a[0]).max(a[1]);
            let was = c[0].max(c[1]).max(c[2]);
            outside += i32::from(a[2] > 6 && was == 0);
            missing += i32::from(was > 8 && a[2] <= 8);
        }
    }
    assert!(tinted <= 1 && outside == 0 && missing == 0 && px(&all, 100, 100)[2] >= 254, "{tinted} {outside} {missing}");
    // A wall leaning away is fogged more along it.
    let wall = write("wall.obj", b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n");
    let mut wall = model_layer(&wall, 300.0);
    wall.id = "wall".into();
    base(&mut wall, slot::ROTATION_X, 60.0);
    base(&mut wall, slot::SURFACE_SHINE, 0.0);
    let (wall_clear, wall_fogged) = (render(&black(vec![lens.clone(), wall.clone()]), 10.0), fogged(&wall, 0.0, 1000.0));
    let fog_in = |y: u32| {
        let was = f64::from(px(&wall_clear, 100, y)[0]);
        if was > 20.0 {
            1.0 - f64::from(px(&wall_fogged, 100, y)[0]) / was
        } else {
            -1.0
        }
    };
    let (upper, lower) = (fog_in(60), fog_in(140));
    assert!(upper >= 0.0 && lower >= 0.0 && (upper - lower).abs() > 0.08, "{upper} {lower}");
}

#[test]
fn back_faces_edges_and_pictures() {
    let away = write("away.obj", b"v -1 -1 0\nv -1 1 0\nv 1 1 0\nv 1 -1 0\nf 1 2 3 4\n");
    let mut l = model_layer(&away, 100.0);
    let shown = alone(&l);
    set(&mut l, "backFaces", Json::Bool(false));
    let hidden = alone(&l);
    assert!(px(&shown, 100, 100)[3] == 255 && px(&hidden, 100, 100)[3] == 0);

    let mut l = model_layer(&cube_file(), 100.0);
    base(&mut l, slot::ROTATION, 30.0);
    let soft = |image: &Pixmap| image.pixels().iter().filter(|p| p.alpha() > 0 && p.alpha() < 255).count();
    let smooth = soft(&alone(&l));
    set(&mut l, "edges", Json::Double(0.0));
    let hard = soft(&alone(&l));
    assert!(smooth > 40 && hard == 0, "{smooth} {hard}");

    let stripes = folder().join("stripes.png");
    image::RgbImage::from_fn(4, 4, |x, _| if x < 2 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 255, 0]) }).save(&stripes).unwrap();
    write("pictured.mtl", b"newmtl pictured\nKd 1 1 1\nmap_Kd -s 1 1 1 stripes.png\n");
    let pictured = write("pictured.obj", b"mtllib pictured.mtl\nusemtl pictured\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1 2/2 3/3 4/4\n");
    assert!(model_mesh(&pictured).materials[0].picture.is_some());
    let seen = alone(&model_layer(&pictured, 160.0));
    let (left, right) = (px(&seen, 60, 100), px(&seen, 140, 100));
    assert!(left[0] > left[1] + 80 && right[1] > right[0] + 80, "{left:?} {right:?}");
}

#[test]
fn toon_steps_outline_and_rim_light() {
    let ball = |name: &str, rings: u32, sides: u32, caps: bool| {
        let mut text = String::new();
        for ring in 0..=rings {
            for side in 0..sides {
                let down = std::f64::consts::PI * f64::from(ring) / f64::from(rings);
                let round = 2.0 * std::f64::consts::PI * f64::from(side) / f64::from(sides);
                text += &format!("v {} {} {}\n", down.sin() * round.cos(), down.cos(), down.sin() * round.sin());
            }
        }
        for ring in 0..rings {
            for side in 0..sides {
                let (a, b) = (ring * sides + side + 1, ring * sides + (side + 1) % sides + 1);
                text += &if caps { format!("f {a} {b} {} {}\n", b + sides, a + sides) } else { format!("f {a} {} {} {b}\n", a + sides, b + sides) };
            }
        }
        write(name, text.as_bytes())
    };
    let mut l = model_layer(&ball("ball.obj", 24, 48, false), 160.0);
    base(&mut l, slot::SURFACE_SHINE, 0.0);
    set(&mut l, "edges", Json::Double(0.0));
    let tones = |image: &Pixmap| {
        let seen: std::collections::HashSet<[i32; 4]> = (30..170).map(|x| px(image, x, 100)).filter(|p| p[3] == 255).collect();
        seen.len()
    };
    let smooth = tones(&alone(&l));
    set(&mut l, "shading", Json::Double(2.0));
    set(&mut l, "bands", Json::Double(3.0));
    let stepped = tones(&alone(&l));
    assert!(smooth > 20 && (2..=3).contains(&stepped), "{stepped} tones, {smooth} smooth");
    set(&mut l, "bands", Json::Double(2.0));
    assert!(tones(&alone(&l)) <= 2);

    // An outline round the model in its colour, none inside it or past it.
    let cube = cube_file();
    let mut l = model_layer(&cube, 100.0);
    set(&mut l, "edges", Json::Double(0.0));
    let without = alone(&l);
    set(&mut l, "outline", Json::Double(6.0));
    set(&mut l, "outlineColor", Json::String("#00ff00".into()));
    let lined = alone(&l);
    let (rim, inside, past) = (px(&lined, 35, 100), px(&lined, 100, 100), px(&lined, 20, 100));
    assert!(px(&without, 35, 100)[3] == 0 && rim[1] > 200 && rim[0] < 40 && inside[0] > 150 && inside[1] < 40 && past[3] == 0, "{rim:?} {inside:?} {past:?}");
    let away = write("away2.obj", b"v -1 -1 0\nv -1 1 0\nv 1 1 0\nv 1 -1 0\nf 1 2 3 4\n");
    let mut away = model_layer(&away, 100.0);
    set(&mut away, "backFaces", Json::Bool(false));
    set(&mut away, "outline", Json::Double(6.0));
    assert_eq!(px(&alone(&away), 100, 100)[3], 0, "a face left out does not let its outline through");

    // Rim Light on a black ball: its edges only.
    let mut l = model_layer(&ball("rimball.obj", 48, 96, true), 100.0);
    set(&mut l, "edges", Json::Double(0.0));
    set(&mut l, "tint", Json::String("#000000".into()));
    base(&mut l, slot::SURFACE_SHINE, 0.0);
    let dark = alone(&l);
    set(&mut l, "rim", Json::Double(100.0));
    set(&mut l, "rimColor", Json::String("#00ff00".into()));
    set(&mut l, "rimWidth", Json::Double(30.0));
    let wide = alone(&l);
    set(&mut l, "rimWidth", Json::Double(10.0));
    let thin = alone(&l);
    let mut edge = 100u32;
    while edge + 1 < 200 && px(&dark, edge + 1, 100)[3] > 128 {
        edge += 1;
    }
    let radius = f64::from(edge) + 1.0 - 100.0;
    let half_way = |image: &Pixmap| {
        let mut x = 100u32;
        while x <= edge && px(image, x, 100)[1] < 128 {
            x += 1;
        }
        (f64::from(x) + 0.5 - 100.0) / radius
    };
    let (wide_half, thin_half) = (half_way(&wide), half_way(&thin));
    let (middle, at_edge) = (px(&wide, 100, 100), px(&wide, edge, 100));
    assert!(
        px(&dark, 140, 100)[1] < 3 && px(&dark, 140, 100)[3] == 255 && middle[1] < 20 && at_edge[1] > 200 && at_edge[0] < 3,
        "{middle:?} {at_edge:?}"
    );
    assert!((wide_half - 0.7).abs() < 0.08 && (thin_half - 0.9).abs() < 0.06, "{wide_half} {thin_half}");
    assert!((rim_power(10.0) - 1.2107).abs() < 1e-3);
}

#[test]
fn a_model_moving_by_itself_blurs() {
    let path = write("blur-run.gltf", &spring_file(false));
    let mut runner = model_layer(&path, 60.0);
    runner.id = "runner".into();
    set(&mut runner, "animationLoop", Json::Bool(false));
    set(&mut runner, "springs", Json::Bool(false));
    let mut smeared = runner.clone();
    smeared.id = "runnerBlurred".into();
    smeared.motion_blur = true;
    let sharp = black(vec![runner]);
    let mut blur = black(vec![smeared]);
    blur.motion_blur = true;
    let travel = |frame: f64| super::place::points_travel(&Frames::new(&blur), 0, frame + blur.shutter_opens(), frame + blur.shutter_closes());
    let (moving, still) = (travel(22.0), travel(5.0));
    let differing = |frame: f64| render(&sharp, frame).pixels().iter().zip(render(&blur, frame).pixels()).filter(|(a, b)| a != b).count();
    let (smeared_pixels, still_pixels) = (differing(22.0), differing(5.0));
    assert!(moving > 1.0 && still < 1e-6 && smeared_pixels > 20 && still_pixels == 0, "{moving} {still} {smeared_pixels} {still_pixels}");
}

/// A model in the light's way puts its own shape on the plane behind it.
#[test]
fn a_model_throws_its_shadow_on_a_plane() {
    let mut plane = Layer::new();
    plane.kind = "shape".into();
    plane.shape_kind = "rect".into();
    plane.duration = 60.0;
    plane.three_d = true;
    plane.color = Color::WHITE;
    base(&mut plane, slot::POSITION_X, 100.0);
    base(&mut plane, slot::POSITION_Y, 100.0);
    base(&mut plane, slot::SHAPE_WIDTH, 200.0);
    base(&mut plane, slot::SHAPE_HEIGHT, 200.0);
    let mut lamp = Layer::new();
    lamp.kind = "light".into();
    lamp.three_d = true;
    lamp.duration = 60.0;
    lamp.light_kind = core_lights::POINT;
    lamp.color = Color::WHITE;
    lamp.light_shadows = true;
    base(&mut lamp, slot::LIGHT_SHADOW_DARKNESS, 100.0);
    base(&mut lamp, slot::POSITION_X, 20.0);
    base(&mut lamp, slot::POSITION_Y, 100.0);
    base(&mut lamp, slot::POSITION_Z, -300.0);
    let mut cube = model_layer(&cube_file(), 40.0);
    base(&mut cube, slot::POSITION_Z, -100.0);
    cube.casts_shadows = true;
    let casting = render(&black(vec![lamp.clone(), cube.clone(), plane.clone()]), 10.0);
    cube.casts_shadows = false;
    let not = render(&black(vec![lamp, cube, plane]), 10.0);
    // The ray from the lamp through the cube meets the plane right of the middle.
    let (shaded, clear) = (px(&casting, 150, 100), px(&not, 150, 100));
    assert!(clear[0] > 60 && shaded[0] < clear[0] / 2, "{shaded:?} {clear:?}");
    assert_eq!(px(&casting, 30, 100), px(&not, 30, 100), "nothing else changes");
}

/// Drawn so: the hair where its springs have it, not where the head is.
#[test]
fn a_model_is_drawn_with_its_hair_swung() {
    let path = write("drawn-hair.gltf", &spring_file(false));
    let mut swung = model_layer(&path, 60.0);
    swung.id = "swungDrawn".into();
    set(&mut swung, "animationLoop", Json::Bool(false));
    let mut stiff = swung.clone();
    stiff.id = "stiffDrawn".into();
    set(&mut stiff, "springs", Json::Bool(false));
    let (a, b) = (render(&black(vec![swung]), 30.0), render(&black(vec![stiff]), 30.0));
    let differ = a.pixels().iter().zip(b.pixels()).filter(|(x, y)| x != y).count();
    assert!(differ > 50, "{differ} pixels differ from it held stiff");
}
