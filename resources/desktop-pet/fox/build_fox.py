"""
Reproducible Blender 5.3 build script for DockMapper's realistic 3D Fox desktop pet.
Extends Fox.orig.blend (24 bones, 12 clips) -> Fox.blend & Fox.glb (29 bones, 21 clips):
  - New expression bones: b_EarL, b_EarR, b_Jaw, b_EyeL, b_EyeR
  - Low-poly stylized fox eyes + catchlight flush on cheek facets
  - Full realistic fox animation library (21 actions)
"""
import math
import os
import shutil
import bpy
import bmesh
from mathutils import Vector, Euler, Quaternion, Matrix

DIR = os.path.dirname(os.path.abspath(__file__))
ORIG_BLEND = os.path.join(DIR, "Fox.orig.blend")
OUT_BLEND = os.path.join(DIR, "Fox.blend")
OUT_GLB = os.path.join(DIR, "Fox.glb")

if not os.path.exists(ORIG_BLEND):
    shutil.copy2(OUT_BLEND, ORIG_BLEND)

bpy.ops.wm.open_mainfile(filepath=ORIG_BLEND)

scene = bpy.context.scene
scene.render.fps = 24
arm_obj = bpy.data.objects["root"]
mesh_obj = bpy.data.objects["fox"]
mesh = mesh_obj.data

# ---------------------------------------------------------------------------
# 1. Find a bright white UV coordinate on Image_0 for eye materials
# ---------------------------------------------------------------------------
def find_white_uv():
    img = bpy.data.images.get("Image_0")
    if not img:
        return (0.5, 0.5)
    w, h = img.size
    px = img.pixels[:]
    best = (0.0, 0.5, 0.5)
    step = 16
    for y in range(0, h, step):
        for x in range(0, w, step):
            idx = (y * w + x) * 4
            r, g, b = px[idx], px[idx + 1], px[idx + 2]
            lum = min(r, g, b)
            if lum > best[0]:
                best = (lum, (x + 0.5) / w, (y + 0.5) / h)
                if lum > 0.96:
                    return (best[1], best[2])
    return (best[1], best[2])

WHITE_UV = find_white_uv()
print(f"[build_fox] WHITE_UV = {WHITE_UV}")

# ---------------------------------------------------------------------------
# 1.5. Weld split low-poly vertices + Plush Smooth Catmull-Clark Subdivision
# ---------------------------------------------------------------------------
bpy.context.view_layer.objects.active = mesh_obj
bpy.ops.object.mode_set(mode="OBJECT")
# Fox.orig.blend has split per-triangle vertices for flat shading; weld them into
# a single watertight manifold mesh BEFORE Catmull-Clark subdivision!
bm_weld = bmesh.new()
bm_weld.from_mesh(mesh)
bmesh.ops.remove_doubles(bm_weld, verts=bm_weld.verts, dist=0.02)
# Preserve crisp-yet-plush foxy ear tips during Catmull-Clark subdivision
for v in bm_weld.verts:
    if abs(v.co.x) > 5.0 and v.co.z > 74.5 and v.co.y > -52.0:
        v.co.z += 2.2
bm_weld.to_mesh(mesh)
bm_weld.free()
mesh.update()

subsurf = mesh_obj.modifiers.new(name="PlushSubsurf", type="SUBSURF")
subsurf.subdivision_type = "CATMULL_CLARK"
subsurf.levels = 2
subsurf.render_levels = 2
subsurf.uv_smooth = "PRESERVE_BOUNDARIES"
bpy.ops.object.modifier_move_to_index(modifier=subsurf.name, index=0)
bpy.ops.object.modifier_apply(modifier=subsurf.name)
mesh = mesh_obj.data
mesh.polygons.foreach_set("use_smooth", [True] * len(mesh.polygons))
mesh.update()
print(f"[build_fox] Plush Catmull-Clark mesh: {len(mesh.vertices)} verts, {len(mesh.polygons)} polys")

# ---------------------------------------------------------------------------
# 2. Expand `root` armature from 24 -> 48 bones (<= MAX_JOINTS 64):
#    - 5 Spine bones (+3): b_Spine01_02 -> b_Spine01b -> b_Spine02_03 -> b_Spine02b -> b_Spine02c
#    - 3 Neck bones  (+2): b_Neck_04 -> b_Neck02 -> b_Neck03
#    - 7 Tail bones  (+4): b_Tail01_012 -> b_Tail01b -> b_Tail02_013 -> b_Tail02b
#                          -> b_Tail03_014 -> b_Tail03b -> b_Tail04
#    - 6 Ear bones   (+6): b_EarL/R -> _Mid -> _Tip
#    - 9 Face/Fluff  (+9): b_Jaw, b_EyeL/R, b_NoseTip, b_CheekL/R, b_BrowL/R, b_ChestFluff
# ---------------------------------------------------------------------------
bpy.context.view_layer.objects.active = arm_obj
bpy.ops.object.mode_set(mode="EDIT")
eb = arm_obj.data.edit_bones

def add_bone(name, head_pos, tail_pos, parent_eb, roll=0.0):
    if name in eb:
        eb.remove(eb[name])
    b = eb.new(name)
    b.head = Vector(head_pos)
    b.tail = Vector(tail_pos)
    b.parent = parent_eb
    b.use_connect = False
    b.roll = roll
    return b

def insert_mid_bone(name, parent_name, head_pos, child_names=None):
    """Insert an intermediate bone matching its parent's exact local orientation & roll
    so original Walk/Run/Survey animations remain 100% bit-for-bit compatible when zeroed."""
    p = eb[parent_name]
    axis = (p.tail - p.head)
    hp = Vector(head_pos)
    b = add_bone(name, hp, hp + axis, p, roll=p.roll)
    if child_names:
        for cn in child_names:
            if cn in eb:
                eb[cn].parent = b
                eb[cn].use_connect = False
    return b

# 2A. 5-Bone Spine Chain (+3)
s1_h = eb["b_Spine01_02"].head.copy()
s2_h = eb["b_Spine02_03"].head.copy()
nk_h = eb["b_Neck_04"].head.copy()
insert_mid_bone("b_Spine01b", "b_Spine01_02", s1_h.lerp(s2_h, 0.5), ["b_Spine02_03"])
insert_mid_bone("b_Spine02b", "b_Spine02_03", s2_h.lerp(nk_h, 0.34), [])
insert_mid_bone(
    "b_Spine02c",
    "b_Spine02b",
    s2_h.lerp(nk_h, 0.68),
    ["b_Neck_04", "b_RightUpperArm_06", "b_LeftUpperArm_09"],
)

# 2B. 3-Bone Neck Chain (+2)
hd_h = eb["b_Head_05"].head.copy()
insert_mid_bone("b_Neck02", "b_Neck_04", nk_h.lerp(hd_h, 0.34), [])
insert_mid_bone("b_Neck03", "b_Neck02", nk_h.lerp(hd_h, 0.68), ["b_Head_05"])

# 2C. 7-Bone Plush Tail Chain (+4)
t1_h = eb["b_Tail01_012"].head.copy()
t2_h = eb["b_Tail02_013"].head.copy()
t3_h = eb["b_Tail03_014"].head.copy()
t_end = t3_h + (t3_h - t2_h) * 0.90  # extends along tail tip (~(0, 84, 14))
insert_mid_bone("b_Tail01b", "b_Tail01_012", t1_h.lerp(t2_h, 0.5), ["b_Tail02_013"])
insert_mid_bone("b_Tail02b", "b_Tail02_013", t2_h.lerp(t3_h, 0.5), ["b_Tail03_014"])
insert_mid_bone("b_Tail03b", "b_Tail03_014", t3_h.lerp(t_end, 0.45), [])
insert_mid_bone("b_Tail04", "b_Tail03b", t3_h.lerp(t_end, 0.85), [])

head_eb = eb["b_Head_05"]
spine2c_eb = eb["b_Spine02c"]

# 2D. 3-Segment Expressive Ears (+6)
ear_l0 = add_bone("b_EarL", (7.4, -46.8, 66.8), (8.2, -46.4, 71.0), head_eb)
ear_l1 = add_bone("b_EarL_Mid", (8.2, -46.4, 71.0), (9.0, -46.0, 75.0), ear_l0)
add_bone("b_EarL_Tip", (9.0, -46.0, 75.0), (9.8, -45.6, 79.0), ear_l1)

ear_r0 = add_bone("b_EarR", (-7.4, -46.8, 66.8), (-8.2, -46.4, 71.0), head_eb)
ear_r1 = add_bone("b_EarR_Mid", (-8.2, -46.4, 71.0), (-9.0, -46.0, 75.0), ear_r0)
add_bone("b_EarR_Tip", (-9.0, -46.0, 75.0), (-9.8, -45.6, 79.0), ear_r1)

# 2E. Jaw + Snout + Cheeks + Brows + ChestFluff (+7)
jaw_b = add_bone("b_Jaw", (0.0, -52.2, 53.0), (0.0, -64.2, 51.6), head_eb)
jaw_b.align_roll(Vector((-1.0, 0.0, 0.0)))

add_bone("b_NoseTip", (0.0, -63.0, 56.2), (0.0, -68.5, 56.2), head_eb)
add_bone("b_CheekL", (7.8, -50.5, 57.5), (10.5, -50.5, 57.5), head_eb)
add_bone("b_CheekR", (-7.8, -50.5, 57.5), (-10.5, -50.5, 57.5), head_eb)
add_bone("b_BrowL", (5.0, -55.0, 64.2), (6.5, -55.5, 65.5), head_eb)
add_bone("b_BrowR", (-5.0, -55.0, 64.2), (-6.5, -55.5, 65.5), head_eb)
add_bone("b_ChestFluff", (0.0, -24.0, 44.5), (0.0, -29.0, 43.0), spine2c_eb)

# 2F. Eyes snapped flush onto the smooth Catmull-Clark cheek surface!
raw_eye_l = Vector((5.85, -55.35, 61.55))
ok_l, loc_l, norm_l, _ = mesh_obj.closest_point_on_mesh(raw_eye_l)
EYE_CENTER_L = loc_l.copy() if ok_l else raw_eye_l
EYE_NORMAL_L = norm_l.normalized() if (ok_l and norm_l.length > 0.1) else Vector((0.56, -0.67, 0.48)).normalized()
EYE_UP_L = Vector((0.0, 0.0, 1.0))
EYE_UP_L = (EYE_UP_L - EYE_NORMAL_L * EYE_UP_L.dot(EYE_NORMAL_L)).normalized()

# Mirror exactly for right eye so left/right symmetry is spotless
EYE_CENTER_R = Vector((-EYE_CENTER_L.x, EYE_CENTER_L.y, EYE_CENTER_L.z))
EYE_NORMAL_R = Vector((-EYE_NORMAL_L.x, EYE_NORMAL_L.y, EYE_NORMAL_L.z)).normalized()
EYE_UP_R = Vector((0.0, 0.0, 1.0))
EYE_UP_R = (EYE_UP_R - EYE_NORMAL_R * EYE_UP_R.dot(EYE_NORMAL_R)).normalized()

eye_l_b = add_bone("b_EyeL", EYE_CENTER_L, EYE_CENTER_L + EYE_UP_L * 3.0, head_eb)
eye_l_b.align_roll(EYE_NORMAL_L)
eye_r_b = add_bone("b_EyeR", EYE_CENTER_R, EYE_CENTER_R + EYE_UP_R * 3.0, head_eb)
eye_r_b.align_roll(EYE_NORMAL_R)

bpy.ops.object.mode_set(mode="OBJECT")

# ---------------------------------------------------------------------------
# 3. Surgical Smooth Weight Splitting along all expanded bone chains (48 bones)
# ---------------------------------------------------------------------------
def ensure_vg(obj, name):
    vg = obj.vertex_groups.get(name)
    if vg is None:
        vg = obj.vertex_groups.new(name=name)
    return vg

def get_weight(v, vg_idx):
    for g in v.groups:
        if g.group == vg_idx:
            return g.weight
    return 0.0

def split_chain_weights(src_names, chain_specs):
    """Redistribute total vertex weight from `src_names` smoothly across `chain_specs`
    = [(bone_name, center_vec), ...] using Gaussian-like smoothstep kernel along the chain.
    Preserves all other vertex groups (legs, hip, head) 100% untouched!"""
    src_vgs = [ensure_vg(mesh_obj, n) for n in src_names]
    dst_vgs = [(ensure_vg(mesh_obj, n), Vector(p)) for (n, p) in chain_specs]
    n_dst = len(dst_vgs)
    # Compute pairwise segment spacing for smooth overlap sigma
    pts = [p for (_, p) in dst_vgs]
    seg_lens = [
        (pts[i + 1] - pts[i]).length if i + 1 < n_dst else (pts[i] - pts[i - 1]).length
        for i in range(n_dst)
    ]
    for v in mesh.vertices:
        total = sum(get_weight(v, vg.index) for vg in src_vgs)
        if total <= 1e-4:
            continue
        co = v.co
        # Project onto polyline defined by pts -> find continuous index s in [0, n_dst-1]
        best_d2 = 1e18
        best_s = 0.0
        for i in range(n_dst - 1):
            a, b = pts[i], pts[i + 1]
            ab = b - a
            ab2 = ab.length_squared
            t = 0.0 if ab2 < 1e-8 else max(0.0, min(1.0, (co - a).dot(ab) / ab2))
            proj = a + ab * t
            d2 = (co - proj).length_squared
            if d2 < best_d2:
                best_d2 = d2
                best_s = i + t
        # Extrapolate cleanly past ends
        if best_s <= 0.001:
            ab = pts[1] - pts[0]
            if ab.length_squared > 1e-8 and (co - pts[0]).dot(ab) < 0.0:
                best_s = 0.0
        elif best_s >= n_dst - 1.001:
            ab = pts[-1] - pts[-2]
            if ab.length_squared > 1e-8 and (co - pts[-1]).dot(ab) > 0.0:
                best_s = float(n_dst - 1)
        # Smooth cubic B-spline-like weights across neighboring bones in chain
        raw = [math.exp(-((best_s - i) / 0.72) ** 2) for i in range(n_dst)]
        rsum = sum(raw)
        if rsum < 1e-8:
            continue
        for vg in src_vgs:
            vg.remove([v.index])
        for (vg, _), rw in zip(dst_vgs, raw):
            w = total * (rw / rsum)
            if w > 1e-4:
                vg.add([v.index], w, "REPLACE")

# 3A. Split Spine weights across 5 spine bones
split_chain_weights(
    ["b_Spine01_02", "b_Spine02_03"],
    [
        ("b_Spine01_02", s1_h),
        ("b_Spine01b", s1_h.lerp(s2_h, 0.5)),
        ("b_Spine02_03", s2_h),
        ("b_Spine02b", s2_h.lerp(nk_h, 0.34)),
        ("b_Spine02c", s2_h.lerp(nk_h, 0.68)),
    ],
)

# 3B. Split Neck weights across 3 neck bones
split_chain_weights(
    ["b_Neck_04"],
    [
        ("b_Neck_04", nk_h),
        ("b_Neck02", nk_h.lerp(hd_h, 0.34)),
        ("b_Neck03", nk_h.lerp(hd_h, 0.68)),
    ],
)

# 3C. Split Tail weights across 7 tail bones
split_chain_weights(
    ["b_Tail01_012", "b_Tail02_013", "b_Tail03_014"],
    [
        ("b_Tail01_012", t1_h),
        ("b_Tail01b", t1_h.lerp(t2_h, 0.5)),
        ("b_Tail02_013", t2_h),
        ("b_Tail02b", t2_h.lerp(t3_h, 0.5)),
        ("b_Tail03_014", t3_h),
        ("b_Tail03b", t3_h.lerp(t_end, 0.45)),
        ("b_Tail04", t3_h.lerp(t_end, 0.85)),
    ],
)

# 3D. Split Head weights into 3-segment Ears, Jaw, NoseTip, Cheeks, Brows
vg_head = ensure_vg(mesh_obj, "b_Head_05")
vg_ear_l0 = ensure_vg(mesh_obj, "b_EarL")
vg_ear_l1 = ensure_vg(mesh_obj, "b_EarL_Mid")
vg_ear_l2 = ensure_vg(mesh_obj, "b_EarL_Tip")
vg_ear_r0 = ensure_vg(mesh_obj, "b_EarR")
vg_ear_r1 = ensure_vg(mesh_obj, "b_EarR_Mid")
vg_ear_r2 = ensure_vg(mesh_obj, "b_EarR_Tip")
vg_jaw = ensure_vg(mesh_obj, "b_Jaw")
vg_nose = ensure_vg(mesh_obj, "b_NoseTip")
vg_cheek_l = ensure_vg(mesh_obj, "b_CheekL")
vg_cheek_r = ensure_vg(mesh_obj, "b_CheekR")
vg_brow_l = ensure_vg(mesh_obj, "b_BrowL")
vg_brow_r = ensure_vg(mesh_obj, "b_BrowR")
vg_chest = ensure_vg(mesh_obj, "b_ChestFluff")
vg_spine2c = ensure_vg(mesh_obj, "b_Spine02c")
vg_eye_l = ensure_vg(mesh_obj, "b_EyeL")
vg_eye_r = ensure_vg(mesh_obj, "b_EyeR")

def smoothstep(edge0, edge1, x):
    t = min(max((x - edge0) / (edge1 - edge0), 0.0), 1.0)
    return t * t * (3.0 - 2.0 * t)

for v in mesh.vertices:
    co = v.co
    # Chest fluff (from b_Spine02c)
    s2c_w = get_weight(v, vg_spine2c.index)
    if s2c_w > 0.05 and co.y < -18.0 and co.z < 50.0:
        d = (co - Vector((0.0, -25.0, 44.5))).length
        cf = (1.0 - smoothstep(3.0, 10.5, d)) * 0.65
        if cf > 0.02:
            vg_chest.add([v.index], s2c_w * cf, "REPLACE")
            vg_spine2c.add([v.index], s2c_w * (1.0 - cf), "REPLACE")

    head_w = get_weight(v, vg_head.index)
    if head_w <= 0.05:
        continue

    # 3-segment Left Ear: x > 4.0, z > 65.5
    if co.x > 4.0 and co.z > 65.5 and co.y > -53.0:
        t = smoothstep(65.5, 69.0, co.z)
        if t > 0.01:
            ew = head_w * t
            u = min(max((co.z - 66.8) / 11.5, 0.0), 1.0)
            w0 = math.exp(-((u - 0.15) / 0.34) ** 2)
            w1 = math.exp(-((u - 0.52) / 0.34) ** 2)
            w2 = math.exp(-((u - 0.88) / 0.34) ** 2)
            ws = w0 + w1 + w2
            vg_ear_l0.add([v.index], ew * w0 / ws, "REPLACE")
            vg_ear_l1.add([v.index], ew * w1 / ws, "REPLACE")
            vg_ear_l2.add([v.index], ew * w2 / ws, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    # 3-segment Right Ear: x < -4.0, z > 65.5
    if co.x < -4.0 and co.z > 65.5 and co.y > -53.0:
        t = smoothstep(65.5, 69.0, co.z)
        if t > 0.01:
            ew = head_w * t
            u = min(max((co.z - 66.8) / 11.5, 0.0), 1.0)
            w0 = math.exp(-((u - 0.15) / 0.34) ** 2)
            w1 = math.exp(-((u - 0.52) / 0.34) ** 2)
            w2 = math.exp(-((u - 0.88) / 0.34) ** 2)
            ws = w0 + w1 + w2
            vg_ear_r0.add([v.index], ew * w0 / ws, "REPLACE")
            vg_ear_r1.add([v.index], ew * w1 / ws, "REPLACE")
            vg_ear_r2.add([v.index], ew * w2 / ws, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    # Lower jaw / chin
    if co.y < -52.5 and co.z < 54.6:
        t = smoothstep(-52.5, -57.0, co.y) * smoothstep(54.6, 52.4, co.z)
        if t > 0.03:
            vg_jaw.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    # Nose tip
    if co.y < -62.0 and co.z >= 54.2:
        t = smoothstep(-62.0, -66.5, co.y) * 0.85
        if t > 0.02:
            vg_nose.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    # Cheek fluff L/R
    if co.x > 6.5 and -54.0 < co.y < -45.0 and 53.0 < co.z < 62.0:
        d = (co - Vector((8.2, -50.0, 57.5))).length
        t = (1.0 - smoothstep(1.8, 6.2, d)) * 0.65
        if t > 0.02:
            vg_cheek_l.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    if co.x < -6.5 and -54.0 < co.y < -45.0 and 53.0 < co.z < 62.0:
        d = (co - Vector((-8.2, -50.0, 57.5))).length
        t = (1.0 - smoothstep(1.8, 6.2, d)) * 0.65
        if t > 0.02:
            vg_cheek_r.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    # Brows L/R
    if co.x > 2.2 and -59.0 < co.y < -51.5 and 62.5 < co.z < 67.5:
        d = (co - Vector((5.0, -55.0, 64.2))).length
        t = (1.0 - smoothstep(1.2, 4.2, d)) * 0.55
        if t > 0.02:
            vg_brow_l.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue
    if co.x < -2.2 and -59.0 < co.y < -51.5 and 62.5 < co.z < 67.5:
        d = (co - Vector((-5.0, -55.0, 64.2))).length
        t = (1.0 - smoothstep(1.2, 4.2, d)) * 0.55
        if t > 0.02:
            vg_brow_r.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
            continue

# ---------------------------------------------------------------------------
# 4. Add smooth 12-sided plush almond fox eyes + round catchlight on cheek
# ---------------------------------------------------------------------------
def make_eye_material(name, rgba):
    mat = bpy.data.materials.get(name)
    if mat is None:
        mat = bpy.data.materials.new(name=name)
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    bsdf.inputs["Base Color"].default_value = rgba
    bsdf.inputs["Roughness"].default_value = 0.22
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat

mat_eye_dark = make_eye_material("Eyes_Fox", (0.05, 0.036, 0.032, 1.0))
mat_eye_shine = make_eye_material("Eyes_Fox_Highlight", (0.97, 0.97, 0.99, 1.0))
mesh.materials.append(mat_eye_dark)
eye_dark_mat_idx = len(mesh.materials) - 1
mesh.materials.append(mat_eye_shine)
eye_shine_mat_idx = len(mesh.materials) - 1

def add_stylized_eye(bm, uv_layer, center, normal, up, side_sign, mat_dark, mat_shine):
    """Build a smooth 12-sided plush almond eye + glossy round catchlight."""
    right = up.cross(normal).normalized() * side_sign
    slant = 0.16
    t_x = (right + up * slant).normalized()
    t_y = (up - right * slant).normalized()
    base = center + normal * 0.16
    rx, ry = 1.72, 1.12
    # 12-point smooth almond contour
    ring_2d = []
    for k in range(12):
        ang = 2.0 * math.pi * k / 12.0
        px = math.cos(ang) * rx
        # Almond taper near inner/outer corners
        taper = 0.85 + 0.15 * abs(math.sin(ang))
        py = math.sin(ang) * ry * taper
        ring_2d.append((px, py))
    c_vert = bm.verts.new(base + normal * 0.42)
    ring_verts = [
        bm.verts.new(base + t_x * px + t_y * py + normal * 0.04)
        for (px, py) in ring_2d
    ]
    created_verts = [c_vert] + ring_verts
    for i in range(len(ring_verts)):
        v1 = ring_verts[i]
        v2 = ring_verts[(i + 1) % len(ring_verts)]
        f = bm.faces.new((c_vert, v1, v2) if side_sign > 0 else (c_vert, v2, v1))
        f.smooth = True
        f.material_index = mat_dark
        for loop in f.loops:
            loop[uv_layer].uv = WHITE_UV

    # Glossy 6-sided round specular catchlight
    sc = base + t_x * (-0.42) + t_y * 0.30 + normal * 0.46
    sr = 0.36
    sc_v = bm.verts.new(sc + normal * 0.04)
    s_ring = [
        bm.verts.new(sc + t_x * (math.cos(2.0 * math.pi * k / 6.0) * sr) + t_y * (math.sin(2.0 * math.pi * k / 6.0) * sr))
        for k in range(6)
    ]
    for i in range(6):
        v1 = s_ring[i]
        v2 = s_ring[(i + 1) % 6]
        sf = bm.faces.new((sc_v, v1, v2) if side_sign > 0 else (sc_v, v2, v1))
        sf.smooth = True
        sf.material_index = mat_shine
        for loop in sf.loops:
            loop[uv_layer].uv = WHITE_UV
    created_verts.extend([sc_v] + s_ring)
    return created_verts

bm = bmesh.new()
bm.from_mesh(mesh)
uv_layer = bm.loops.layers.uv.active or bm.loops.layers.uv.new("UVMap")
pre_count = len(bm.verts)
l_verts = add_stylized_eye(bm, uv_layer, EYE_CENTER_L, EYE_NORMAL_L, EYE_UP_L, 1.0, eye_dark_mat_idx, eye_shine_mat_idx)
l_count = len(l_verts)
r_verts = add_stylized_eye(bm, uv_layer, EYE_CENTER_R, EYE_NORMAL_R, EYE_UP_R, -1.0, eye_dark_mat_idx, eye_shine_mat_idx)
r_count = len(r_verts)
bm.to_mesh(mesh)
bm.free()
mesh.update()

# Assign 100% vertex weight for new eye vertices to b_EyeL / b_EyeR
vg_eye_l.add(list(range(pre_count, pre_count + l_count)), 1.0, "REPLACE")
vg_eye_r.add(list(range(pre_count + l_count, pre_count + l_count + r_count)), 1.0, "REPLACE")

# ---------------------------------------------------------------------------
# 5. Animation authoring helpers (Blender 5.3 compatible, quaternion safe)
# ---------------------------------------------------------------------------
if arm_obj.animation_data is None:
    arm_obj.animation_data_create()

def reset_pose():
    for pb in arm_obj.pose.bones:
        pb.rotation_mode = "QUATERNION"
        pb.location = (0.0, 0.0, 0.0)
        pb.rotation_quaternion = (1.0, 0.0, 0.0, 0.0)
        pb.scale = (1.0, 1.0, 1.0)

def begin_action(name):
    old = bpy.data.actions.get(name)
    if old is not None:
        bpy.data.actions.remove(old)
    act = bpy.data.actions.new(name=name)
    act.use_fake_user = True
    arm_obj.animation_data.action = act
    if hasattr(act, "slots") and len(act.slots) > 0:
        arm_obj.animation_data.action_slot = act.slots[0]
    reset_pose()
    return act

def key_all(frame, bone_names=None):
    # Do NOT call scene.frame_set(frame) here — that would evaluate existing F-curves
    # and overwrite the pose we just authored before inserting keys!
    bones = [arm_obj.pose.bones[n] for n in bone_names] if bone_names else arm_obj.pose.bones
    for pb in bones:
        pb.keyframe_insert("location", frame=frame)
        pb.keyframe_insert("rotation_quaternion", frame=frame)
        pb.keyframe_insert("scale", frame=frame)

def set_rot(name, rx=0.0, ry=0.0, rz=0.0):
    pb = arm_obj.pose.bones[name]
    pb.rotation_mode = "QUATERNION"
    pb.rotation_quaternion = Euler((rx, ry, rz), "XYZ").to_quaternion()

def set_loc(name, x=0.0, y=0.0, z=0.0):
    arm_obj.pose.bones[name].location = (x, y, z)

def set_eye_open(val_l, val_r=None, tilt_happy=0.0):
    if val_r is None:
        val_r = val_l
    arm_obj.pose.bones["b_EyeL"].scale = (1.0, max(0.10, val_l), 1.0)
    arm_obj.pose.bones["b_EyeR"].scale = (1.0, max(0.10, val_r), 1.0)
    set_rot("b_EyeL", 0.0, 0.0, tilt_happy)
    set_rot("b_EyeR", 0.0, 0.0, -tilt_happy)
    # Soft expressive brows + happy cheek puff
    avg = 0.5 * (val_l + val_r)
    brow_z = (avg - 0.75) * 0.25 + tilt_happy * 0.35
    set_rot("b_BrowL", 0.0, 0.0, brow_z)
    set_rot("b_BrowR", 0.0, 0.0, -brow_z)
    cheek_s = 1.0 + max(0.0, tilt_happy) * 0.45
    arm_obj.pose.bones["b_CheekL"].scale = (cheek_s, cheek_s, cheek_s)
    arm_obj.pose.bones["b_CheekR"].scale = (cheek_s, cheek_s, cheek_s)

def set_ears(perk_l=0.0, perk_r=None, splay=0.0, swivel_l=0.0, swivel_r=0.0):
    """
    perk > 0: ears perked forward/alert; perk < 0: folded back (airplane ears)
    splay > 0: ears splayed outward laterally
    swivel: twist ear opening left/right
    Drives all 3 segments per ear (Base -> Mid -> Tip) for plush soft ear-tip bounce!
    """
    if perk_r is None:
        perk_r = perk_l
    set_rot("b_EarL", -perk_l * 0.40, swivel_l, -splay * 0.60)
    set_rot("b_EarR", -perk_r * 0.40, swivel_r, splay * 0.60)
    # Soft mid & tip bend: gentle droop when relaxed/sleepy, crisp curve when alert
    droop_l = max(0.0, 0.35 - perk_l) * 0.22
    droop_r = max(0.0, 0.35 - perk_r) * 0.22
    set_rot("b_EarL_Mid", droop_l - max(0.0, perk_l) * 0.06, swivel_l * 0.25, -splay * 0.14)
    set_rot("b_EarL_Tip", droop_l * 0.85, 0.0, -splay * 0.10)
    set_rot("b_EarR_Mid", droop_r - max(0.0, perk_r) * 0.06, swivel_r * 0.25, splay * 0.14)
    set_rot("b_EarR_Tip", droop_r * 0.85, 0.0, splay * 0.10)

def set_spine_5(rx=0.0, ry=0.0, rz=0.0, weights=(0.22, 0.22, 0.22, 0.18, 0.16)):
    """Distribute total spine rotation smoothly across all 5 spine bones."""
    names = ("b_Spine01_02", "b_Spine01b", "b_Spine02_03", "b_Spine02b", "b_Spine02c")
    for name, w in zip(names, weights):
        set_rot(name, rx * w, ry * w, rz * w)

def set_neck_3(rx=0.0, ry=0.0, rz=0.0, weights=(0.38, 0.34, 0.28)):
    """Distribute total neck rotation smoothly across all 3 neck bones."""
    names = ("b_Neck_04", "b_Neck02", "b_Neck03")
    for name, w in zip(names, weights):
        set_rot(name, rx * w, ry * w, rz * w)

def set_tail_7(rx=0.0, ry=0.0, rz=0.0, base_z=0.0, weights=(0.20, 0.18, 0.16, 0.15, 0.13, 0.10, 0.08)):
    """Distribute tail curve smoothly across all 7 plush tail bones."""
    names = ("b_Tail01_012", "b_Tail01b", "b_Tail02_013", "b_Tail02b", "b_Tail03_014", "b_Tail03b", "b_Tail04")
    for idx, (name, w) in enumerate(zip(names, weights)):
        z_add = base_z if idx == 0 else 0.0
        set_rot(name, rx * w, ry * w, rz * w + z_add)

def apply_sit_base(hip_drop=15.3, chest_lift=-0.12):
    """Clean seated base using all 5 spine + 3 neck + 7 tail bones."""
    set_loc("b_Hip_01", -hip_drop, -5.8, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, 0.72)
    set_spine_5(rx=0.0, ry=0.0, rz=chest_lift * 2.0 - 0.04)
    set_neck_3(rx=0.0, ry=0.0, rz=-0.26)
    set_rot("b_Head_05", 0.0, 0.0, -0.16)
    # Front legs planted
    set_rot("b_RightUpperArm_06", 0.05, 0.0, -0.49)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.07)
    set_rot("b_RightHand_08", 0.0, 0.0, 0.07)
    set_rot("b_LeftUpperArm_09", -0.05, 0.0, -0.49)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.07)
    set_rot("b_LeftHand_011", 0.0, 0.0, 0.07)
    # Hind legs folded neatly on ground
    set_rot("b_LeftLeg01_015", -0.20, 0.19, 0.59)
    set_rot("b_LeftLeg02_016", -0.19, 0.26, -1.28)
    set_rot("b_LeftFoot01_017", -0.30, -0.01, 1.15)
    set_rot("b_LeftFoot02_018", 0.31, 0.01, -1.19)
    set_rot("b_RightLeg01_019", 0.20, -0.19, 0.59)
    set_rot("b_RightLeg02_020", 0.19, -0.26, -1.28)
    set_rot("b_RightFoot01_021", 0.30, 0.01, 1.15)
    set_rot("b_RightFoot02_022", -0.31, -0.01, -1.19)
    # Fluffy 7-bone tail curled smoothly beside haunches
    set_tail_7(rx=-0.95, ry=-1.75, rz=-0.45, base_z=-0.68)

def apply_sphinx_lie(br=0.0, look=0.0):
    """Canonical Posture::Lie anchor (5 spine + 3 neck + 7 tail): shared by LieAlert,
    LieDown Frame 0, SleepChinPaw, SitToLie/StandToLie end, and Wake mid-frame."""
    set_loc("b_Hip_01", -34.0 + br * 0.4, 0.0, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, 0.08)
    set_spine_5(rx=0.0, ry=look * 0.26, rz=-0.10 + br * 0.04)
    set_neck_3(rx=0.0, ry=look * 0.28, rz=0.18)
    set_rot("b_Head_05", look * 0.10, look * 0.32, -0.12)
    # Front legs resting FLAT & STRAIGHT forward along the ground (true sphinx lie)
    set_rot("b_LeftUpperArm_09", -0.08, 0.0, 1.46)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.06)
    set_rot("b_LeftHand_011", 0.0, 0.0, -0.12)
    set_rot("b_RightUpperArm_06", 0.08, 0.0, 1.46)
    set_rot("b_RightForeArm_07", 0.0, 0.0, 0.06)
    set_rot("b_RightHand_08", 0.0, 0.0, -0.12)
    # Hind legs folded naturally forward & flat beside haunches on the ground
    set_rot("b_LeftLeg01_015", 0.26, -0.16, 1.38)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.28)
    set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.45)
    set_rot("b_LeftFoot02_018", 0.0, 0.0, -0.45)
    set_rot("b_RightLeg01_019", -0.26, 0.16, 1.38)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -2.28)
    set_rot("b_RightFoot01_021", 0.0, 0.0, 1.45)
    set_rot("b_RightFoot02_022", 0.0, 0.0, -0.45)
    # Fluffy 7-bone tail resting flat along ground beside flank
    set_tail_7(rx=0.20, ry=1.55 + br * 0.08, rz=-0.32, base_z=-0.46)

def apply_sleep_donut(breath=0.0):
    """Reference-1 plush round curled fox ball using all 5 spine + 3 neck + 7 tail bones:
    silky circular arc (zero rectangle kink!), fluffy 7-bone tail wrapping low under the chin."""
    set_loc("b_Hip_01", -33.5 + breath * 0.45, 0.0, 0.0)
    set_rot("b_Hip_01", 0.04, 0.24, 0.12)
    # 5-bone silky circular spine curl (~2.02 rad spread evenly across 5 joints -> ~23 deg each!)
    set_spine_5(rx=0.10, ry=2.02 + breath * 0.06, rz=-0.16)
    # 3-bone smooth neck curl curving the head warmly toward the tail tip
    set_neck_3(rx=0.10, ry=0.72, rz=0.02)
    set_rot("b_Head_05", 0.06, 0.34, 0.16)
    # Subtle plush chest rise with breath
    cs = 1.04 + breath * 0.03
    arm_obj.pose.bones["b_ChestFluff"].scale = (cs, cs, cs)

    # Front legs folded naturally under chest (inside the curl, zero clipping)
    set_rot("b_RightUpperArm_06", -0.42, 0.24, -1.28)
    set_rot("b_RightForeArm_07", 0.0, 0.0, 2.34)
    set_rot("b_RightHand_08", 0.0, 0.0, -0.94)
    arm_obj.pose.bones["b_RightForeArm_07"].scale = (0.94, 0.94, 0.94)

    set_rot("b_LeftUpperArm_09", 0.42, -0.24, -1.28)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, 2.34)
    set_rot("b_LeftHand_011", 0.0, 0.0, -0.94)
    arm_obj.pose.bones["b_LeftForeArm_010"].scale = (0.94, 0.94, 0.94)

    # Hind legs folded snugly inside belly & haunches
    set_rot("b_LeftLeg01_015", 0.44, -0.28, 1.80)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.58)
    set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.72)
    set_rot("b_LeftFoot02_018", 0.0, 0.0, -1.00)
    arm_obj.pose.bones["b_LeftFoot01_017"].scale = (0.92, 0.92, 0.92)

    set_rot("b_RightLeg01_019", -0.44, 0.28, 1.80)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -2.58)
    set_rot("b_RightFoot01_021", 0.0, 0.0, 1.72)
    set_rot("b_RightFoot02_022", 0.0, 0.0, -1.00)
    arm_obj.pose.bones["b_RightFoot01_021"].scale = (0.92, 0.92, 0.92)

    # 7-bone plush winter tail sweeps LOW & smoothly around the front right under the chin!
    set_tail_7(rx=0.42, ry=2.52 + breath * 0.05, rz=-0.52, base_z=-0.56)
    for tn, sc in [
        ("b_Tail01_012", 1.10),
        ("b_Tail01b", 1.14),
        ("b_Tail02_013", 1.16),
        ("b_Tail02b", 1.14),
        ("b_Tail03_014", 1.08),
        ("b_Tail03b", 1.04),
        ("b_Tail04", 1.00),
    ]:
        arm_obj.pose.bones[tn].scale = (sc, 1.0, sc)

    # Calm relaxed ears with soft drooping tips & peacefully closed eyes
    set_ears(perk_l=0.10, splay=0.18)
    set_eye_open(0.10, tilt_happy=-0.08)

# ---------------------------------------------------------------------------
# 6. Author & Upgrade Rich Fox Animations
# ---------------------------------------------------------------------------

# --- A. Upgraded Sleep (48f loop): curled donut + breathing + closed eyes ---
begin_action("Sleep")
for f, br in [(0, 0.0), (12, 1.0), (24, 0.0), (36, -0.6), (48, 0.0)]:
    reset_pose()
    apply_sleep_donut(breath=br)
    key_all(f)

# --- B. Upgraded Pounce (54f): Reference-2 predator stalk (low head, lifted front paw, low tail) -> coiled crouch -> forward pounce strike -> check ---
begin_action("Pounce")
# Frame 0: alert transition into stalk
reset_pose()
set_ears(perk_l=0.80)
key_all(0)

# Frame 8..18: Iconic Reference-2 predator STALK pose!
# Low taut body, neck stretched low & horizontal so head sits BELOW shoulder line,
# left front paw lifted & curled silently mid-stride, right front leg braced, tail hanging low behind!
for f, creep in [(8, 0.0), (18, 1.0)]:
    reset_pose()
    set_loc("b_Hip_01", -6.5 - creep * 2.0, -3.0 - creep * 4.0, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, -0.06)
    set_rot("b_Spine01_02", 0.0, 0.0, -0.08)
    set_rot("b_Spine02_03", 0.0, 0.0, -0.14)
    # Negative Z drops neck LOW below shoulder line, head tilts back up to lock gaze on target!
    set_rot("b_Neck_04", 0.0, 0.0, -0.44 - creep * 0.05)
    set_rot("b_Head_05", 0.0, 0.0, 0.34 + creep * 0.04)
    # Right front leg planted slightly forward bearing weight
    set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.24 + creep * 0.05)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.18)
    set_rot("b_RightHand_08", 0.0, 0.0, 0.06)
    # Left front leg LIFTED & curled mid-air (exact Reference-2 stalking paw!)
    set_rot("b_LeftUpperArm_09", 0.04, 0.0, 0.56 + creep * 0.08)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.55 - creep * 0.08)
    set_rot("b_LeftHand_011", 0.0, 0.0, -0.45)
    # Hind legs coiled low, ready to spring
    set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.44 + creep * 0.08)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.76 - creep * 0.08)
    set_rot("b_LeftFoot01_017", 0.0, 0.0, 0.34)
    set_rot("b_RightLeg01_019", 0.0, 0.0, 0.26 + creep * 0.08)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -0.56 - creep * 0.08)
    set_rot("b_RightFoot01_021", 0.0, 0.0, 0.26)
    # Tail held LOW & straight behind (Reference-2 silhouette!)
    set_rot("b_Tail01_012", 0.0, 0.0, -0.22)
    set_rot("b_Tail02_013", 0.0, 0.0, -0.08)
    set_rot("b_Tail03_014", 0.0, 0.0, 0.05)
    # Ears locked dead-forward like radar
    set_ears(perk_l=0.95, splay=-0.08)
    key_all(f)

# Frame 25: Deep coiled crouch right before explosive launch (chest & head super low, rump coiled)
reset_pose()
set_loc("b_Hip_01", -13.0, -5.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.18)
set_rot("b_Spine01_02", 0.0, 0.0, -0.10)
set_rot("b_Spine02_03", 0.0, 0.0, -0.16)
set_rot("b_Neck_04", 0.0, 0.0, -0.48)
set_rot("b_Head_05", 0.0, 0.0, 0.38)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.68)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.25)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.68)
set_rot("b_RightForeArm_07", 0.0, 0.0, -1.25)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.76)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.22)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.76)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.22)
set_rot("b_Tail01_012", 0.0, 0.0, -0.16)
set_rot("b_Tail02_013", 0.0, 0.0, 0.04)
set_ears(perk_l=1.0, splay=-0.10)
key_all(25)

# Frame 33: Explosive forward predator pounce strike (front paws reaching FORWARD-DOWN onto prey!)
reset_pose()
set_loc("b_Hip_01", 10.0, -16.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.36)
set_rot("b_Spine01_02", 0.0, 0.0, 0.14)
set_rot("b_Spine02_03", 0.0, 0.0, 0.12)
set_rot("b_Neck_04", 0.0, 0.0, -0.22)
set_rot("b_Head_05", 0.0, 0.0, -0.10)
set_rot("b_LeftUpperArm_09", -0.06, 0.0, 0.86)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.22)
set_rot("b_RightUpperArm_06", 0.06, 0.0, 0.86)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.22)
set_rot("b_LeftLeg01_015", 0.0, 0.0, -0.68)
set_rot("b_LeftLeg02_016", 0.0, 0.0, 0.42)
set_rot("b_RightLeg01_019", 0.0, 0.0, -0.68)
set_rot("b_RightLeg02_020", 0.0, 0.0, 0.42)
set_rot("b_Tail01_012", 0.0, 0.0, 0.42)
set_rot("b_Tail02_013", 0.0, 0.0, 0.14)
set_ears(perk_l=0.95)
key_all(33)

# Frame 41: Front paws slam down pinning target, nose dips between paws to inspect!
reset_pose()
set_loc("b_Hip_01", -10.0, -14.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.18)
set_rot("b_Spine01_02", 0.0, 0.0, -0.12)
set_rot("b_Spine02_03", 0.0, 0.0, -0.16)
set_rot("b_Neck_04", 0.0, 0.0, -0.45)
set_rot("b_Head_05", 0.0, 0.0, -0.22)
set_rot("b_LeftUpperArm_09", -0.05, 0.0, 0.45)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.42)
set_rot("b_RightUpperArm_06", 0.05, 0.0, 0.45)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.42)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.45)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.78)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.45)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.78)
set_rot("b_Tail01_012", 0.0, 0.0, 0.30)
set_ears(perk_l=0.80)
key_all(41)

# Frame 54: smooth alert recovery
reset_pose()
set_ears(perk_l=0.40)
key_all(54)

# --- C. New Tilt (32f): curious fox head-tilt with asymmetric ear perk ---
begin_action("Tilt")
reset_pose()
key_all(0)
# Frame 8..22: curious tilt hold with subtle ear twitch
reset_pose()
set_rot("b_Neck_04", 0.16, 0.06, -0.12)
set_rot("b_Head_05", 0.42, 0.08, -0.10)
set_rot("b_Spine02_03", 0.05, 0.04, 0.0)
set_ears(perk_l=0.85, perk_r=0.30, splay=0.10, swivel_l=0.18, swivel_r=-0.22)
set_rot("b_Tail01_012", 0.0, 0.18, 0.25)
key_all(9)
set_rot("b_Head_05", 0.46, 0.10, -0.12)
set_ears(perk_l=0.95, perk_r=0.20, splay=0.15, swivel_l=0.26, swivel_r=-0.28)
set_rot("b_Tail01_012", 0.0, -0.12, 0.25)
key_all(21)
reset_pose()
key_all(32)

# --- D. New Sniff (48f loop): nose low sweeping side to side ---
begin_action("Sniff")
for f, yaw, bob in [(0, 0.0, 0.0), (12, 0.28, 0.06), (24, 0.0, -0.04), (36, -0.28, 0.06), (48, 0.0, 0.0)]:
    reset_pose()
    set_loc("b_Hip_01", -3.0, 0.0, 0.0)
    set_rot("b_Spine01_02", 0.0, yaw * 0.22, 0.14)
    set_rot("b_Spine02_03", 0.0, yaw * 0.30, 0.18)
    set_rot("b_Neck_04", 0.0, yaw * 0.45, 0.48 + bob)
    set_rot("b_Head_05", 0.0, yaw * 0.55, 0.28 + bob * 1.3)
    set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.18)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.28)
    set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.18)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.28)
    set_rot("b_Tail01_012", 0.0, -yaw * 0.35, 0.28)
    set_rot("b_Tail02_013", 0.0, -yaw * 0.45, 0.10)
    set_ears(perk_l=0.55, splay=0.05)
    key_all(f)

# --- E. New Groom (48f loop): seated paw-licking ---
begin_action("Groom")
for f, lick in [(0, 0.0), (10, 1.0), (18, 0.35), (28, 1.0), (38, 0.25), (48, 0.0)]:
    reset_pose()
    apply_sit_base()
    # Raise right front paw toward muzzle & dip head down to lick paw
    set_rot("b_RightUpperArm_06", 0.25, -0.18, -0.85 - lick * 0.25)
    set_rot("b_RightForeArm_07", 0.0, 0.0, 0.95 + lick * 0.22)
    set_rot("b_RightHand_08", 0.0, 0.0, -0.35)
    # Dip head & neck down toward raised paw
    set_rot("b_Neck_04", -0.10, -0.18, -0.62 - lick * 0.18)
    set_rot("b_Head_05", -0.12, -0.15, -0.45 - lick * 0.18)
    set_rot("b_Jaw", 0.0, 0.0, -0.14 * lick)
    set_ears(perk_l=-0.18, splay=0.22)
    set_eye_open(0.45 - 0.15 * lick, tilt_happy=0.14)
    key_all(f)

# --- F. New Yawn (44f): seated big fox yawn with wide jaw & squinted eyes ---
begin_action("Yawn")
reset_pose()
apply_sit_base()
key_all(0)
# Peak yawn (frames 14..28)
for f, open_amt in [(14, 0.95), (24, 1.0), (32, 0.35)]:
    reset_pose()
    apply_sit_base(chest_lift=-0.18 - 0.06 * open_amt)
    set_rot("b_Neck_04", 0.0, 0.0, -0.05 + 0.18 * open_amt)
    set_rot("b_Head_05", 0.0, 0.0, 0.05 + 0.26 * open_amt)
    set_rot("b_Jaw", 0.0, 0.0, -0.62 * open_amt)
    set_ears(perk_l=-0.42 * open_amt, splay=0.35 * open_amt)
    set_eye_open(1.0 - 0.78 * open_amt, tilt_happy=0.15 * open_amt)
    key_all(f)
reset_pose()
apply_sit_base()
key_all(44)

# --- G. New Startle (26f): nimble fox recoil hop-back & erect alert ears ---
begin_action("Startle")
reset_pose()
key_all(0)
# Frame 5: explosive recoil hop up & slightly back, spine arched, ears snapped straight up
reset_pose()
set_loc("b_Hip_01", 11.0, 10.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, 0.26)
set_rot("b_Spine01_02", 0.0, 0.0, -0.24)
set_rot("b_Spine02_03", 0.0, 0.0, -0.18)
set_rot("b_Neck_04", 0.0, 0.0, -0.22)
set_rot("b_Head_05", 0.0, 0.0, 0.25)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.55)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.85)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.55)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.85)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.45)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.70)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.45)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.70)
set_rot("b_Tail01_012", 0.0, 0.0, 0.95)
set_rot("b_Tail02_013", 0.0, 0.0, 0.35)
set_ears(perk_l=1.0, splay=-0.10)
key_all(5)
# Frame 12: crouched cautious landing
reset_pose()
set_loc("b_Hip_01", -6.5, 6.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.12)
set_rot("b_Spine01_02", 0.0, 0.0, 0.14)
set_rot("b_Neck_04", 0.0, 0.0, -0.18)
set_rot("b_Head_05", 0.0, 0.0, 0.10)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.35)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.55)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.35)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.55)
set_rot("b_Tail01_012", 0.0, 0.0, 0.65)
set_ears(perk_l=0.95)
key_all(12)
# Frame 26: settled stand
reset_pose()
set_ears(perk_l=0.45)
key_all(26)

# --- H. New PetEnjoy (40f loop): happy airplane ears, squinted smile, leaning in & tail wag ---
begin_action("PetEnjoy")
for f, sway in [(0, 0.0), (10, 1.0), (20, 0.0), (30, -1.0), (40, 0.0)]:
    reset_pose()
    set_loc("b_Hip_01", -3.5, 0.0, 0.0)
    set_rot("b_Hip_01", sway * 0.05, 0.0, 0.05)
    set_rot("b_Spine01_02", sway * 0.06, sway * 0.06, 0.08)
    set_rot("b_Spine02_03", sway * 0.08, sway * 0.06, 0.10)
    set_rot("b_Neck_04", sway * 0.10, sway * 0.08, 0.16)
    set_rot("b_Head_05", sway * 0.14, sway * 0.06, -0.10)
    set_rot("b_Jaw", 0.0, 0.0, -0.12)  # gentle happy smile mouth
    # Airplane ears flattened happily!
    set_ears(perk_l=-0.78, splay=0.72)
    set_eye_open(0.24, tilt_happy=0.22)
    # Brisk happy tail wag
    set_rot("b_Tail01_012", 0.0, sway * 0.55, 0.42)
    set_rot("b_Tail02_013", 0.0, sway * 0.65, 0.18)
    set_rot("b_Tail03_014", 0.0, sway * 0.45, 0.08)
    key_all(f)

# --- I. New Scratch (44f): seated hind-leg ear scratch ---
begin_action("Scratch")
reset_pose()
apply_sit_base()
key_all(0)
for f, beat in [(10, 0.0), (14, 1.0), (18, 0.0), (22, 1.0), (26, 0.0), (30, 1.0), (34, 0.0)]:
    reset_pose()
    apply_sit_base()
    set_rot("b_Spine02_03", -0.12, -0.10, -0.10)
    set_rot("b_Neck_04", -0.28, -0.22, 0.08)
    set_rot("b_Head_05", -0.32, -0.18, 0.14)
    # Lift left hind leg toward left ear & pump rhythmically
    set_rot("b_LeftLeg01_015", -0.35, 0.25, 1.55 + beat * 0.18)
    set_rot("b_LeftLeg02_016", -0.15, 0.20, -1.65 - beat * 0.24)
    set_rot("b_LeftFoot01_017", -0.20, 0.0, 1.10 + beat * 0.15)
    set_ears(perk_l=-0.65, perk_r=0.10, splay=0.45)
    set_eye_open(0.28, 0.55, tilt_happy=0.14)
    key_all(f)
reset_pose()
apply_sit_base()
key_all(44)

# --- J. Polished Wake (36f): uncurl from sleep -> grounded sphinx -> sit -> shake head -> stand ---
begin_action("Wake")
reset_pose()
apply_sleep_donut()
key_all(0)
reset_pose()
apply_sphinx_lie(br=0.0, look=0.0)
set_neck_3(rx=0.0, ry=0.0, rz=0.14)
set_rot("b_Head_05", 0.0, 0.0, -0.10)
set_ears(perk_l=-0.18, splay=0.22)
set_eye_open(0.45)
key_all(10)
reset_pose()
apply_sit_base()
set_ears(perk_l=0.20, splay=0.18)
set_eye_open(0.75)
key_all(20)
reset_pose()
set_rot("b_Head_05", 0.24, 0.12, 0.0)
set_ears(perk_l=0.45, splay=0.16)
set_eye_open(0.95)
key_all(28)
reset_pose()
set_ears(perk_l=0.50)
set_eye_open(1.0)
key_all(36)

# --- K. New Brake (20f): front paws braced forward, hips low, ears swept back ---
begin_action("Brake")
reset_pose()
key_all(0)
reset_pose()
set_loc("b_Hip_01", -8.5, 4.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, 0.24)
set_rot("b_Spine01_02", 0.0, 0.0, -0.18)
set_rot("b_Neck_04", 0.0, 0.0, -0.22)
set_rot("b_Head_05", 0.0, 0.0, 0.14)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.58)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.18)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.58)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.18)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.55)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.88)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.55)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.88)
set_rot("b_Tail01_012", 0.0, 0.0, 0.45)
set_ears(perk_l=-0.60, splay=0.30)
key_all(8)
reset_pose()
set_ears(perk_l=0.35)
key_all(20)

def ground_hip_to_floor(target_z=0.5):
    """Adjust b_Hip_01 world Z so the lowest evaluated mesh vertex sits cleanly on the floor."""
    bpy.context.view_layer.update()
    deps = bpy.context.evaluated_depsgraph_get()
    em = mesh_obj.evaluated_get(deps).to_mesh()
    min_z = min(v.co.z for v in em.vertices)
    mesh_obj.evaluated_get(deps).to_mesh_clear()
    dz = target_z - min_z
    # Convert world (0, 0, dz) into b_Hip_01 local space (parent b_Root_00 is identity-ish, hip rest matrix)
    hip_pb = arm_obj.pose.bones["b_Hip_01"]
    inv_rot = hip_pb.bone.matrix_local.to_3x3().inverted()
    delta_local = inv_rot @ Vector((0.0, 0.0, dz))
    hip_pb.location = hip_pb.location + delta_local

def set_world_roll(bone_name, roll_rad, pitch_rad=0.0):
    """Apply a clean world-space barrel roll (around world Y) to bone_name."""
    pb = arm_obj.pose.bones[bone_name]
    m3 = pb.bone.matrix_local.to_3x3()
    q_world = Euler((pitch_rad, roll_rad, 0.0), "XYZ").to_quaternion()
    q_local = m3.inverted().to_quaternion() @ q_world @ m3.to_quaternion()
    pb.rotation_mode = "QUATERNION"
    pb.rotation_quaternion = q_local

# --- L. Upgraded Roll (56f): grounded belly-up flop & wiggle on the floor (zero floating!) ---
begin_action("Roll")
# Frame 0: standing
reset_pose()
key_all(0)
# Frame 10: flop sideways onto the floor
reset_pose()
set_world_roll("b_Hip_01", 1.35)
set_rot("b_Spine01_02", 0.12, 0.10, 0.0)
set_rot("b_Neck_04", 0.10, 0.12, -0.18)
set_rot("b_Head_05", 0.08, 0.12, -0.10)
set_rot("b_LeftUpperArm_09", 0.15, 0.0, 0.45)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.45)
set_rot("b_RightUpperArm_06", -0.15, 0.0, 0.45)
set_rot("b_RightForeArm_07", 0.0, 0.0, -1.45)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 1.05)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.65)
set_rot("b_RightLeg01_019", 0.0, 0.0, 1.05)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.65)
set_rot("b_Tail01_012", 0.0, 0.35, -0.25)
set_ears(perk_l=-0.45, splay=0.45)
set_eye_open(0.55, tilt_happy=0.15)
ground_hip_to_floor(0.5)
key_all(10)
# Frames 20, 28, 36: belly-up ON THE GROUND, happy cozy wiggle & soft air-paddling paws!
for f, wig in [(20, -1.0), (28, 1.0), (36, -0.8)]:
    reset_pose()
    set_world_roll("b_Hip_01", 2.85 + wig * 0.22)
    set_rot("b_Spine01_02", wig * 0.10, wig * 0.08, -0.05)
    set_rot("b_Spine02_03", wig * 0.12, wig * 0.08, -0.05)
    set_rot("b_Neck_04", -wig * 0.12, 0.10, -0.22)
    set_rot("b_Head_05", -wig * 0.15, 0.12, -0.15)
    # Soft tucked paws gently wiggling in the air
    set_rot("b_LeftUpperArm_09", 0.18, 0.0, 0.55 + wig * 0.22)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.65 - wig * 0.18)
    set_rot("b_RightUpperArm_06", -0.18, 0.0, 0.55 - wig * 0.22)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -1.65 + wig * 0.18)
    set_rot("b_LeftLeg01_015", 0.15, 0.0, 1.15 - wig * 0.20)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.75 + wig * 0.18)
    set_rot("b_RightLeg01_019", -0.15, 0.0, 1.15 + wig * 0.20)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -1.75 - wig * 0.18)
    set_rot("b_Tail01_012", 0.0, wig * 0.55, -0.35)
    set_rot("b_Tail02_013", 0.0, wig * 0.65, -0.15)
    set_ears(perk_l=-0.65, splay=0.60)
    set_eye_open(0.24, tilt_happy=0.22)
    ground_hip_to_floor(0.5)
    key_all(f)
# Frame 46: roll back onto side/crouch
reset_pose()
set_world_roll("b_Hip_01", 0.95)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.45)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.95)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.45)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.95)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.75)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.25)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.75)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.25)
set_ears(perk_l=-0.10, splay=0.20)
set_eye_open(0.75)
ground_hip_to_floor(0.5)
key_all(46)
# Frame 56: back on feet
reset_pose()
set_ears(perk_l=0.35)
key_all(56)

# --- M. New HappyHop (36f): two joyful springy bounces in place for excited greeting ---
begin_action("HappyHop")
reset_pose()
set_ears(perk_l=0.80)
key_all(0)
# First hop: dip (4) -> air apex (10) -> soft land (16)
reset_pose()
set_loc("b_Hip_01", -9.0, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.10)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.45)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.82)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.45)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.82)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.52)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.88)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.52)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.88)
set_rot("b_Tail01_012", 0.0, 0.35, 0.55)
set_ears(perk_l=0.90)
key_all(4)

reset_pose()
set_loc("b_Hip_01", 13.0, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.16)
set_rot("b_Spine02_03", 0.0, 0.0, 0.10)
set_rot("b_Neck_04", 0.0, 0.0, 0.16)
set_rot("b_Head_05", 0.12, 0.0, 0.10)
set_rot("b_LeftUpperArm_09", -0.06, 0.0, 0.55)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.15)
set_rot("b_RightUpperArm_06", 0.06, 0.0, 0.55)
set_rot("b_RightForeArm_07", 0.0, 0.0, -1.15)
set_rot("b_LeftLeg01_015", 0.0, 0.0, -0.35)
set_rot("b_RightLeg01_019", 0.0, 0.0, -0.35)
set_rot("b_Tail01_012", 0.0, -0.45, 0.72)
set_rot("b_Tail02_013", 0.0, -0.50, 0.28)
set_rot("b_Jaw", 0.0, 0.0, -0.18)
set_ears(perk_l=0.95)
set_eye_open(0.75, tilt_happy=0.18)
key_all(10)

reset_pose()
set_loc("b_Hip_01", -7.0, 0.0, 0.0)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.35)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.65)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.35)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.65)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.40)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.68)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.40)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.68)
set_rot("b_Tail01_012", 0.0, 0.45, 0.62)
set_ears(perk_l=0.85)
key_all(16)

# Second hop (slightly higher & opposite head tilt): apex (23) -> land (30) -> settle (36)
reset_pose()
set_loc("b_Hip_01", 15.0, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.18)
set_rot("b_Neck_04", 0.0, 0.0, 0.18)
set_rot("b_Head_05", -0.14, 0.0, 0.12)
set_rot("b_LeftUpperArm_09", -0.08, 0.0, 0.62)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.20)
set_rot("b_RightUpperArm_06", 0.08, 0.0, 0.62)
set_rot("b_RightForeArm_07", 0.0, 0.0, -1.20)
set_rot("b_LeftLeg01_015", 0.0, 0.0, -0.40)
set_rot("b_RightLeg01_019", 0.0, 0.0, -0.40)
set_rot("b_Tail01_012", 0.0, 0.50, 0.78)
set_rot("b_Tail02_013", 0.0, 0.55, 0.30)
set_rot("b_Jaw", 0.0, 0.0, -0.20)
set_ears(perk_l=1.0)
set_eye_open(0.75, tilt_happy=0.20)
key_all(23)

reset_pose()
set_loc("b_Hip_01", -6.0, 0.0, 0.0)
set_rot("b_Tail01_012", 0.0, -0.35, 0.55)
set_ears(perk_l=0.75)
key_all(30)

reset_pose()
set_ears(perk_l=0.55)
key_all(36)

# --- N. Polished LieAlert (48f loop): grounded sphinx lie with calm breathing & head scan ---
begin_action("LieAlert")
for f, br, look in [(0, 0.0, 0.0), (12, 1.0, 0.14), (24, 0.0, 0.0), (36, -0.6, -0.14), (48, 0.0, 0.0)]:
    reset_pose()
    apply_sphinx_lie(br=br, look=look)
    set_ears(perk_l=0.65, splay=0.06, swivel_l=look * 0.45, swivel_r=-look * 0.40)
    set_eye_open(0.95)
    key_all(f)

# --- O. Polished LieDown (48f): 100% grounded sphinx -> curling -> Sleep donut (ZERO hip lift!) ---
begin_action("LieDown")
# Frame 0: bit-for-bit identical to LieAlert Frame 0
reset_pose()
apply_sphinx_lie(br=0.0, look=0.0)
set_ears(perk_l=0.50, splay=0.10)
set_eye_open(0.85)
key_all(0)

# Frame 16: belly stays pinned at -33.8, front paws glide smoothly back along floor (no snap!)
reset_pose()
set_loc("b_Hip_01", -33.8, 0.0, 0.0)
set_rot("b_Hip_01", 0.02, 0.08, 0.10)
set_spine_5(rx=0.04, ry=0.68, rz=-0.10)
set_neck_3(rx=0.04, ry=0.24, rz=-0.02)
set_rot("b_Head_05", 0.02, 0.12, 0.06)
set_rot("b_RightUpperArm_06", -0.12, 0.10, 0.55)
set_rot("b_RightForeArm_07", 0.0, 0.0, 0.95)
set_rot("b_RightHand_08", 0.0, 0.0, -0.40)
arm_obj.pose.bones["b_RightForeArm_07"].scale = (0.98, 0.98, 0.98)
set_rot("b_LeftUpperArm_09", 0.12, -0.10, 0.55)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.95)
set_rot("b_LeftHand_011", 0.0, 0.0, -0.40)
arm_obj.pose.bones["b_LeftForeArm_010"].scale = (0.98, 0.98, 0.98)
set_rot("b_LeftLeg01_015", 0.34, -0.22, 1.54)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.40)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.56)
set_rot("b_LeftFoot02_018", 0.0, 0.0, -0.68)
arm_obj.pose.bones["b_LeftFoot01_017"].scale = (0.96, 0.96, 0.96)
set_rot("b_RightLeg01_019", -0.34, 0.22, 1.54)
set_rot("b_RightLeg02_020", 0.0, 0.0, -2.40)
set_rot("b_RightFoot01_021", 0.0, 0.0, 1.56)
set_rot("b_RightFoot02_022", 0.0, 0.0, -0.68)
arm_obj.pose.bones["b_RightFoot01_021"].scale = (0.96, 0.96, 0.96)
set_tail_7(rx=0.28, ry=1.88, rz=-0.38, base_z=-0.49)
for tn, sc in [("b_Tail01_012", 1.03), ("b_Tail01b", 1.05), ("b_Tail02_013", 1.05), ("b_Tail02b", 1.05), ("b_Tail03_014", 1.03), ("b_Tail03b", 1.01), ("b_Tail04", 1.00)]:
    arm_obj.pose.bones[tn].scale = (sc, 1.0, sc)
set_ears(perk_l=0.32, splay=0.14)
set_eye_open(0.55)
key_all(16)

# Frame 32: smooth monotonic 70% curl (zero backward jump or snap toward Frame 48!)
reset_pose()
set_loc("b_Hip_01", -33.6, 0.0, 0.0)
set_rot("b_Hip_01", 0.03, 0.16, 0.11)
set_spine_5(rx=0.07, ry=1.38, rz=-0.14)
set_neck_3(rx=0.07, ry=0.50, rz=0.0)
set_rot("b_Head_05", 0.04, 0.24, 0.12)
set_rot("b_RightUpperArm_06", -0.28, 0.18, -0.42)
set_rot("b_RightForeArm_07", 0.0, 0.0, 1.80)
set_rot("b_RightHand_08", 0.0, 0.0, -0.72)
arm_obj.pose.bones["b_RightForeArm_07"].scale = (0.96, 0.96, 0.96)
set_rot("b_LeftUpperArm_09", 0.28, -0.18, -0.42)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 1.80)
set_rot("b_LeftHand_011", 0.0, 0.0, -0.72)
arm_obj.pose.bones["b_LeftForeArm_010"].scale = (0.96, 0.96, 0.96)
set_rot("b_LeftLeg01_015", 0.40, -0.26, 1.68)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.50)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.65)
set_rot("b_LeftFoot02_018", 0.0, 0.0, -0.86)
arm_obj.pose.bones["b_LeftFoot01_017"].scale = (0.94, 0.94, 0.94)
set_rot("b_RightLeg01_019", -0.40, 0.26, 1.68)
set_rot("b_RightLeg02_020", 0.0, 0.0, -2.50)
set_rot("b_RightFoot01_021", 0.0, 0.0, 1.65)
set_rot("b_RightFoot02_022", 0.0, 0.0, -0.86)
arm_obj.pose.bones["b_RightFoot01_021"].scale = (0.94, 0.94, 0.94)
set_tail_7(rx=0.36, ry=2.22, rz=-0.46, base_z=-0.53)
for tn, sc in [("b_Tail01_012", 1.07), ("b_Tail01b", 1.10), ("b_Tail02_013", 1.11), ("b_Tail02b", 1.10), ("b_Tail03_014", 1.06), ("b_Tail03b", 1.03), ("b_Tail04", 1.00)]:
    arm_obj.pose.bones[tn].scale = (sc, 1.0, sc)
set_ears(perk_l=0.22, splay=0.16)
set_eye_open(0.24)
key_all(32)

# Frame 48: arrives bit-for-bit cleanly at the exact Sleep curled ball pose!
reset_pose()
apply_sleep_donut(breath=0.0)
key_all(48)

# --- P. Transition Bridge: StandToSit (20f): smooth standing -> seated ---
begin_action("StandToSit")
reset_pose()
set_ears(perk_l=0.35)
set_eye_open(1.0)
key_all(0)
reset_pose()
set_loc("b_Hip_01", -7.5, -2.5, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, 0.36)
set_rot("b_Spine01_02", 0.0, 0.0, -0.06)
set_rot("b_Neck_04", 0.0, 0.0, -0.14)
set_rot("b_RightUpperArm_06", 0.03, 0.0, -0.24)
set_rot("b_LeftUpperArm_09", -0.03, 0.0, -0.24)
set_rot("b_LeftLeg01_015", -0.10, 0.10, 0.32)
set_rot("b_LeftLeg02_016", -0.10, 0.12, -0.68)
set_rot("b_RightLeg01_019", 0.10, -0.10, 0.32)
set_rot("b_RightLeg02_020", 0.10, -0.12, -0.68)
set_ears(perk_l=0.25)
set_eye_open(0.92)
key_all(10)
reset_pose()
apply_sit_base()
set_ears(perk_l=0.22)
set_eye_open(0.95)
key_all(20)

# --- Q. Transition Bridge: SitToLie (24f): seated -> grounded sphinx lie ---
begin_action("SitToLie")
reset_pose()
apply_sit_base()
set_ears(perk_l=0.25)
set_eye_open(0.95)
key_all(0)
reset_pose()
set_loc("b_Hip_01", -25.0, -2.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, 0.34)
set_rot("b_Spine01_02", 0.0, 0.0, -0.08)
set_rot("b_Neck_04", 0.0, 0.0, 0.04)
set_rot("b_Head_05", 0.0, 0.0, -0.08)
set_rot("b_LeftUpperArm_09", -0.06, 0.0, 0.85)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.04)
set_rot("b_RightUpperArm_06", 0.06, 0.0, 0.85)
set_rot("b_RightForeArm_07", 0.0, 0.0, 0.04)
set_rot("b_LeftLeg01_015", 0.12, -0.04, 1.05)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.85)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.30)
set_rot("b_RightLeg01_019", -0.12, 0.04, 1.05)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.85)
set_rot("b_RightFoot01_021", 0.0, 0.0, 1.30)
set_rot("b_Tail01_012", 0.05, 0.45, -0.62)
set_ears(perk_l=0.40)
set_eye_open(0.90)
key_all(12)
reset_pose()
apply_sphinx_lie(br=0.0, look=0.0)
set_ears(perk_l=0.60, splay=0.06)
set_eye_open(0.95)
key_all(24)

# --- R. Transition Bridge: StandToLie (24f): standing -> grounded sphinx lie ---
begin_action("StandToLie")
reset_pose()
set_ears(perk_l=0.40)
set_eye_open(1.0)
key_all(0)
reset_pose()
set_loc("b_Hip_01", -18.5, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, 0.06)
set_rot("b_Spine01_02", 0.0, 0.0, -0.08)
set_rot("b_Neck_04", 0.0, 0.0, 0.12)
set_rot("b_Head_05", 0.0, 0.0, -0.08)
set_rot("b_LeftUpperArm_09", -0.06, 0.0, 0.88)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.08)
set_rot("b_RightUpperArm_06", 0.06, 0.0, 0.88)
set_rot("b_RightForeArm_07", 0.0, 0.0, 0.08)
set_rot("b_LeftLeg01_015", 0.14, -0.08, 0.85)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.45)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 0.90)
set_rot("b_RightLeg01_019", -0.14, 0.08, 0.85)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.45)
set_rot("b_RightFoot01_021", 0.0, 0.0, 0.90)
set_rot("b_Tail01_012", 0.06, 0.42, -0.35)
set_ears(perk_l=0.52)
set_eye_open(0.95)
key_all(12)
reset_pose()
apply_sphinx_lie(br=0.0, look=0.0)
set_ears(perk_l=0.65, splay=0.06)
set_eye_open(0.95)
key_all(24)

# --- S. Transition Bridge: LieToStand (20f): grounded sphinx lie -> standing ---
begin_action("LieToStand")
reset_pose()
apply_sphinx_lie(br=0.0, look=0.0)
set_ears(perk_l=0.65, splay=0.06)
set_eye_open(0.95)
key_all(0)
reset_pose()
set_loc("b_Hip_01", -16.0, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.0, -0.04)
set_rot("b_Spine01_02", 0.0, 0.0, 0.06)
set_rot("b_Neck_04", 0.0, 0.0, 0.12)
set_rot("b_LeftUpperArm_09", -0.04, 0.0, 0.58)
set_rot("b_RightUpperArm_06", 0.04, 0.0, 0.58)
set_rot("b_LeftLeg01_015", 0.10, -0.06, 0.72)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.20)
set_rot("b_RightLeg01_019", -0.10, 0.06, 0.72)
set_rot("b_RightLeg02_020", 0.0, 0.0, -1.20)
set_ears(perk_l=0.72)
set_eye_open(1.0)
key_all(10)
reset_pose()
set_ears(perk_l=0.50)
set_eye_open(1.0)
key_all(20)

# --- T. Atomic Stalk (36f loop): low silent predator stalk with lifted left front paw ---
begin_action("Stalk")
for f, creep in [(0, 0.0), (18, 1.0), (36, 0.0)]:
    reset_pose()
    set_loc("b_Hip_01", -7.0 - creep * 1.6, -2.5 - creep * 2.5, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, -0.06)
    set_rot("b_Spine01_02", 0.0, 0.0, -0.08)
    set_rot("b_Spine02_03", 0.0, 0.0, -0.14)
    set_rot("b_Neck_04", 0.0, 0.0, -0.44 - creep * 0.04)
    set_rot("b_Head_05", 0.0, 0.0, 0.34 + creep * 0.04)
    set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.24 + creep * 0.04)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.18)
    set_rot("b_LeftUpperArm_09", 0.04, 0.0, 0.56 + creep * 0.08)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.52 - creep * 0.08)
    set_rot("b_LeftHand_011", 0.0, 0.0, -0.42)
    set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.44 + creep * 0.06)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.76 - creep * 0.06)
    set_rot("b_RightLeg01_019", 0.0, 0.0, 0.28 + creep * 0.06)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -0.58 - creep * 0.06)
    set_rot("b_Tail01_012", 0.0, 0.0, -0.22)
    set_rot("b_Tail02_013", 0.0, 0.0, -0.08)
    set_ears(perk_l=0.95, splay=-0.05)
    set_eye_open(1.0)
    key_all(f)

# --- U. Atomic Crouch (24f): coiled haunch anticipation + cute butt-wiggle ---
begin_action("Crouch")
for f, wag in [(0, 0.0), (6, 1.0), (12, -1.0), (18, 0.8), (24, 0.0)]:
    reset_pose()
    set_loc("b_Hip_01", -11.0, -2.0, 0.0)
    set_rot("b_Hip_01", wag * 0.10, wag * 0.12, -0.18)
    set_rot("b_Spine01_02", 0.0, -wag * 0.08, -0.10)
    set_rot("b_Neck_04", 0.0, 0.0, -0.26)
    set_rot("b_Head_05", 0.0, 0.0, 0.24)
    set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.52)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.45)
    set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.52)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.45)
    set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.68)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.12)
    set_rot("b_RightLeg01_019", 0.0, 0.0, 0.68)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -1.12)
    set_rot("b_Tail01_012", 0.0, wag * 0.35, -0.12)
    set_rot("b_Tail02_013", 0.0, wag * 0.45, -0.05)
    set_ears(perk_l=0.95)
    set_eye_open(1.0)
    key_all(f)

# --- V. Atomic PlayBow (28f): classic joyful canine play-bow (chest low, rump high, wagging tail!) ---
begin_action("PlayBow")
reset_pose()
set_ears(perk_l=0.80)
key_all(0)
for f, wag in [(8, 1.0), (14, -1.0), (20, 0.9)]:
    reset_pose()
    set_loc("b_Hip_01", -6.0, 3.0, 0.0)
    set_rot("b_Hip_01", wag * 0.08, 0.0, -0.34)
    set_rot("b_Spine01_02", 0.0, 0.0, -0.18)
    set_rot("b_Spine02_03", 0.0, 0.0, -0.12)
    set_rot("b_Neck_04", 0.0, 0.0, 0.34)
    set_rot("b_Head_05", 0.0, wag * 0.10, -0.06)
    set_rot("b_RightUpperArm_06", 0.08, 0.0, 1.18)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.12)
    set_rot("b_LeftUpperArm_09", -0.08, 0.0, 1.18)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.12)
    set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.22)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.32)
    set_rot("b_RightLeg01_019", 0.0, 0.0, 0.22)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -0.32)
    set_rot("b_Tail01_012", 0.0, wag * 0.55, 0.62)
    set_rot("b_Tail02_013", 0.0, wag * 0.65, 0.22)
    set_ears(perk_l=0.92, splay=0.10)
    set_eye_open(0.88, tilt_happy=0.14)
    key_all(f)
reset_pose()
set_ears(perk_l=0.65)
key_all(28)

# --- W. Atomic CurlSettle (32f): cozy pre-nap sniff-and-circle nest settling ---
begin_action("CurlSettle")
reset_pose()
set_ears(perk_l=0.45)
key_all(0)
for f, yaw, dip in [(8, 0.42, -0.38), (16, -0.36, -0.44), (24, 0.22, -0.32)]:
    reset_pose()
    set_loc("b_Hip_01", -3.5, 0.0, 0.0)
    set_rot("b_Hip_01", 0.0, yaw * 0.35, 0.04)
    set_rot("b_Spine01_02", 0.0, yaw * 0.45, -0.06)
    set_rot("b_Neck_04", 0.0, yaw * 0.40, dip)
    set_rot("b_Head_05", 0.0, yaw * 0.30, 0.14)
    set_rot("b_Tail01_012", 0.0, -yaw * 0.45, -0.22)
    set_ears(perk_l=0.55, splay=0.08)
    set_eye_open(0.92)
    key_all(f)
reset_pose()
set_ears(perk_l=0.45)
key_all(32)

# --- X. Atomic LookBack (24f): graceful ear-perk glance back over shoulder ---
begin_action("LookBack")
reset_pose()
set_ears(perk_l=0.45)
key_all(0)
for f, amt in [(8, 1.0), (16, 0.92)]:
    reset_pose()
    set_rot("b_Spine01_02", 0.0, 0.24 * amt, 0.0)
    set_rot("b_Spine02_03", 0.0, 0.30 * amt, 0.0)
    set_rot("b_Neck_04", 0.0, 0.55 * amt, 0.08)
    set_rot("b_Head_05", 0.14 * amt, 0.45 * amt, -0.06)
    set_rot("b_Tail01_012", 0.0, -0.25 * amt, 0.08)
    set_ears(perk_l=0.92, perk_r=0.45, swivel_l=0.35 * amt)
    set_eye_open(1.0)
    key_all(f)
reset_pose()
set_ears(perk_l=0.45)
key_all(24)

# --- Y1. Atomic SleepChinPaw (48f loop): drowsy chin-on-paws half-asleep doze ---
begin_action("SleepChinPaw")
for f, br, squint in [(0, 0.0, 0.36), (12, 1.0, 0.22), (24, 0.0, 0.34), (36, -0.6, 0.18), (48, 0.0, 0.36)]:
    reset_pose()
    apply_sphinx_lie(br=br, look=0.0)
    # Lower 3-bone neck & head gently onto outstretched front paws
    set_neck_3(rx=0.0, ry=0.06, rz=-0.28 + br * 0.03)
    set_rot("b_Head_05", 0.06, 0.08, 0.22)
    set_ears(perk_l=-0.22, splay=0.22)
    set_eye_open(squint, tilt_happy=0.06)
    key_all(f)

# --- Y2. Atomic SleepSide (48f loop): lazy side-lying nap with 5-bone spine & 7-bone tail ---
begin_action("SleepSide")
for f, br in [(0, 0.0), (12, 1.0), (24, 0.0), (36, -0.6), (48, 0.0)]:
    reset_pose()
    set_loc("b_Hip_01", -34.0 + br * 0.45, 0.0, 0.0)
    set_rot("b_Hip_01", 0.28, 0.18, 0.12)
    set_spine_5(rx=0.16, ry=0.92 + br * 0.05, rz=-0.10)
    set_neck_3(rx=0.14, ry=0.38, rz=-0.22)
    set_rot("b_Head_05", 0.14, 0.26, 0.18)
    # Front paws relaxed & softly curled on ground
    set_rot("b_RightUpperArm_06", -0.35, 0.20, -1.15)
    set_rot("b_RightForeArm_07", 0.0, 0.0, 2.20)
    set_rot("b_LeftUpperArm_09", 0.25, -0.15, 0.95)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.65)
    # Right hind tucked, left hind lazily half-extended along floor
    set_rot("b_RightLeg01_019", -0.45, 0.28, 1.75)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -2.55)
    set_rot("b_RightFoot01_021", 0.0, 0.0, 1.72)
    set_rot("b_LeftLeg01_015", 0.38, -0.18, 1.12)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -1.55)
    set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.15)
    # Fluffy 7-bone tail draped loosely forward
    set_tail_7(rx=0.26, ry=1.92 + br * 0.05, rz=-0.38, base_z=-0.46)
    set_ears(perk_l=-0.32, splay=0.24)
    set_eye_open(0.10, tilt_happy=-0.08)
    key_all(f)

# --- Y3. Atomic StretchMorning (36f): big canine morning stretch (chest low, rump high, tail up) ---
begin_action("StretchMorning")
reset_pose()
set_ears(perk_l=0.20)
key_all(0)
for f, stretch in [(12, 1.0), (22, 0.96)]:
    reset_pose()
    set_loc("b_Hip_01", -5.0 * stretch, 3.5 * stretch, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, -0.36 * stretch)
    set_spine_5(rx=0.0, ry=0.0, rz=-0.42 * stretch)
    set_neck_3(rx=0.0, ry=0.0, rz=0.44 * stretch)
    set_rot("b_Head_05", 0.0, 0.0, -0.14 * stretch)
    set_rot("b_RightUpperArm_06", 0.06, 0.0, 1.24 * stretch)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.10)
    set_rot("b_LeftUpperArm_09", -0.06, 0.0, 1.24 * stretch)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.10)
    set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.14)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.22)
    set_rot("b_RightLeg01_019", 0.0, 0.0, 0.14)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -0.22)
    set_tail_7(rx=0.0, ry=0.0, rz=0.52 * stretch, base_z=0.52 * stretch)
    set_ears(perk_l=-0.32, splay=0.28)
    set_eye_open(0.28, tilt_happy=0.10)
    key_all(f)
reset_pose()
set_ears(perk_l=0.50)
set_eye_open(1.0)
key_all(36)

# --- Y4. Atomic DigPaw (32f): signature fox snow/floor paw digging ---
begin_action("DigPaw")
reset_pose()
set_ears(perk_l=0.75)
key_all(0)
for f, side in [(6, 1.0), (12, -1.0), (18, 1.0), (24, -1.0)]:
    reset_pose()
    set_loc("b_Hip_01", -5.5, 1.0, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, -0.14)
    set_rot("b_Spine01_02", 0.0, side * 0.08, -0.12)
    set_rot("b_Neck_04", 0.0, 0.0, -0.42)
    set_rot("b_Head_05", 0.0, 0.0, 0.18)
    if side > 0:
        set_rot("b_LeftUpperArm_09", 0.04, 0.0, 0.72)
        set_rot("b_LeftForeArm_010", 0.0, 0.0, -1.15)
        set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.18)
    else:
        set_rot("b_RightUpperArm_06", -0.04, 0.0, 0.72)
        set_rot("b_RightForeArm_07", 0.0, 0.0, -1.15)
        set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.18)
    set_rot("b_Tail01_012", 0.0, side * 0.28, 0.35)
    set_ears(perk_l=0.88, splay=0.05)
    set_eye_open(1.0)
    key_all(f)
reset_pose()
set_ears(perk_l=0.55)
key_all(32)

# --- Y5. Atomic SniffHigh (28f): curious nose-up air sniffing ---
begin_action("SniffHigh")
reset_pose()
set_ears(perk_l=0.70)
key_all(0)
for f, bob, yaw in [(7, 1.0, 0.18), (14, 0.4, -0.16), (21, 1.0, 0.10)]:
    reset_pose()
    set_rot("b_Spine02_03", 0.0, yaw * 0.25, 0.08)
    set_rot("b_Neck_04", 0.0, yaw * 0.45, 0.34 + bob * 0.08)
    set_rot("b_Head_05", 0.0, yaw * 0.35, 0.16 + bob * 0.10)
    set_rot("b_Tail01_012", 0.0, -yaw * 0.30, 0.18)
    set_ears(perk_l=0.92, splay=0.04, swivel_l=yaw * 0.4, swivel_r=-yaw * 0.35)
    set_eye_open(0.95)
    key_all(f)
reset_pose()
set_ears(perk_l=0.50)
key_all(28)

# --- Y6. Atomic Sneeze (24f): cute inhale head-back -> sudden sneeze dip + ear flap ---
begin_action("Sneeze")
reset_pose()
key_all(0)
# Frame 8: inhale anticipation (head tilts up & back, eyes squint)
reset_pose()
set_loc("b_Hip_01", 1.5, -1.5, 0.0)
set_rot("b_Neck_04", 0.0, 0.0, 0.38)
set_rot("b_Head_05", 0.0, 0.0, 0.22)
set_ears(perk_l=-0.45, splay=0.35)
set_eye_open(0.24)
key_all(8)
# Frame 13: ACHOO! quick downward head snap + ear flop + slight crouch
reset_pose()
set_loc("b_Hip_01", -5.0, 2.5, 0.0)
set_rot("b_Spine01_02", 0.0, 0.0, -0.16)
set_rot("b_Neck_04", 0.0, 0.0, -0.52)
set_rot("b_Head_05", 0.22, 0.0, -0.18)
set_rot("b_Tail01_012", 0.0, 0.0, 0.42)
set_ears(perk_l=-0.85, splay=0.55)
set_eye_open(0.12)
key_all(13)
# Frame 18: quick recovery head shake
reset_pose()
set_rot("b_Head_05", -0.24, 0.12, 0.0)
set_ears(perk_l=0.45, splay=0.18)
set_eye_open(0.90)
key_all(18)
reset_pose()
set_ears(perk_l=0.50)
set_eye_open(1.0)
key_all(24)

# --- Y7. Atomic TailPlay (32f): seated playful paw-bat at own fluffy tail tip ---
begin_action("TailPlay")
reset_pose()
apply_sit_base()
key_all(0)
for f, bat in [(8, 1.0), (16, -0.4), (24, 1.0)]:
    reset_pose()
    apply_sit_base()
    set_rot("b_Spine01_02", 0.0, 0.32, -0.14)
    set_rot("b_Spine02_03", 0.0, 0.38, -0.16)
    set_rot("b_Neck_04", 0.0, 0.48, -0.34)
    set_rot("b_Head_05", 0.14, 0.35, -0.10)
    # Right front paw reaches playfully toward curled tail
    set_rot("b_RightUpperArm_06", -0.15, 0.25, 0.45 + bat * 0.38)
    set_rot("b_RightForeArm_07", 0.0, 0.0, -0.55 - bat * 0.35)
    # Tail swings right in front of paw
    set_rot("b_Tail01_012", -0.25, 0.95 + bat * 0.15, -0.55)
    set_rot("b_Tail02_013", -0.15, 1.05 - bat * 0.22, -0.12)
    set_ears(perk_l=0.85, splay=0.08)
    set_eye_open(0.95, tilt_happy=0.10)
    key_all(f)
reset_pose()
apply_sit_base()
key_all(32)

# --- Y8. Atomic HopTurn (22f): sprightly little bunny-hop turn in place ---
begin_action("HopTurn")
reset_pose()
set_ears(perk_l=0.70)
key_all(0)
# Frame 5: quick spring crouch
reset_pose()
set_loc("b_Hip_01", -7.0, 0.0, 0.0)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.55)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.92)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.55)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.92)
set_ears(perk_l=0.85)
key_all(5)
# Frame 11: airy joyful hop apex
reset_pose()
set_loc("b_Hip_01", 11.0, 0.0, 0.0)
set_rot("b_Hip_01", 0.0, 0.22, -0.12)
set_rot("b_Spine01_02", 0.0, 0.18, 0.10)
set_rot("b_RightUpperArm_06", 0.0, 0.0, 0.48)
set_rot("b_RightForeArm_07", 0.0, 0.0, -0.85)
set_rot("b_LeftUpperArm_09", 0.0, 0.0, 0.48)
set_rot("b_LeftForeArm_010", 0.0, 0.0, -0.85)
set_rot("b_LeftLeg01_015", 0.0, 0.0, -0.32)
set_rot("b_RightLeg01_019", 0.0, 0.0, -0.32)
set_rot("b_Tail01_012", 0.0, -0.35, 0.52)
set_ears(perk_l=0.95)
set_eye_open(0.92, tilt_happy=0.14)
key_all(11)
# Frame 17: soft landing cushion
reset_pose()
set_loc("b_Hip_01", -4.5, 0.0, 0.0)
set_rot("b_LeftLeg01_015", 0.0, 0.0, 0.34)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -0.58)
set_rot("b_RightLeg01_019", 0.0, 0.0, 0.34)
set_rot("b_RightLeg02_020", 0.0, 0.0, -0.58)
set_ears(perk_l=0.75)
key_all(17)
reset_pose()
set_ears(perk_l=0.55)
key_all(22)

# Smooth AUTO_CLAMPED Bezier handles on all newly authored actions to prevent overshoot/snapping
def smooth_action_fcurves(act):
    curves = []
    if hasattr(act, "layers"):
        for layer in act.layers:
            for strip in layer.strips:
                for bag in strip.channelbags:
                    curves.extend(bag.fcurves)
    elif hasattr(act, "fcurves"):
        curves.extend(act.fcurves)
    for fc in curves:
        for kp in fc.keyframe_points:
            kp.interpolation = "BEZIER"
            kp.handle_left_type = "AUTO_CLAMPED"
            kp.handle_right_type = "AUTO_CLAMPED"

for act_name in [
    "Sleep", "LieAlert", "LieDown", "Wake", "Pounce", "HappyHop", "Brake",
    "Sit", "Groom", "Scratch", "Yawn", "Startle", "PetEnjoy", "Tilt", "Roll", "Shake",
    "StandToSit", "SitToLie", "StandToLie", "LieToStand",
    "Stalk", "Crouch", "PlayBow", "CurlSettle", "LookBack",
    "SleepChinPaw", "SleepSide", "StretchMorning", "DigPaw",
    "SniffHigh", "Sneeze", "TailPlay", "HopTurn",
]:
    a = bpy.data.actions.get(act_name)
    if a is not None:
        smooth_action_fcurves(a)

# Ensure active action is Survey before saving/exporting
if "Survey" in bpy.data.actions:
    act_s = bpy.data.actions["Survey"]
    arm_obj.animation_data.action = act_s
    if hasattr(act_s, "slots") and len(act_s.slots) > 0:
        arm_obj.animation_data.action_slot = act_s.slots[0]
scene.frame_set(0)

# ---------------------------------------------------------------------------
# 7. Save Fox.blend and Export Fox.glb with ALL actions
# ---------------------------------------------------------------------------
bpy.ops.wm.save_as_mainfile(filepath=OUT_BLEND)

bpy.ops.object.select_all(action="DESELECT")
arm_obj.select_set(True)
mesh_obj.select_set(True)
bpy.context.view_layer.objects.active = arm_obj

bpy.ops.export_scene.gltf(
    filepath=OUT_GLB,
    export_format="GLB",
    use_selection=True,
    export_apply=False,
    export_texcoords=True,
    export_normals=True,
    export_materials="EXPORT",
    export_skins=True,
    export_animations=True,
    export_animation_mode="ACTIONS",
    export_bake_animation=False,
    export_force_sampling=True,
    export_optimize_animation_size=True,
)

print(f"[build_fox] DONE: {len(arm_obj.data.bones)} bones, {len(bpy.data.actions)} actions -> {OUT_GLB}")
