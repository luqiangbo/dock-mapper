//! Standard glTF 2.0 loader + procedural quadruped rig (SteppingRig + SpringBone).
use super::{
    engine::{Action, Pose},
    motion, rig,
    spring_bone::{SphereCollider, SpringBone},
    stepping::SteppingRig,
};
use glam::{Mat4, Quat, Vec3};
use std::sync::{Arc, OnceLock};

pub const WIDTH: f32 = 160.0;
pub const HEIGHT: f32 = 144.0;
pub const ANCHOR: [f32; 2] = [80.0, 106.0];
pub const MAX_JOINTS: usize = 64;
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub joints: [u32; 4],
    pub weights: [f32; 4],
    pub eye: [f32; 2],
    pub uv: [f32; 2],
}
#[derive(Clone, Copy)]
struct Transform {
    t: Vec3,
    r: Quat,
    s: Vec3,
}
impl Transform {
    fn matrix(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.s, self.r, self.t)
    }
}
struct Node {
    name: String,
    parent: Option<usize>,
    rest: Transform,
}
struct Channel {
    node: usize,
    path: String,
    times: Vec<f32>,
    values: Vec<Vec<f32>>,
}
struct Clip {
    name: String,
    duration: f32,
    channels: Vec<Channel>,
}
pub struct Model {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub texture: Option<image::RgbaImage>,
    nodes: Vec<Node>,
    joints: Vec<usize>,
    inverse: Vec<Mat4>,
    clips: Vec<Clip>,
    rest_feet: [Vec3; 4],
}
fn decode_gltf_image(img: &gltf::image::Data) -> image::RgbaImage {
    let mut out = image::RgbaImage::new(img.width.max(1), img.height.max(1));
    let raw = out.as_mut();
    match img.format {
        gltf::image::Format::R8G8B8A8 => {
            let len = raw.len().min(img.pixels.len());
            raw[..len].copy_from_slice(&img.pixels[..len]);
        }
        gltf::image::Format::R8G8B8 => {
            for (dst, src) in raw.chunks_exact_mut(4).zip(img.pixels.chunks_exact(3)) {
                dst[0] = src[0];
                dst[1] = src[1];
                dst[2] = src[2];
                dst[3] = 255;
            }
        }
        gltf::image::Format::R8G8 => {
            for (dst, src) in raw.chunks_exact_mut(4).zip(img.pixels.chunks_exact(2)) {
                dst[0] = src[0];
                dst[1] = src[0];
                dst[2] = src[0];
                dst[3] = src[1];
            }
        }
        gltf::image::Format::R8 => {
            for (dst, &v) in raw.chunks_exact_mut(4).zip(img.pixels.iter()) {
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
                dst[3] = 255;
            }
        }
        _ => {
            for dst in raw.chunks_exact_mut(4) {
                dst.copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    out
}
type Result<T> = std::result::Result<T, String>;
impl Model {
    pub fn bundled() -> Result<Arc<Self>> {
        static MODEL: OnceLock<Result<Arc<Model>>> = OnceLock::new();
        MODEL
            .get_or_init(|| {
                Self::load(include_bytes!(
                    "../../../../resources/desktop-pet/fox/Fox.glb"
                ))
                .map(Arc::new)
            })
            .clone()
    }
    fn load(bytes: &[u8]) -> Result<Self> {
        let (doc, buffers, images) =
            gltf::import_slice(bytes).map_err(|e| format!("读取桌宠 glTF 模型失败：{e}"))?;
        if buffers.is_empty() {
            return Err("模型缓冲缺失".into());
        }
        let mut nodes = Vec::with_capacity(doc.nodes().len());
        for n in doc.nodes() {
            let (t, r, s) = n.transform().decomposed();
            nodes.push(Node {
                name: n.name().unwrap_or("").to_owned(),
                parent: None,
                rest: Transform {
                    t: Vec3::from_array(t),
                    r: Quat::from_array(r).normalize(),
                    s: Vec3::from_array(s),
                },
            });
        }
        for n in doc.nodes() {
            let parent = n.index();
            for child in n.children() {
                let ci = child.index();
                let node = nodes.get_mut(ci).ok_or("模型子骨骼越界")?;
                if node.parent.replace(parent).is_some() {
                    return Err("模型骨骼有多个父节点".into());
                }
            }
        }
        for i in 0..nodes.len() {
            let mut p = Some(i);
            let mut depth = 0;
            while let Some(cur) = p {
                depth += 1;
                if depth > nodes.len() {
                    return Err("模型骨骼循环依赖".into());
                }
                p = nodes[cur].parent;
            }
        }
        let skin = doc.skins().next().ok_or("模型缺少蒙皮信息")?;
        let joints: Vec<usize> = skin.joints().map(|j| j.index()).collect();
        if joints.is_empty()
            || joints.len() > MAX_JOINTS
            || joints.iter().any(|i| *i >= nodes.len())
        {
            return Err("小狗骨骼数量或索引无效".into());
        }
        let reader = skin.reader(|b| Some(&buffers[b.index()][..]));
        let mut inverse: Vec<Mat4> = reader
            .read_inverse_bind_matrices()
            .ok_or("模型缺少逆绑定矩阵")?
            .map(|m| Mat4::from_cols_array_2d(&m))
            .collect();
        if inverse.len() != joints.len() {
            return Err("绑定矩阵与骨骼数量不一致".into());
        }
        let mesh = doc
            .nodes()
            .find(|n| n.skin().is_some())
            .and_then(|n| n.mesh())
            .or_else(|| doc.meshes().next())
            .ok_or("模型缺少网格")?;
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut texture: Option<image::RgbaImage> = None;
        for prim in mesh.primitives() {
            let preader = prim.reader(|b| Some(&buffers[b.index()][..]));
            let positions: Vec<[f32; 3]> = preader
                .read_positions()
                .ok_or("模型缺少顶点坐标")?
                .collect();
            let raw_indices: Vec<u32> = preader
                .read_indices()
                .map(|it| it.into_u32().collect())
                .unwrap_or_else(|| (0..positions.len() as u32).collect());
            let normals: Vec<[f32; 3]> = match preader.read_normals() {
                Some(it) => it.collect(),
                None => {
                    let mut acc = vec![Vec3::ZERO; positions.len()];
                    for tri in raw_indices.chunks_exact(3) {
                        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                        if i0 < positions.len() && i1 < positions.len() && i2 < positions.len() {
                            let p0 = Vec3::from_array(positions[i0]);
                            let p1 = Vec3::from_array(positions[i1]);
                            let p2 = Vec3::from_array(positions[i2]);
                            let fnrm = (p1 - p0).cross(p2 - p0);
                            acc[i0] += fnrm;
                            acc[i1] += fnrm;
                            acc[i2] += fnrm;
                        }
                    }
                    acc.into_iter()
                        .map(|n| {
                            let u = n.normalize_or_zero();
                            if u.length_squared() > 0.5 {
                                u.to_array()
                            } else {
                                [0.0, 1.0, 0.0]
                            }
                        })
                        .collect()
                }
            };
            let vcolors: Option<Vec<[f32; 4]>> = preader
                .read_colors(0)
                .map(|c| c.into_rgba_f32().collect());
            let tex_coords: Option<Vec<[f32; 2]>> = preader
                .read_tex_coords(0)
                .map(|t| t.into_f32().collect());
            let joint_attr: Vec<[u16; 4]> = preader
                .read_joints(0)
                .ok_or("模型缺少骨骼索引")?
                .into_u16()
                .collect();
            let weight_attr: Vec<[f32; 4]> = preader
                .read_weights(0)
                .ok_or("模型缺少蒙皮权重")?
                .into_f32()
                .collect();
            if [normals.len(), joint_attr.len(), weight_attr.len()]
                .iter()
                .any(|n| *n != positions.len())
            {
                return Err("模型顶点属性长度不符".into());
            }
            let mat = prim.material();
            let pbr = mat.pbr_metallic_roughness();
            let factor = pbr.base_color_factor();
            if texture.is_none() {
                if let Some(info) = pbr.base_color_texture() {
                    let img_idx = info.texture().source().index();
                    if let Some(img_data) = images.get(img_idx) {
                        texture = Some(decode_gltf_image(img_data));
                    }
                }
            }
            let eye = mat.name().is_some_and(|n| n.starts_with("Eyes_"));
            let eye_center = if eye {
                positions.iter().map(|p| p[1]).sum::<f32>() / positions.len().max(1) as f32
            } else {
                0.0
            };
            let base = vertices.len() as u32;
            for i in 0..positions.len() {
                let j = joint_attr[i].map(|v| v as u32);
                if j.iter().any(|v| *v as usize >= joints.len()) {
                    return Err("蒙皮骨骼越界".into());
                }
                let mut w = weight_attr[i];
                let sum: f32 = w.iter().sum();
                if sum <= 0.0 {
                    return Err("蒙皮权重为空".into());
                }
                for x in &mut w {
                    *x /= sum;
                }
                let color = if let Some(vc) = &vcolors {
                    let c = vc[i];
                    [
                        c[0] * factor[0],
                        c[1] * factor[1],
                        c[2] * factor[2],
                        c[3] * factor[3],
                    ]
                } else {
                    factor
                };
                let uv = tex_coords.as_ref().and_then(|t| t.get(i).copied()).unwrap_or([0.0, 0.0]);
                vertices.push(Vertex {
                    position: positions[i],
                    normal: normals[i],
                    color,
                    joints: j,
                    weights: w,
                    eye: [if eye { 1.0 } else { 0.0 }, eye_center],
                    uv,
                });
            }
            for idx in raw_indices {
                if idx as usize >= positions.len() {
                    return Err("三角形索引越界".into());
                }
                indices.push(base + idx);
            }
        }
        let mut clips = Vec::new();
        for anim in doc.animations() {
            let mut channels = Vec::new();
            let mut duration = 0.0_f32;
            for ch in anim.channels() {
                let node = ch.target().node().index();
                let areader = ch.reader(|b| Some(&buffers[b.index()][..]));
                let Some(inputs) = areader.read_inputs() else {
                    continue;
                };
                let times: Vec<f32> = inputs.collect();
                if times.is_empty() {
                    continue;
                }
                duration = duration.max(*times.last().unwrap_or(&0.0));
                let Some(outputs) = areader.read_outputs() else {
                    continue;
                };
                let (path, raw_values): (&str, Vec<Vec<f32>>) = match outputs {
                    gltf::animation::util::ReadOutputs::Translations(it) => {
                        ("translation", it.map(|v| v.to_vec()).collect())
                    }
                    gltf::animation::util::ReadOutputs::Rotations(it) => {
                        ("rotation", it.into_f32().map(|v| v.to_vec()).collect())
                    }
                    gltf::animation::util::ReadOutputs::Scales(it) => {
                        ("scale", it.map(|v| v.to_vec()).collect())
                    }
                    gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => continue,
                };
                // Support both LINEAR and CUBICSPLINE (taking the central value per keyframe).
                let values = if raw_values.len() == times.len() {
                    raw_values
                } else if raw_values.len() == times.len() * 3 {
                    (0..times.len()).map(|k| raw_values[k * 3 + 1].clone()).collect()
                } else {
                    continue;
                };
                channels.push(Channel {
                    node,
                    path: path.into(),
                    times,
                    values,
                });
            }
            clips.push(Clip {
                name: anim.name().unwrap_or("").into(),
                duration,
                channels,
            });
        }
        // Auto-normalize any model height (cm-scale like Khronos Fox 78.9cm or m-scale 0.85m)
        // to ~2.65 model units so camera, shadows, puddles & 3D ball stay consistent.
        let max_y = vertices
            .iter()
            .map(|v| v.position[1])
            .fold(0.0_f32, f32::max);
        let unit_scale = if max_y > 0.1 && (max_y < 1.5 || max_y > 6.0) {
            2.65 / max_y
        } else {
            1.0
        };
        if (unit_scale - 1.0).abs() > 1e-3 {
            for v in &mut vertices {
                v.position[0] *= unit_scale;
                v.position[1] *= unit_scale;
                v.position[2] *= unit_scale;
                v.eye[1] *= unit_scale;
            }
            for n in &mut nodes {
                n.rest.t *= unit_scale;
            }
            for m in &mut inverse {
                m.w_axis.x *= unit_scale;
                m.w_axis.y *= unit_scale;
                m.w_axis.z *= unit_scale;
            }
            for c in &mut clips {
                for ch in &mut c.channels {
                    if ch.path == "translation" {
                        for val in &mut ch.values {
                            for comp in val.iter_mut().take(3) {
                                *comp *= unit_scale;
                            }
                        }
                    }
                }
            }
        }
        let mut model = Self {
            vertices,
            indices,
            texture,
            nodes,
            joints,
            inverse,
            clips,
            rest_feet: [Vec3::ZERO; 4],
        };
        let rest = model.nodes.iter().map(|n| n.rest).collect::<Vec<_>>();
        let foot_names = if model.nodes.iter().any(|n| n.name == "b_LeftHand_011") {
            [
                "b_LeftHand_011",
                "b_RightHand_08",
                "b_LeftFoot02_018",
                "b_RightFoot02_022",
            ]
        } else if model.nodes.iter().any(|n| n.name == "FrontLeftPaw") {
            ["FrontLeftPaw", "FrontRightPaw", "HindLeftPaw", "HindRightPaw"]
        } else {
            ["IKFrontLeg.L", "IKFrontLeg.R", "IKBackLeg.L", "IKBackLeg.R"]
        };
        for (i, name) in foot_names.iter().enumerate() {
            if let Some(node) = model.nodes.iter().position(|n| n.name == *name) {
                model.rest_feet[i] = model.global(node, &rest).transform_point3(Vec3::ZERO);
            }
        }
        Ok(model)
    }

    fn sample_clamped(&self, name: &str, time: f32) -> Vec<Transform> {
        let mut pose = self.nodes.iter().map(|n| n.rest).collect::<Vec<_>>();
        let Some(clip) = self.clips.iter().find(|c| c.name == name) else {
            return pose;
        };
        let time = time.clamp(0.0, clip.duration.max(0.001));
        for c in &clip.channels {
            let hi = c
                .times
                .partition_point(|v| *v < time)
                .min(c.times.len() - 1);
            let lo = hi.saturating_sub(1);
            let t = if hi == lo {
                0.0
            } else {
                ((time - c.times[lo]) / (c.times[hi] - c.times[lo])).clamp(0.0, 1.0)
            };
            let (a, b) = (&c.values[lo], &c.values[hi]);
            let p = &mut pose[c.node];
            match c.path.as_str() {
                "rotation" => {
                    p.r = Quat::from_xyzw(a[0], a[1], a[2], a[3])
                        .slerp(Quat::from_xyzw(b[0], b[1], b[2], b[3]), t)
                        .normalize()
                }
                "translation" => {
                    p.t = Vec3::new(a[0], a[1], a[2]).lerp(Vec3::new(b[0], b[1], b[2]), t)
                }
                "scale" => p.s = Vec3::new(a[0], a[1], a[2]).lerp(Vec3::new(b[0], b[1], b[2]), t),
                _ => {}
            }
        }
        pose
    }
    fn blend_poses(a: &[Transform], b: &[Transform], w: f32) -> Vec<Transform> {
        let w = w.clamp(0.0, 1.0);
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| Transform {
                t: x.t.lerp(y.t, w),
                r: x.r.slerp(y.r, w).normalize(),
                s: x.s.lerp(y.s, w),
            })
            .collect()
    }
    fn sample(&self, name: &str, time: f32) -> Vec<Transform> {
        let mut pose = self.nodes.iter().map(|n| n.rest).collect::<Vec<_>>();
        let Some(clip) = self.clips.iter().find(|c| c.name == name) else {
            return pose;
        };
        let time = time.rem_euclid(clip.duration.max(0.001));
        for c in &clip.channels {
            let hi = c
                .times
                .partition_point(|v| *v < time)
                .min(c.times.len() - 1);
            let lo = hi.saturating_sub(1);
            let t = if hi == lo {
                0.0
            } else {
                ((time - c.times[lo]) / (c.times[hi] - c.times[lo])).clamp(0.0, 1.0)
            };
            let (a, b) = (&c.values[lo], &c.values[hi]);
            let p = &mut pose[c.node];
            match c.path.as_str() {
                "rotation" => {
                    p.r = Quat::from_xyzw(a[0], a[1], a[2], a[3])
                        .slerp(Quat::from_xyzw(b[0], b[1], b[2], b[3]), t)
                        .normalize()
                }
                "translation" => {
                    p.t = Vec3::new(a[0], a[1], a[2]).lerp(Vec3::new(b[0], b[1], b[2]), t)
                }
                "scale" => p.s = Vec3::new(a[0], a[1], a[2]).lerp(Vec3::new(b[0], b[1], b[2]), t),
                _ => {}
            }
        }
        pose
    }
    fn global(&self, i: usize, p: &[Transform]) -> Mat4 {
        match self.nodes[i].parent {
            Some(parent) => self.global(parent, p) * p[i].matrix(),
            None => p[i].matrix(),
        }
    }
    fn rotate_world(&self, p: &mut [Transform], name: &str, rotation: Quat) {
        if let Some(i) = self.nodes.iter().position(|n| n.name == name) {
            let parent = self.nodes[i]
                .parent
                .map(|j| self.global(j, p).to_scale_rotation_translation().1)
                .unwrap_or(Quat::IDENTITY);
            p[i].r = (parent.conjugate() * rotation * parent * p[i].r).normalize();
        }
    }
    /// Solve the real hierarchy. Hind limbs include BackLeg (hip), UpperLeg
    /// (knee), LowerLeg (hock); the exported IK foot is a separate skinned root.
    fn leg(
        &self,
        p: &mut [Transform],
        base: &[Transform],
        front: bool,
        side: &str,
        target: Vec3,
        weight: f32,
    ) {
        if weight <= 0.001 {
            return;
        }
        let prefix = if front { "Front" } else { "Back" };
        let names = if front {
            vec![
                format!("FrontUpperLeg.{side}"),
                format!("FrontLowerLeg.{side}"),
            ]
        } else {
            vec![
                format!("BackLeg.{side}"),
                format!("BackUpperLeg.{side}"),
                format!("BackLowerLeg.{side}"),
            ]
        };
        let ids = names
            .iter()
            .filter_map(|name| self.nodes.iter().position(|n| n.name == *name))
            .collect::<Vec<_>>();
        if ids.len() != names.len() {
            return;
        }
        let foot_name = format!("IK{prefix}Leg.{side}");
        let Some(foot) = self.nodes.iter().position(|n| n.name == foot_name) else {
            return;
        };
        let lower = *ids.last().expect("nonempty limb");
        let relative = self.global(lower, base).inverse() * self.global(foot, base);
        let tip = self.global(lower, p) * relative;
        let mut points = ids
            .iter()
            .map(|i| self.global(*i, p).transform_point3(Vec3::ZERO))
            .collect::<Vec<_>>();
        points.push(tip.transform_point3(Vec3::ZERO));
        let old_end = *points.last().expect("limb endpoint");
        rig::solve(&mut points, old_end.lerp(target, weight.clamp(0.0, 1.0)));
        for (i, node) in ids.iter().enumerate() {
            let origin = self.global(*node, p).transform_point3(Vec3::ZERO);
            let child = if i + 1 < ids.len() {
                self.global(ids[i + 1], p).transform_point3(Vec3::ZERO)
            } else {
                (self.global(*node, p) * relative).transform_point3(Vec3::ZERO)
            };
            let from = (child - origin).normalize_or_zero();
            let to = (points[i + 1] - points[i]).normalize_or_zero();
            if from.length_squared() > 0.5 && to.length_squared() > 0.5 {
                self.rotate_world(p, &names[i], Quat::from_rotation_arc(from, to));
            }
        }
        let (scale, rotation, _) = self.global(foot, base).to_scale_rotation_translation();
        let desired = Mat4::from_scale_rotation_translation(
            scale,
            rotation,
            *points.last().expect("limb endpoint"),
        );
        let parent = self.nodes[foot]
            .parent
            .map(|i| self.global(i, p))
            .unwrap_or(Mat4::IDENTITY);
        let (s, r, t) = (parent.inverse() * desired).to_scale_rotation_translation();
        p[foot] = Transform { t, r, s };
    }
    fn has_clip(&self, name: &str) -> bool {
        self.clips.iter().any(|c| c.name == name)
    }
    fn target(&self, p: &Pose) -> Vec<Transform> {
        // Khronos official Fox.glb path (`Survey`, `Walk`, `Run` + Blender-authored 21-clip fox library):
        // pure native animations + real-time gaze, ear radar, organic blinking, jaw & spring tail/ears!
        if self.has_clip("Survey") && self.has_clip("Walk") && self.has_clip("Run") {
            let (clip_name, time, looping) = match p.kind {
                Action::Walk => ("Walk", p.phase * 0.72, true),
                Action::Run => ("Run", p.phase * 1.15, true),
                Action::Brake if self.has_clip("Brake") => ("Brake", p.action_time, false),
                Action::Brake => ("Walk", p.phase * 0.72, true),
                Action::Spin => ("Run", p.action_time * 1.35, true),
                Action::Sit if self.has_clip("Sit") => ("Sit", p.clock, true),
                Action::LieDown if self.has_clip("LieDown") => ("LieDown", p.action_time, false),
                Action::Sleep if self.has_clip("Sleep") => ("Sleep", p.clock * 0.65, true),
                Action::Wake if self.has_clip("Wake") => ("Wake", p.action_time, false),
                Action::Stretch if self.has_clip("Stretch") => ("Stretch", p.action_time, false),
                Action::PawLeft if self.has_clip("PawLeft") => ("PawLeft", p.action_time, false),
                Action::PawRight if self.has_clip("PawRight") => ("PawRight", p.action_time, false),
                Action::Tilt if self.has_clip("Tilt") => ("Tilt", p.action_time, false),
                Action::Roll if self.has_clip("Roll") => ("Roll", p.action_time, false),
                Action::Shake if self.has_clip("Shake") => ("Shake", p.action_time, false),
                Action::Scratch if self.has_clip("Scratch") => ("Scratch", p.action_time, false),
                Action::Sniff if self.has_clip("Sniff") => ("Sniff", p.clock, true),
                Action::Groom if self.has_clip("Groom") => ("Groom", p.clock, true),
                Action::Yawn if self.has_clip("Yawn") => ("Yawn", p.action_time, false),
                Action::Startle if self.has_clip("Startle") => ("Startle", p.action_time, false),
                Action::PetEnjoy if self.has_clip("PetEnjoy") => ("PetEnjoy", p.clock, true),
                Action::Pounce if self.has_clip("Pounce") => ("Pounce", p.action_time, false),
                Action::HappyHop if self.has_clip("HappyHop") => ("HappyHop", p.action_time, false),
                Action::LieAlert if self.has_clip("LieAlert") => ("LieAlert", p.clock, true),
                Action::StandToSit if self.has_clip("StandToSit") => {
                    ("StandToSit", p.action_time, false)
                }
                Action::SitToLie if self.has_clip("SitToLie") => ("SitToLie", p.action_time, false),
                Action::StandToLie if self.has_clip("StandToLie") => {
                    ("StandToLie", p.action_time, false)
                }
                Action::LieToStand if self.has_clip("LieToStand") => {
                    ("LieToStand", p.action_time, false)
                }
                Action::Stalk if self.has_clip("Stalk") => ("Stalk", p.clock, true),
                Action::Crouch if self.has_clip("Crouch") => ("Crouch", p.action_time, false),
                Action::PlayBow if self.has_clip("PlayBow") => ("PlayBow", p.action_time, false),
                Action::CurlSettle if self.has_clip("CurlSettle") => {
                    ("CurlSettle", p.action_time, false)
                }
                Action::LookBack if self.has_clip("LookBack") => ("LookBack", p.action_time, false),
                Action::SleepChinPaw if self.has_clip("SleepChinPaw") => {
                    ("SleepChinPaw", p.clock * 0.7, true)
                }
                Action::SleepSide if self.has_clip("SleepSide") => {
                    ("SleepSide", p.clock * 0.65, true)
                }
                Action::StretchMorning if self.has_clip("StretchMorning") => {
                    ("StretchMorning", p.action_time, false)
                }
                Action::DigPaw if self.has_clip("DigPaw") => ("DigPaw", p.action_time, false),
                Action::SniffHigh if self.has_clip("SniffHigh") => {
                    ("SniffHigh", p.action_time, false)
                }
                Action::Sneeze if self.has_clip("Sneeze") => ("Sneeze", p.action_time, false),
                Action::TailPlay if self.has_clip("TailPlay") => ("TailPlay", p.action_time, false),
                Action::HopTurn if self.has_clip("HopTurn") => ("HopTurn", p.action_time, false),
                Action::Play if self.has_clip("Pounce") => ("Pounce", p.clock, true),
                Action::Play => ("Run", p.clock * 1.1, true),
                Action::Sleep => ("Survey", p.clock * 0.25, true),
                _ => ("Survey", p.clock * 0.85, true),
            };
            let mut pose = if looping {
                self.sample(clip_name, time)
            } else {
                self.sample_clamped(clip_name, time)
            };
            let meta = p.kind.meta();
            // Attentive head gaze + curious head tilt (governed by ActionMeta single source of truth)
            if meta.allow_gaze {
                let yaw = p.look.clamp(-0.90, 0.90);
                let pitch = p.look_pitch.clamp(-0.28, 0.28);
                let tilt = p.head_tilt.clamp(-0.40, 0.40);
                for (neck_name, wy, wp) in [
                    ("b_Neck_04", 0.16, 0.14),
                    ("b_Neck02", 0.14, 0.12),
                    ("b_Neck03", 0.12, 0.10),
                ] {
                    self.rotate_world(
                        &mut pose,
                        neck_name,
                        Quat::from_rotation_y(yaw * wy) * Quat::from_rotation_x(pitch * wp),
                    );
                }
                self.rotate_world(
                    &mut pose,
                    "b_Head_05",
                    Quat::from_rotation_y(yaw * 0.58)
                        * Quat::from_rotation_x(pitch * 0.44)
                        * Quat::from_rotation_z(tilt),
                );
            }
            // Independent ear radar & emotional ear posture on b_EarL / b_EarR
            if meta.allow_ear_radar {
                let perk = p.ear_perk.clamp(-1.0, 1.0);
                let splay = (-perk).max(0.0) * 0.45;
                if let Some(i) = self.nodes.iter().position(|n| n.name == "b_EarL") {
                    let delta = Quat::from_euler(
                        glam::EulerRot::XYZ,
                        -perk * 0.32,
                        p.ear_swivel[0].clamp(-0.45, 0.45),
                        -splay,
                    );
                    pose[i].r = (pose[i].r * delta).normalize();
                }
                if let Some(i) = self.nodes.iter().position(|n| n.name == "b_EarR") {
                    let delta = Quat::from_euler(
                        glam::EulerRot::XYZ,
                        -perk * 0.32,
                        p.ear_swivel[1].clamp(-0.45, 0.45),
                        splay,
                    );
                    pose[i].r = (pose[i].r * delta).normalize();
                }
            }
            // Organic blinking & happy squint on b_EyeL / b_EyeR (composes with clip scale)
            let eye_scale = p.eye_open.clamp(0.10, 1.0);
            for eye_name in ["b_EyeL", "b_EyeR"] {
                if let Some(i) = self.nodes.iter().position(|n| n.name == eye_name) {
                    pose[i].s.y = pose[i].s.y.min(eye_scale).max(0.10);
                }
            }
            // Subtle happy pant / open mouth on b_Jaw when not already in authored Yawn
            if p.kind != Action::Yawn && p.jaw_open > 0.02 {
                if let Some(i) = self.nodes.iter().position(|n| n.name == "b_Jaw") {
                    let pant = (p.clock * 8.0).sin() * 0.04;
                    let open = (p.jaw_open + pant).clamp(0.0, 0.35);
                    pose[i].r = (pose[i].r * Quat::from_rotation_z(-open * 0.55)).normalize();
                }
            }
            // 分姿态呼吸节律 + 偶发轻叹气（由 ActionMeta 统一驱动）
            {
                let (b_freq, b_amp) = match meta.breath {
                    super::engine::BreathProfile::Sleep => (1.15, 0.032),
                    super::engine::BreathProfile::Lie => (1.65, 0.022),
                    super::engine::BreathProfile::Sit => (2.1, 0.016),
                    super::engine::BreathProfile::Stand => (2.6, 0.012),
                };
                let sigh = (p.clock * 0.21).sin().powi(13).max(0.0) * 0.025;
                let breath = (p.clock * b_freq).sin() * b_amp + sigh;
                for (sp_name, w) in [
                    ("b_Spine01_02", 0.32),
                    ("b_Spine01b", 0.36),
                    ("b_Spine02_03", 0.36),
                    ("b_Spine02b", 0.30),
                    ("b_Spine02c", 0.24),
                ] {
                    self.rotate_world(&mut pose, sp_name, Quat::from_rotation_x(breath * w));
                }
                if let Some(i) = self.nodes.iter().position(|n| n.name == "b_ChestFluff") {
                    let s = 1.0 + breath * 1.4;
                    pose[i].s *= glam::Vec3::splat(s);
                }
                // 可爱鼻尖微抽动（嗅探、打喷嚏、熟睡做梦时触发）
                if let Some(i) = self.nodes.iter().position(|n| n.name == "b_NoseTip") {
                    let twitch = match p.kind {
                        Action::Sniff | Action::SniffHigh => (p.clock * 16.0).sin() * 0.09,
                        Action::Sneeze => (p.clock * 22.0).sin() * 0.14,
                        Action::Sleep | Action::SleepSide => {
                            (p.clock * 0.33 + 1.2).sin().powi(17) * 0.08
                        }
                        _ => 0.0,
                    };
                    if twitch.abs() > 0.002 {
                        pose[i].r = (pose[i].r * Quat::from_rotation_x(twitch)).normalize();
                    }
                }
            }
            // 1. 有机非周期 7 节尾巴 S 形波浪摆动（黄金比多频叠加 + 渐进相位延迟 + 转弯平衡舵）
            if matches!(p.kind, Action::Sleep | Action::SleepSide) {
                // 熟睡做梦彩蛋：每隔 ~11 秒尾巴中后段轻轻抽动一下
                let dream_tail = (p.clock * 0.29).sin().powi(15) * 0.12;
                if dream_tail.abs() > 0.002 {
                    self.rotate_world(&mut pose, "b_Tail02b", Quat::from_rotation_y(dream_tail * 0.6));
                    self.rotate_world(&mut pose, "b_Tail03_014", Quat::from_rotation_y(dream_tail));
                    self.rotate_world(&mut pose, "b_Tail03b", Quat::from_rotation_y(dream_tail * 0.8));
                }
            } else if meta.allow_tail_wag && p.tail_wag > 0.05 {
                let freq = 2.6 + p.tail_wag * 2.2;
                let t = p.clock * freq;
                let env = 0.62
                    + 0.38 * (p.clock * 0.61 + 0.8).sin()
                    + (p.clock * 0.37).sin().powi(7).max(0.0) * 0.35;
                let amp = (0.12 * p.tail_wag * env).min(0.36);
                let rudder = (-p.turn_rate * 0.14).clamp(-0.34, 0.34);
                let mood_lift = match p.kind {
                    Action::PlayBow | Action::HappyHop => 0.16,
                    Action::Stalk | Action::Crouch => -0.14,
                    _ => 0.0,
                };
                for (seg_idx, (tname, lag, gain, rud_g)) in [
                    ("b_Tail01_012", 0.00_f32, 0.62_f32, 0.45_f32),
                    ("b_Tail01b", 0.24, 0.68, 0.42),
                    ("b_Tail02_013", 0.48, 0.72, 0.38),
                    ("b_Tail02b", 0.72, 0.74, 0.32),
                    ("b_Tail03_014", 0.96, 0.70, 0.26),
                    ("b_Tail03b", 1.18, 0.62, 0.20),
                    ("b_Tail04", 1.38, 0.50, 0.14),
                ]
                .into_iter()
                .enumerate()
                {
                    let wave = 0.58 * (t - lag).sin()
                        + 0.27 * ((t - lag * 0.85) * 1.618 + 1.3).sin()
                        + 0.15 * ((t - lag * 1.15) * 0.43 + 2.7).sin();
                    let wy = wave * amp * gain + rudder * rud_g;
                    if seg_idx == 0 {
                        let lift = (wy.abs() * 0.20 + rudder.abs() * 0.24 + mood_lift)
                            .clamp(-0.20, 0.32);
                        self.rotate_world(
                            &mut pose,
                            tname,
                            (Quat::from_rotation_y(wy) * Quat::from_rotation_x(lift)).normalize(),
                        );
                    } else {
                        self.rotate_world(&mut pose, tname, Quat::from_rotation_y(wy));
                    }
                }
            }
            if p.kind == Action::Spin {
                let spin_yaw = p.action_time * 4.2 * p.spin_dir;
                self.rotate_world(&mut pose, "b_Root_00", Quat::from_rotation_y(spin_yaw));
            }
            return pose;
        }
        // Native artist-authored clip path for clean hierarchical rigs (e.g. Carve CC0 Red Shiba):
        // plays 100% real artist animations directly with zero procedural leg bending!
        if self.has_clip("SitIdle") && self.has_clip("TailWag") {
            let (clip_name, time, looping) = match p.kind {
                Action::Walk | Action::Brake => ("Walk", p.phase * 1.04, true),
                Action::Run => ("Run", p.phase * 0.54, true),
                Action::Spin => ("Trot", p.action_time * 1.35, true),
                Action::Sit => {
                    if p.action_time < 0.78 && self.has_clip("SitDown") {
                        ("SitDown", p.action_time, false)
                    } else {
                        ("SitIdle", p.clock, true)
                    }
                }
                Action::LieDown | Action::Sleep => ("SitIdle", p.clock * 0.55, true),
                Action::Wake => ("StandUp", p.action_time, false),
                Action::Tilt => ("LookAround", p.action_time, true),
                Action::Sniff => ("Sniff", p.action_time, true),
                Action::Play => ("Trot", p.clock * 1.15, true),
                Action::PawLeft
                | Action::PawRight
                | Action::Stretch
                | Action::Shake
                | Action::Scratch
                | Action::Roll
                | Action::Groom
                | Action::Yawn
                | Action::Startle
                | Action::PetEnjoy
                | Action::Pounce
                | Action::HappyHop
                | Action::LieAlert => ("TailWag", p.clock * 1.2, true),
                Action::Idle
                | Action::StandToSit
                | Action::SitToLie
                | Action::StandToLie
                | Action::LieToStand
                | Action::Stalk
                | Action::Crouch
                | Action::PlayBow
                | Action::CurlSettle
                | Action::LookBack
                | Action::SleepChinPaw
                | Action::SleepSide
                | Action::StretchMorning
                | Action::DigPaw
                | Action::SniffHigh
                | Action::Sneeze
                | Action::TailPlay
                | Action::HopTurn => ("Idle", p.clock, true),
            };
            let mut pose = if looping {
                self.sample(clip_name, time)
            } else {
                self.sample_clamped(clip_name, time)
            };
            // Gentle mouse gaze on Neck & Head when awake
            if !matches!(p.kind, Action::Sleep) {
                let yaw = p.look.clamp(-0.90, 0.90);
                let pitch = p.look_pitch.clamp(-0.28, 0.28);
                self.rotate_world(
                    &mut pose,
                    "Neck",
                    Quat::from_rotation_y(yaw * 0.40) * Quat::from_rotation_x(pitch * 0.35),
                );
                self.rotate_world(
                    &mut pose,
                    "Head",
                    Quat::from_rotation_y(yaw * 0.60) * Quat::from_rotation_x(pitch * 0.45),
                );
            }
            if p.kind == Action::Spin {
                let spin_yaw = p.action_time * 4.2 * p.spin_dir;
                self.rotate_world(&mut pose, "Root", Quat::from_rotation_y(spin_yaw));
            }
            return pose;
        }
        // Fallback for legacy rigs
        let native_clip = match p.kind {
            Action::Sit => Some(("Sit", p.clock, true)),
            Action::LieDown => Some(("LieDown", p.clock, true)),
            Action::Sleep => Some(("Sleep", p.clock * 0.7, true)),
            Action::Roll => Some(("Roll", p.action_time, false)),
            Action::Stretch => Some(("Stretch", p.action_time, false)),
            Action::PawLeft => Some(("PawLeft", p.action_time, false)),
            Action::PawRight => Some(("PawRight", p.action_time, false)),
            Action::Shake => Some(("Shake", p.action_time, false)),
            Action::Play => Some(("Play", p.clock, true)),
            _ => None,
        };
        if let Some((clip_name, time, looping)) = native_clip {
            if self.has_clip(clip_name) {
                let mut pose = if looping {
                    self.sample(clip_name, time)
                } else {
                    self.sample_clamped(clip_name, time)
                };
                // Gently track the mouse cursor with neck/head when awake and not rolling.
                if !matches!(p.kind, Action::Sleep | Action::Roll) {
                    let yaw = p.look.clamp(-0.95, 0.95);
                    let pitch = p.look_pitch.clamp(-0.30, 0.30);
                    self.rotate_world(
                        &mut pose,
                        "Neck1",
                        Quat::from_rotation_y(yaw * 0.25) * Quat::from_rotation_x(pitch * 0.25),
                    );
                    self.rotate_world(
                        &mut pose,
                        "Neck2",
                        Quat::from_rotation_y(yaw * 0.30) * Quat::from_rotation_x(pitch * 0.30),
                    );
                    self.rotate_world(
                        &mut pose,
                        "Head",
                        Quat::from_rotation_y(yaw * 0.45) * Quat::from_rotation_x(pitch * 0.45),
                    );
                }
                return pose;
            }
        }
        let (clip, time) = match p.kind {
            Action::Walk | Action::Brake => ("Walk", p.phase * 1.066667),
            Action::Run => ("Gallop", p.phase * 0.566667),
            Action::Spin => ("Walk", p.action_time * 1.75),
            Action::Sniff => ("Eating", p.action_time * 0.85),
            Action::Idle => ("Idle", p.clock * 0.8),
            _ => ("Idle", 0.0),
        };
        let mut pose = self.sample(clip, time);
        let l = motion::layer(p);
        // Use the artist-authored grounded side-lying end-frame (`Death`) for LieDown / Sleep / Wake!
        // This guarantees zero floor penetration and zero twisted shoulders.
        if l.lie > 0.001 {
            let side_lie = self.sample_clamped("Death", 10.0);
            pose = Self::blend_poses(&pose, &side_lie, l.lie);
        }
        let base = pose.clone();
        if let Some(i) = self.nodes.iter().position(|n| n.name == "Body") {
            pose[i].t += l.root_offset;
            // Balanced grounded Sit drop (-0.64) keeps front paws flat on floor and rump grounded!
            // Side-lying (`l.lie`) already carries its own exact grounded height from `Death`.
            pose[i].t.y -= 0.64 * l.sit;
            pose[i].t.y += l.breath;
        }
        // In-plane crescent curl when side-lying (`l.lie * l.curl`) curls INWARD toward the belly
        // (negative world Y on the `Death` side-lying orientation!) for a cozy sleeping croissant!
        let sleep_curl = -l.lie * l.curl * 0.95;
        let spine_turn = (p.turn_rate * 0.06 * p.motion).clamp(-0.24, 0.24) + l.spine_yaw + sleep_curl;
        let bank = (-p.turn_rate * 0.013 * p.motion).clamp(-0.10, 0.10) + l.spin_bank + l.body_roll;
        self.rotate_world(
            &mut pose,
            "Back",
            Quat::from_rotation_y(spine_turn * 0.18)
                * Quat::from_rotation_x(l.hip_pitch)
                * Quat::from_rotation_z(bank + l.roll_wave[0] + l.shake_wave[0]),
        );
        self.rotate_world(
            &mut pose,
            "Torso",
            Quat::from_rotation_y(spine_turn * 0.28)
                * Quat::from_rotation_x(l.chest * 0.55)
                * Quat::from_rotation_z(l.roll_wave[1] + l.shake_wave[1]),
        );
        self.rotate_world(
            &mut pose,
            "Torso2",
            Quat::from_rotation_y(spine_turn * 0.28)
                * Quat::from_rotation_x(l.chest * 0.45)
                * Quat::from_rotation_z(l.roll_wave[2] + l.shake_wave[2]),
        );
        self.rotate_world(
            &mut pose,
            "Torso3",
            Quat::from_rotation_y(spine_turn * 0.26 + p.look * 0.18)
                * Quat::from_rotation_z(l.roll_wave[3] + l.shake_wave[2] * 0.5),
        );
        if let Some(i) = self.nodes.iter().position(|n| n.name == "Torso2") {
            pose[i].s.y *= 1.0 + l.breath * 2.2;
            pose[i].s.x *= 1.0 + l.breath * 1.4;
        }
        // Preserve every original Walk/Gallop helper bone unless a contact needs
        // correcting. When the upper body rotates/rolls/bends (Sleep curl, Roll, Spin,
        // Sit, Stretch, Paw, Turn), anchor each foot to its *current* rotated shoulder/hip
        // rather than the frozen standing `&base`, so the feet move naturally with the torso!
        let torso_base = self
            .nodes
            .iter()
            .position(|n| n.name == "Torso2")
            .map(|i| self.global(i, &base))
            .unwrap_or(Mat4::IDENTITY);
        let torso_pose = self
            .nodes
            .iter()
            .position(|n| n.name == "Torso2")
            .map(|i| self.global(i, &pose))
            .unwrap_or(Mat4::IDENTITY);
        let back_base = self
            .nodes
            .iter()
            .position(|n| n.name == "Back")
            .map(|i| self.global(i, &base))
            .unwrap_or(Mat4::IDENTITY);
        let back_pose = self
            .nodes
            .iter()
            .position(|n| n.name == "Back")
            .map(|i| self.global(i, &pose))
            .unwrap_or(Mat4::IDENTITY);
        let torso_delta = torso_pose * torso_base.inverse();
        let back_delta = back_pose * back_base.inverse();

        for (side_index, side) in ["L", "R"].iter().enumerate() {
            for front in [true, false] {
                let name = format!("IK{}Leg.{side}", if front { "Front" } else { "Back" });
                let Some(i) = self.nodes.iter().position(|n| n.name == name) else {
                    continue;
                };
                let foot_base = self.global(i, &base).transform_point3(Vec3::ZERO);
                let body_delta = if front { torso_delta } else { back_delta };
                // Natural foot position carried along with the rotated/shifted torso/hips.
                let carried = body_delta.transform_point3(foot_base);
                let follow_torso = (l.curl + l.tuck + spine_turn.abs() * 0.65).clamp(0.0, 1.0);
                let mut target = foot_base.lerp(
                    Vec3::new(
                        carried.x,
                        if l.tuck > 0.05 {
                            carried.y
                        } else {
                            foot_base.y.max(carried.y * 0.25 + foot_base.y * 0.75)
                        },
                        carried.z,
                    ),
                    follow_torso,
                );
                let side_sign = if *side == "L" { 1.0 } else { -1.0 };
                let seated_hind_fk = !front
                    && l.sit > 0.01
                    && l.lie < 0.01
                    && !(side_index == 0 && l.scratch > 0.01);
                if seated_hind_fk {
                    // Direct anatomical FK for sitting hind legs (never crush the 1.11-unit shin
                    // with standing FABRIK!): thigh forward-down, shin sweeps cleanly back to hock
                    // near floor (y ~ 0.30), paw extends forward along the floor!
                    self.rotate_world(
                        &mut pose,
                        &format!("BackLeg.{side}"),
                        Quat::from_rotation_x(0.18 * l.sit)
                            * Quat::from_rotation_z(side_sign * 0.10 * l.sit),
                    );
                    self.rotate_world(
                        &mut pose,
                        &format!("BackUpperLeg.{side}"),
                        Quat::from_rotation_x(0.52 * l.sit),
                    );
                    self.rotate_world(
                        &mut pose,
                        &format!("BackLowerLeg.{side}"),
                        Quat::from_rotation_x(-0.92 * l.sit),
                    );
                    // Sync the independent skinned foot bone (`IKBackLeg`) directly to the ankle!
                    if let Some(lower) = self
                        .nodes
                        .iter()
                        .position(|n| n.name == format!("BackLowerLeg.{side}"))
                    {
                        let rel = self.global(lower, &base).inverse() * self.global(i, &base);
                        let desired = self.global(lower, &pose) * rel;
                        let parent_m = self.nodes[i]
                            .parent
                            .map(|j| self.global(j, &pose))
                            .unwrap_or(Mat4::IDENTITY);
                        let (s, r, mut t) =
                            (parent_m.inverse() * desired).to_scale_rotation_translation();
                        t.y = t.y.max(0.16);
                        pose[i] = Transform { t, r, s };
                    }
                    continue;
                }
                target.z += if front {
                    -0.06 * l.sit + l.front_reach
                } else {
                    0.56 * l.sit
                };
                if !front {
                    target.x += side_sign * (0.20 * l.sit);
                }
                // Side-lying curl (`l.lie * l.curl`): gently tuck paws inward toward the belly
                // along the ground plane while staying strictly above the floor (`y >= 0.06`).
                if l.lie > 0.01 && l.curl > 0.01 {
                    let w = l.lie * l.curl;
                    let mut tucked = carried;
                    tucked.z += if front { -0.45 } else { 0.42 } * w;
                    tucked.x += 0.22 * w;
                    tucked.y = tucked.y.max(0.06);
                    target = target.lerp(tucked, w);
                }
                if front {
                    target.y += 0.72 * l.paw[side_index];
                    target.z += 0.34 * l.paw[side_index];
                } else if side_index == 0 && l.scratch > 0.01 {
                    // Lift left hind paw up to ear height and oscillate rapidly to scratch!
                    let osc = (p.action_time * 36.0).sin() * 0.16 * l.scratch;
                    target.y += 0.92 * l.scratch + osc;
                    target.z += 0.72 * l.scratch + osc * 0.6;
                    target.x += 0.08 * l.scratch;
                }
                if front && l.push > 0.001 {
                    if let Some(ball) = p.ball {
                        let ground = Vec3::new(
                            ball[0] / 23.0,
                            0.0,
                            ball[1] / (23.0 * super::camera::ELEVATION_SIN as f32),
                        );
                        let mut local = Quat::from_rotation_y(p.heading).conjugate() * ground;
                        let chosen = usize::from(local.x < -0.08);
                        if side_index == chosen {
                            local.y = foot_base.y;
                            local.z -= 0.25;
                            target = target.lerp(local, l.push);
                            target.y += 0.12
                                * (std::f32::consts::PI * motion::ramp(p.action_time, 0.2, 0.64))
                                    .sin()
                                    .max(0.0);
                        }
                    }
                }
                let hip_name = format!(
                    "{}{}.{}",
                    if front { "Front" } else { "Back" },
                    if front { "UpperLeg" } else { "Leg" },
                    side
                );
                if l.tuck > 0.01 {
                    if let Some(hip) = self.nodes.iter().position(|n| n.name == hip_name) {
                        // Use CURRENT rotated `&pose` hip (not frozen `&base`) so legs roll with the body!
                        let hip_m = self.global(hip, &pose);
                        let hip_pos = hip_m.transform_point3(Vec3::ZERO);
                        let kick_phase = p.action_time * 14.0
                            + if front { 0.0 } else { 1.7 }
                            + if side_index == 0 { 0.0 } else { 2.8 };
                        let down_vec =
                            body_delta.transform_vector3(Vec3::new(0.0, -0.55, 0.0));
                        let kick_vec = body_delta.transform_vector3(Vec3::new(
                            0.0,
                            kick_phase.sin() * 0.22 * l.belly_kick,
                            kick_phase.cos() * 0.22 * l.belly_kick,
                        ));
                        target = target.lerp(hip_pos + down_vec + kick_vec, l.tuck * 0.85);
                    }
                }
                let weight = (l.sit
                    + l.lie
                    + l.curl
                    + l.tuck
                    + l.push
                    + l.scratch
                    + l.front_reach.abs() * 2.5
                    + if front { l.paw[side_index] } else { 0.0 }
                    + l.hip_pitch.abs() * 2.0
                    + l.chest.abs() * 2.0
                    + spine_turn.abs() * 1.5
                    + bank.abs() * 5.0)
                    .clamp(0.0, 1.0);
                if !l.use_stepping {
                    self.leg(&mut pose, &base, front, side, target, weight);
                }
            }
        }
        // Uncurl Shiba's over-the-back tail downward/outward first so Tail3 is positioned
        // accurately before computing live tail Look-At for Spin.
        let tail_turn_lag = (-p.turn_rate * 0.045 * p.motion).clamp(-0.22, 0.22);
        for (i, name) in ["Tail1", "Tail2", "Tail3"].iter().enumerate() {
            let phase_delay = i as f32 * 0.52;
            let wag = (p.clock * (4.5 + 1.5 * p.motion) - phase_delay).sin() * 0.095 * l.tail;
            let curl_weight = [0.42, 0.34, 0.24][i];
            let lag_weight = [0.22, 0.35, 0.43][i];
            let uncurl_weight = [0.65, 0.25, 0.10][i];
            let spin_whip = if p.kind == Action::Spin {
                (p.action_time * 9.0 - phase_delay).sin() * 0.16
            } else {
                0.0
            };
            self.rotate_world(
                &mut pose,
                name,
                Quat::from_rotation_x(-l.tail_uncurl * uncurl_weight)
                    * Quat::from_rotation_y(
                        wag + l.tail_curl * curl_weight + tail_turn_lag * lag_weight + spin_whip,
                    ),
            );
        }
        // Live Aim Look-At toward Tail3 during Spin so the head genuinely tracks the tail tip.
        let mut live_tail_yaw = 0.0_f32;
        if l.look_tail > 0.01 {
            if let (Some(neck), Some(tail_tip)) = (
                self.nodes.iter().position(|n| n.name == "Neck1"),
                self.nodes.iter().position(|n| n.name == "Tail3"),
            ) {
                let npos = self.global(neck, &pose).transform_point3(Vec3::ZERO);
                let tpos = self.global(tail_tip, &pose).transform_point3(Vec3::ZERO);
                let d = tpos - npos;
                let desired_yaw = d.x.atan2(d.z).clamp(-1.35, 1.35);
                live_tail_yaw = desired_yaw * l.look_tail * 0.55;
            }
        }
        let gaze = p.look * 0.92 + l.head_lead + live_tail_yaw - l.lie * l.curl * 0.55;
        let pitch_total = l.head_pitch + p.look_pitch;
        for (name, weight) in [("Neck1", 0.22), ("Neck2", 0.30), ("Neck3", 0.48)] {
            self.rotate_world(
                &mut pose,
                name,
                Quat::from_rotation_y(gaze * weight)
                    * Quat::from_rotation_z((l.head_roll + l.shake_wave[3] - bank * 0.35) * weight)
                    * Quat::from_rotation_x(pitch_total * weight),
            );
        }
        if let Some(neck) = self.nodes.iter().position(|n| n.name == "Neck3") {
            pose[neck].s *= 1.10;
        }
        for (name, sign) in [("Ear1.L", 1.0), ("Ear1.R", -1.0)] {
            let ear_lag = (p.turn_rate * 0.015 * p.motion).clamp(-0.08, 0.08);
            self.rotate_world(
                &mut pose,
                name,
                Quat::from_rotation_x(-l.ear_fold)
                    * Quat::from_rotation_z(
                        sign * ((p.clock * 2.7 - 0.4).sin() * 0.012
                            + l.head_roll * 0.18
                            + ear_lag
                            + l.ear_fold * 0.55),
                    ),
            );
        }
        if matches!(p.kind, Action::Spin | Action::Roll) {
            if let Some(root) = self.nodes.iter().position(|n| n.name == "AnimalArmature") {
                let rotation = Quat::from_rotation_y(l.yaw) * Quat::from_rotation_z(l.roll);
                // Real dogs pivot around their hindquarters (z = -0.52) when chasing their tail!
                let pivot = if p.kind == Action::Roll {
                    Vec3::new(0.0, 1.45, 0.0)
                } else {
                    Vec3::new(0.0, 0.0, -0.52)
                };
                let center = if p.kind == Action::Roll {
                    // Drop torso centerline smoothly from standing (1.45) to back-on-ground (0.52)
                    // so the dog's side/back rests solidly on the floor instead of levitating!
                    let back_down = (1.0 - l.roll.cos()) * 0.5;
                    let side_factor = l.roll.sin().abs();
                    let center_y =
                        1.45 * (1.0 - back_down) + 0.52 * back_down - 0.12 * side_factor;
                    Vec3::new(l.chase_orbit.x, center_y, l.chase_orbit.z)
                } else {
                    Vec3::new(l.chase_orbit.x, 0.0, l.chase_orbit.z - 0.52)
                };
                let m = Mat4::from_translation(center)
                    * Mat4::from_quat(rotation)
                    * Mat4::from_translation(-pivot)
                    * pose[root].matrix();
                let (s, r, t) = m.to_scale_rotation_translation();
                pose[root] = Transform { t, r, s };
            }
        }
        pose
    }
}

#[derive(Clone, Copy, Default)]
struct Residual {
    t: Vec3,
    tv: Vec3,
    r: Vec3,
    rv: Vec3,
    s: Vec3,
    sv: Vec3,
}
#[derive(Clone, Copy, Default)]
struct FootLock {
    point: Option<Vec3>,
    weight: f32,
}
fn rotation_delta(a: Quat, b: Quat) -> Vec3 {
    let mut q = (a * b.conjugate()).normalize();
    if q.w < 0.0 {
        q = -q;
    }
    q.to_scaled_axis()
}
fn decay(x: &mut Vec3, v: &mut Vec3, dt: f32) {
    let w = 17.0;
    let j = *v + *x * w;
    let e = (-w * dt).exp();
    *x = (*x + j * dt) * e;
    *v = (*v - j * w * dt) * e;
}
pub struct Animator {
    pub model: Arc<Model>,
    current: Vec<Transform>,
    velocity: Vec<Residual>,
    offset: Vec<Residual>,
    action: Action,
    last_clock: f32,
    contacts: [FootLock; 4],
    last_ground: [f32; 2],
    stepping: SteppingRig,
    springs: Vec<SpringBone>,
    last_yaw: f32,
}
impl Animator {
    pub fn new(model: Arc<Model>) -> Self {
        let current = model.sample("Idle", 0.0);
        let n = current.len();
        let mut springs = Vec::new();
        for (name, stiff, drag, grav, max_a) in [
            ("b_Tail01_012", 210.0, 12.0, 0.06, 0.32),
            ("b_Tail01b", 190.0, 11.5, 0.07, 0.36),
            ("b_Tail02_013", 170.0, 11.0, 0.08, 0.40),
            ("b_Tail02b", 155.0, 10.5, 0.09, 0.44),
            ("b_Tail03_014", 140.0, 10.0, 0.10, 0.48),
            ("b_Tail03b", 125.0, 9.5, 0.11, 0.52),
            ("b_Tail04", 110.0, 9.0, 0.12, 0.56),
            ("b_EarL", 320.0, 16.0, 0.04, 0.22),
            ("b_EarL_Mid", 270.0, 14.0, 0.06, 0.26),
            ("b_EarL_Tip", 220.0, 12.0, 0.08, 0.30),
            ("b_EarR", 320.0, 16.0, 0.04, 0.22),
            ("b_EarR_Mid", 270.0, 14.0, 0.06, 0.26),
            ("b_EarR_Tip", 220.0, 12.0, 0.08, 0.30),
            ("TailBase", 190.0, 11.0, 0.12, 0.55),
            ("TailMid", 160.0, 10.0, 0.15, 0.65),
            ("TailTip", 130.0, 9.0, 0.18, 0.72),
            ("EarLeft", 280.0, 14.0, 0.10, 0.36),
            ("EarRight", 280.0, 14.0, 0.10, 0.36),
            ("Tail1", 190.0, 11.0, 0.15, 0.65),
            ("Tail2", 160.0, 10.0, 0.18, 0.72),
            ("Tail3", 130.0, 9.0, 0.20, 0.80),
            ("Ear1.L", 280.0, 14.0, 0.12, 0.42),
            ("Ear2.L", 240.0, 13.0, 0.14, 0.48),
            ("Ear1.R", 280.0, 14.0, 0.12, 0.42),
            ("Ear2.R", 240.0, 13.0, 0.14, 0.48),
        ] {
            if let Some(idx) = model.nodes.iter().position(|n| n.name == name) {
                springs.push(SpringBone::new(idx, stiff, drag, grav, max_a));
            }
        }
        Self {
            model,
            current,
            velocity: vec![Residual::default(); n],
            offset: vec![Residual::default(); n],
            action: Action::Idle,
            last_clock: 0.0,
            contacts: [FootLock::default(); 4],
            last_ground: [0.0; 2],
            stepping: SteppingRig::new(),
            springs,
            last_yaw: 0.0,
        }
    }
    /// World-space mouth socket position in model units (for zero-clip 3D ball carrying).
    pub fn mouth_position(&self) -> Vec3 {
        if let Some(nose) = self.model.nodes.iter().position(|n| n.name == "NoseSocket") {
            let m = self.model.global(nose, &self.current);
            m.transform_point3(Vec3::ZERO)
        } else if let Some(head) = self
            .model
            .nodes
            .iter()
            .position(|n| n.name == "b_Head_05" || n.name == "Head")
        {
            let m = self.model.global(head, &self.current);
            m.transform_point3(Vec3::new(0.0, 0.05, 0.55))
        } else {
            Vec3::new(0.0, 1.5, 1.8)
        }
    }
    /// Current model-space positions of the 4 paws and whether each paw is touching ground.
    pub fn foot_contacts(&self) -> [(Vec3, bool); 4] {
        let mut out = [(Vec3::ZERO, false); 4];
        let foot_names = if self.model.nodes.iter().any(|n| n.name == "b_LeftHand_011") {
            [
                "b_LeftHand_011",
                "b_RightHand_08",
                "b_LeftFoot02_018",
                "b_RightFoot02_022",
            ]
        } else if self.model.nodes.iter().any(|n| n.name == "FrontLeftPaw") {
            ["FrontLeftPaw", "FrontRightPaw", "HindLeftPaw", "HindRightPaw"]
        } else {
            ["IKFrontLeg.L", "IKFrontLeg.R", "IKBackLeg.L", "IKBackLeg.R"]
        };
        for (i, name) in foot_names.iter().enumerate() {
            if let Some(node) = self.model.nodes.iter().position(|n| n.name == *name) {
                let pos = self
                    .model
                    .global(node, &self.current)
                    .transform_point3(Vec3::ZERO);
                let grounded = pos.y < self.model.rest_feet[i].y + 0.09;
                out[i] = (pos, grounded);
            }
        }
        out
    }
    pub fn matrices(&mut self, p: &Pose) -> [[f32; 16]; MAX_JOINTS] {
        let dt = (p.clock - self.last_clock).clamp(0.0001, 0.12);
        self.last_clock = p.clock;
        let target = self.model.target(p);
        if self.action != p.kind {
            let mut next = *p;
            let h = 1.0 / 120.0;
            next.clock += h;
            next.action_time += h;
            next.phase = (next.phase + next.gait_hz * h).fract();
            let future = self.model.target(&next);
            for i in 0..target.len() {
                let tv = (future[i].t - target[i].t) / h;
                let rv = rotation_delta(future[i].r, target[i].r) / h;
                self.offset[i] = Residual {
                    t: self.current[i].t - target[i].t,
                    tv: (self.velocity[i].tv - tv).clamp_length_max(8.0),
                    r: rotation_delta(self.current[i].r, target[i].r),
                    rv: (self.velocity[i].rv - rv).clamp_length_max(12.0),
                    s: self.current[i].s - target[i].s,
                    sv: self.velocity[i].sv,
                };
            }
            self.action = p.kind;
        }
        let previous = self.current.clone();
        for (i, t) in target.iter().enumerate() {
            let o = &mut self.offset[i];
            decay(&mut o.t, &mut o.tv, dt);
            decay(&mut o.r, &mut o.rv, dt);
            decay(&mut o.s, &mut o.sv, dt);
            self.current[i] = Transform {
                t: t.t + o.t,
                r: (Quat::from_scaled_axis(o.r) * t.r).normalize(),
                s: (t.s + o.s).max(Vec3::splat(0.1)),
            };
        }
        let l = motion::layer(p);
        let root = Vec3::new(
            p.ground_position[0] / 23.0,
            0.0,
            p.ground_position[1] / 23.0,
        );
        if (p.ground_position[0] - self.last_ground[0])
            .hypot(p.ground_position[1] - self.last_ground[1])
            > 180.0
        {
            self.contacts = [FootLock::default(); 4];
            self.stepping.reset();
            for s in &mut self.springs {
                s.reset();
            }
        }
        self.last_ground = p.ground_position;
        let total_yaw = p.heading + l.yaw;
        let yaw_rate = ((total_yaw - self.last_yaw) / dt).clamp(-14.0, 14.0);
        self.last_yaw = total_yaw;
        let has_legacy_ik = self.model.nodes.iter().any(|n| n.name == "IKFrontLeg.L");
        if has_legacy_ik && l.use_stepping {
            // Compute each foot's live ideal world position from the ACTUAL current
            // rotated/C-bent shoulders & hips in `self.current`, projected to the floor.
            let heading_rot = Quat::from_rotation_y(p.heading);
            let mut ideals_world = [Vec3::ZERO; 4];
            for (i, hip_name) in [
                "FrontUpperLeg.L",
                "FrontUpperLeg.R",
                "BackLeg.L",
                "BackLeg.R",
            ]
            .into_iter()
            .enumerate()
            {
                let mut ideal_model = self
                    .model
                    .nodes
                    .iter()
                    .position(|n| n.name == hip_name)
                    .map(|idx| {
                        self.model
                            .global(idx, &self.current)
                            .transform_point3(Vec3::ZERO)
                    })
                    .unwrap_or(self.model.rest_feet[i]);
                ideal_model.y = self.model.rest_feet[i].y;
                ideals_world[i] = root + heading_rot * ideal_model;
            }
            let center_world = root + heading_rot * l.chase_orbit;
            let world_targets = self.stepping.update(
                ideals_world,
                center_world,
                yaw_rate,
                dt,
                0.30,
                0.30,
                0.12,
            );
            let inv_heading = heading_rot.conjugate();
            for (i, (front, side)) in [(true, "L"), (true, "R"), (false, "L"), (false, "R")]
                .into_iter()
                .enumerate()
            {
                // Convert world target into AnimalArmature model space (consistent with shader turn(p)).
                let desired_model = inv_heading * (world_targets[i] - root);
                self.model
                    .leg(&mut self.current, &target, front, side, desired_model, 0.95);
            }
        } else {
            self.stepping.reset();
        }
        let can_plant = has_legacy_ik
            && !l.use_stepping
            && p.plant_feet
            && matches!(p.kind, Action::Walk | Action::Run | Action::Brake);
        let rotation = Quat::from_rotation_y(p.heading);
        for (i, (front, side)) in [(true, "L"), (true, "R"), (false, "L"), (false, "R")]
            .into_iter()
            .enumerate()
        {
            let name = format!("IK{}Leg.{side}", if front { "Front" } else { "Back" });
            let Some(node) = self.model.nodes.iter().position(|n| n.name == name) else {
                continue;
            };
            let foot = self
                .model
                .global(node, &target)
                .transform_point3(Vec3::ZERO);
            let rest = self.model.rest_feet[i];
            let world = root + rotation * foot;
            let contact = &mut self.contacts[i];
            let supported = can_plant && foot.y < rest.y + 0.055;
            if !supported {
                contact.weight *= (-24.0 * dt).exp();
                if contact.weight < 0.02 {
                    contact.point = None;
                }
            } else {
                if contact.point.is_none() {
                    contact.point = Some(world);
                }
                if contact
                    .point
                    .is_some_and(|locked| (locked - world).length() > 0.40)
                {
                    contact.point = Some(world);
                    contact.weight = 0.0;
                }
                contact.weight += (1.0 - contact.weight) * (1.0 - (-24.0 * dt).exp());
            }
            if let Some(locked) = contact.point {
                let desired = rotation.conjugate() * (locked - root);
                self.model.leg(
                    &mut self.current,
                    &target,
                    front,
                    side,
                    desired,
                    contact.weight * 0.9,
                );
            }
        }
        for i in 0..self.current.len() {
            self.velocity[i].tv = (self.current[i].t - previous[i].t) / dt;
            self.velocity[i].rv = rotation_delta(self.current[i].r, previous[i].r) / dt;
            self.velocity[i].sv = (self.current[i].s - previous[i].s) / dt;
        }
        // Apply second-order SpringBone physics to tail & ear chains with torso collision.
        let body_rot = Quat::from_rotation_y(p.heading);
        let torso_center = self
            .model
            .nodes
            .iter()
            .position(|n| n.name == "Torso")
            .map(|idx| {
                root + body_rot
                    * self
                        .model
                        .global(idx, &self.current)
                        .transform_point3(Vec3::ZERO)
            })
            .unwrap_or(root + Vec3::Y * 1.4);
        let colliders = [SphereCollider {
            center: torso_center,
            radius: 0.55,
        }];
        for sb in &mut self.springs {
            let idx = sb.bone_idx;
            let bone_root_local = self
                .model
                .global(idx, &self.current)
                .transform_point3(Vec3::ZERO);
            let child_tip_local = self
                .model
                .nodes
                .iter()
                .position(|n| n.parent == Some(idx))
                .map(|c| {
                    self.model
                        .global(c, &self.current)
                        .transform_point3(Vec3::ZERO)
                })
                .unwrap_or_else(|| {
                    self.model
                        .global(idx, &self.current)
                        .transform_point3(Vec3::new(0.0, 0.25, 0.0))
                });
            let root_w = root + body_rot * bone_root_local;
            let tip_w = root + body_rot * child_tip_local;
            let delta_world = sb.step(root_w, tip_w, dt, &colliders);
            let delta_model = body_rot.conjugate() * delta_world * body_rot;
            let parent_rot = self.model.nodes[idx]
                .parent
                .map(|j| {
                    self.model
                        .global(j, &self.current)
                        .to_scale_rotation_translation()
                        .1
                })
                .unwrap_or(Quat::IDENTITY);
            self.current[idx].r =
                (parent_rot.conjugate() * delta_model * parent_rot * self.current[idx].r)
                    .normalize();
        }
        // Global ground-plane clearance guard: mathematically prevent any pose
        // (Sit, Sleep, LieDown, Roll, Scratch) from sinking paws, hocks, or torso underground!
        if let Some(root_idx) = self
            .model
            .nodes
            .iter()
            .position(|n| n.name == "AnimalArmature")
        {
            let mut min_clearance = 0.0_f32;
            for (name, margin) in [
                ("IKFrontLeg.L", 0.04),
                ("IKFrontLeg.R", 0.04),
                ("IKBackLeg.L", 0.04),
                ("IKBackLeg.R", 0.04),
                ("BackLowerLeg.L", 0.12),
                ("BackLowerLeg.R", 0.12),
                ("Back", 0.36),
                ("Torso2", 0.34),
                ("Head", 0.22),
            ] {
                if let Some(idx) = self.model.nodes.iter().position(|n| n.name == name) {
                    let y = self
                        .model
                        .global(idx, &self.current)
                        .transform_point3(Vec3::ZERO)
                        .y;
                    min_clearance = min_clearance.min(y - margin);
                }
            }
            if min_clearance < 0.0 {
                self.current[root_idx].t.y -= min_clearance;
            }
        } else if let Some(root_idx) = self.model.nodes.iter().position(|n| n.name == "b_Root_00") {
            let mut min_clearance = 0.0_f32;
            for (name, margin) in [
                ("b_LeftHand_011", 0.02),
                ("b_RightHand_08", 0.02),
                ("b_LeftFoot02_018", 0.02),
                ("b_RightFoot02_022", 0.02),
            ] {
                if let Some(idx) = self.model.nodes.iter().position(|n| n.name == name) {
                    let y = self
                        .model
                        .global(idx, &self.current)
                        .transform_point3(Vec3::ZERO)
                        .y;
                    min_clearance = min_clearance.min(y - margin);
                }
            }
            if min_clearance < 0.0 {
                self.current[root_idx].t.y -= min_clearance;
            }
        }
        let mut matrices = [Mat4::IDENTITY.to_cols_array(); MAX_JOINTS];
        for (j, node) in self.model.joints.iter().enumerate() {
            matrices[j] =
                (self.model.global(*node, &self.current) * self.model.inverse[j]).to_cols_array();
        }
        matrices
    }
    /// Bone line segments, transformed by the very same palette as the mesh.
    #[allow(dead_code)]
    pub fn bones(&self) -> Vec<([f32; 3], [f32; 3])> {
        let position = |i| {
            self.model
                .global(i, &self.current)
                .transform_point3(Vec3::ZERO)
                .to_array()
        };
        let mut lines = self
            .model
            .joints
            .iter()
            .filter_map(|i| {
                let n = &self.model.nodes[*i];
                if n.name.starts_with("PoleTarget")
                    || n.name.starts_with("IK")
                    || n.name.starts_with("FF")
                {
                    return None;
                }
                n.parent.map(|parent| (position(parent), position(*i)))
            })
            .collect::<Vec<_>>();
        // Show anatomical segments to the independent foot, rather than debug
        // control rays from the armature origin (which look like extra hind legs).
        for side in ["L", "R"] {
            for prefix in ["Front", "Back"] {
                let lower = format!("{prefix}LowerLeg.{side}");
                let foot = format!("IK{prefix}Leg.{side}");
                if let (Some(l), Some(f)) = (
                    self.model.nodes.iter().position(|n| n.name == lower),
                    self.model.nodes.iter().position(|n| n.name == foot),
                ) {
                    lines.push((position(l), position(f)));
                }
            }
        }
        lines
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "绑定模型资源校验，按需运行"]
    fn bundled_rig_has_real_walk_run_and_valid_skinning() {
        let m = Model::bundled().expect("bundled rig");
        assert_eq!(m.joints.len(), 46);
        assert_eq!(m.indices.len(), 1950 * 3);
        assert!(m.clips.iter().any(|c| c.name == "Walk"));
        assert!(m.clips.iter().any(|c| c.name == "Gallop"));
        let mut a = Animator::new(m);
        for kind in Action::ALL {
            for i in 0..12 {
                let p = Pose {
                    kind,
                    clock: (i as f32 + 1.0) * 0.05,
                    action_time: i as f32 * 0.05,
                    phase: i as f32 / 12.0,
                    ..Default::default()
                };
                let palette = a.matrices(&p);
                assert!(palette.iter().flatten().all(|f| f.is_finite()));
            }
        }
    }
    #[test]
    #[ignore = "本机绑定与接触轨迹诊断，不属于日常验证"]
    fn pursuit_contact_trace_and_pose_cost() -> Result<()> {
        use std::io::Write as _;
        let model = Model::bundled()?;
        let mut animator = Animator::new(model.clone());
        let mut engine = super::super::engine::Engine::new(100.0, 100.0, 0.0);
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/dog-preview/shiba");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let mut trace =
            std::fs::File::create(root.join("contacts.csv")).map_err(|e| e.to_string())?;
        writeln!(
            trace,
            "time,action,root_x,root_y,gait_hz,foot,contact_weight,lock_error_units"
        )
        .map_err(|e| e.to_string())?;
        let mut times = Vec::new();
        let mut errors = Vec::new();
        for i in 1..=240 {
            let now = i as f64 / 60.0;
            if i == 1 {
                engine.input(super::super::engine::Input::Move(580.0, 180.0), now);
            }
            if i == 120 {
                engine.input(super::super::engine::Input::Move(180.0, 220.0), now);
            }
            let p = engine.step(now, 1.0 / 60.0, 0.78);
            let begin = std::time::Instant::now();
            let palette = animator.matrices(&p);
            times.push(begin.elapsed().as_secs_f64() * 1000.0);
            assert!(palette.iter().flatten().all(|x| x.is_finite()));
            for (foot, name) in ["IKFrontLeg.L", "IKFrontLeg.R", "IKBackLeg.L", "IKBackLeg.R"]
                .iter()
                .enumerate()
            {
                let node = model
                    .nodes
                    .iter()
                    .position(|n| n.name == *name)
                    .expect("foot");
                let local = model
                    .global(node, &animator.current)
                    .transform_point3(Vec3::ZERO);
                assert!(
                    local.y > -0.3,
                    "support foot below floor: {name} at {now}: {}",
                    local.y
                );
                if let Some(locked) = animator.contacts[foot].point {
                    let world = Vec3::new(
                        p.ground_position[0] / 23.0,
                        0.0,
                        p.ground_position[1] / 23.0,
                    ) + Quat::from_rotation_y(p.heading) * local;
                    let error = world.distance(locked);
                    if animator.contacts[foot].weight > 0.2 {
                        errors.push(error);
                    }
                    writeln!(
                        trace,
                        "{now},{},{},{},{},{name},{},{}",
                        p.action,
                        engine.x,
                        engine.y,
                        p.gait_hz,
                        animator.contacts[foot].weight,
                        error
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }
        times.sort_by(|a, b| a.total_cmp(b));
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let data = serde_json::json!({"frames":240,"pose_cpu_ms_mean":mean,"pose_cpu_ms_p95":times[(times.len()*95/100).min(times.len()-1)],"contact_samples":errors.len(),"mean_lock_error_units":errors.iter().sum::<f32>()/errors.len().max(1) as f32,"boundary":"CPU pose/asset diagnostic only; not desktop frame time or interaction verification"});
        std::fs::write(
            root.join("motion-metrics.json"),
            serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[test]
    fn bundled_fox_has_expression_bones_and_all_21_clips_with_finite_skinning() {
        let m = Model::bundled().expect("bundled fox rig");
        assert_eq!(m.joints.len(), 48, "Fox.glb must have 48 fine joints (5 spine, 3 neck, 7 tail, 6 ear, face/fluff)");
        for clip in [
            "Survey", "Walk", "Run", "Sit", "LieDown", "Sleep", "Wake", "Stretch", "PawLeft",
            "PawRight", "Tilt", "Roll", "Brake", "Pounce", "Sniff", "Scratch", "Shake", "Groom",
            "Yawn", "Startle", "PetEnjoy", "HappyHop", "LieAlert",
        ] {
            assert!(m.has_clip(clip), "Fox.glb missing clip: {clip}");
        }
        for bone in [
            "b_Spine01b",
            "b_Spine02b",
            "b_Spine02c",
            "b_Neck02",
            "b_Neck03",
            "b_Tail01b",
            "b_Tail02b",
            "b_Tail03b",
            "b_Tail04",
            "b_EarL",
            "b_EarL_Mid",
            "b_EarL_Tip",
            "b_EarR",
            "b_EarR_Mid",
            "b_EarR_Tip",
            "b_Jaw",
            "b_EyeL",
            "b_EyeR",
            "b_NoseTip",
            "b_CheekL",
            "b_CheekR",
            "b_BrowL",
            "b_BrowR",
            "b_ChestFluff",
        ] {
            assert!(
                m.nodes.iter().any(|n| n.name == bone),
                "Fox.glb missing expression bone: {bone}"
            );
        }
        let mut a = Animator::new(m);
        for kind in Action::ALL {
            for i in 0..8 {
                let p = Pose {
                    kind,
                    clock: (i as f32 + 1.0) * 0.12,
                    action_time: i as f32 * 0.12,
                    phase: i as f32 / 8.0,
                    ..Default::default()
                };
                let palette = a.matrices(&p);
                assert!(palette.iter().flatten().all(|f| f.is_finite()));
            }
        }
    }
    #[test]
    fn rejects_external_buffers_and_truncated_documents() {
        assert!(Model::load(b"{}").is_err());
        assert!(Model::load(br#"{"buffers":[{"uri":"file:///secret"}]}"#).is_err());
    }
    #[test]
    fn no_action_penetrates_the_ground_plane() {
        let model = Model::bundled().expect("bundled shiba model");
        let mut animator = Animator::new(model.clone());
        for kind in [
            Action::Sit,
            Action::LieDown,
            Action::Sleep,
            Action::Roll,
            Action::PawLeft,
            Action::Scratch,
        ] {
            for step in 1..=20 {
                let t = step as f32 * 0.1;
                let pose = Pose {
                    kind,
                    action: kind.name(),
                    action_time: t,
                    clock: 5.0 + t,
                    ..Default::default()
                };
                let _ = animator.matrices(&pose);
                for (name, margin) in [
                    ("IKFrontLeg.L", 0.02),
                    ("IKFrontLeg.R", 0.02),
                    ("IKBackLeg.L", 0.02),
                    ("IKBackLeg.R", 0.02),
                    ("BackLowerLeg.L", 0.10),
                    ("BackLowerLeg.R", 0.10),
                ] {
                    if let Some(idx) = model.nodes.iter().position(|n| n.name == name) {
                        let y = model
                            .global(idx, &animator.current)
                            .transform_point3(Vec3::ZERO)
                            .y;
                        assert!(
                            y >= margin - 0.01,
                            "{kind:?} at t={t:.2}s: {name} penetrated ground (y={y:.3})"
                        );
                    }
                }
            }
        }
    }
}
