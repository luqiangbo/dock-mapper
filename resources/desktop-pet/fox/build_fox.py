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
# 2. Add 5 expression bones to `root` armature (total 29 joints <= MAX_JOINTS 64)
# ---------------------------------------------------------------------------
bpy.context.view_layer.objects.active = arm_obj
bpy.ops.object.mode_set(mode="EDIT")
eb = arm_obj.data.edit_bones
head_eb = eb["b_Head_05"]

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

# Ears: base at top-side of skull, pointing up & slightly outward
add_bone("b_EarL", (7.4, -46.8, 66.8), (9.6, -45.6, 78.6), head_eb)
add_bone("b_EarR", (-7.4, -46.8, 66.8), (-9.6, -45.6, 78.6), head_eb)

# Jaw: hinges at lower mouth corner, pointing forward toward chin tip
# Local Z points (-1, 0, 0) so +Z rotation opens jaw downward cleanly!
jaw_b = add_bone("b_Jaw", (0.0, -52.2, 53.0), (0.0, -64.2, 51.6), head_eb)
jaw_b.align_roll(Vector((-1.0, 0.0, 0.0)))

# Eyes: centered on left/right cheek facets (poly 197 & mirror)
EYE_CENTER_L = Vector((5.85, -55.35, 61.55))
EYE_NORMAL_L = Vector((0.56, -0.67, 0.48)).normalized()
EYE_UP_L = Vector((0.0, 0.0, 1.0))
EYE_UP_L = (EYE_UP_L - EYE_NORMAL_L * EYE_UP_L.dot(EYE_NORMAL_L)).normalized()

EYE_CENTER_R = Vector((-5.85, -55.35, 61.55))
EYE_NORMAL_R = Vector((-0.56, -0.67, 0.48)).normalized()
EYE_UP_R = Vector((0.0, 0.0, 1.0))
EYE_UP_R = (EYE_UP_R - EYE_NORMAL_R * EYE_UP_R.dot(EYE_NORMAL_R)).normalized()

# Bone local Y points along EYE_UP so scaling local Y squints/blinks the eye cleanly!
eye_l_b = add_bone("b_EyeL", EYE_CENTER_L, EYE_CENTER_L + EYE_UP_L * 3.0, head_eb)
eye_l_b.align_roll(EYE_NORMAL_L)
eye_r_b = add_bone("b_EyeR", EYE_CENTER_R, EYE_CENTER_R + EYE_UP_R * 3.0, head_eb)
eye_r_b.align_roll(EYE_NORMAL_R)

bpy.ops.object.mode_set(mode="OBJECT")

# ---------------------------------------------------------------------------
# 3. Assign smooth normalized vertex weights for Ears and Jaw
# ---------------------------------------------------------------------------
def ensure_vg(obj, name):
    vg = obj.vertex_groups.get(name)
    if vg is None:
        vg = obj.vertex_groups.new(name=name)
    return vg

vg_head = ensure_vg(mesh_obj, "b_Head_05")
vg_ear_l = ensure_vg(mesh_obj, "b_EarL")
vg_ear_r = ensure_vg(mesh_obj, "b_EarR")
vg_jaw = ensure_vg(mesh_obj, "b_Jaw")
vg_eye_l = ensure_vg(mesh_obj, "b_EyeL")
vg_eye_r = ensure_vg(mesh_obj, "b_EyeR")

for v in mesh.vertices:
    head_w = 0.0
    for g in v.groups:
        if g.group == vg_head.index:
            head_w = g.weight
            break
    if head_w <= 0.05:
        continue
    co = v.co
    # Left ear: x > 4.2, z > 66.0
    if co.x > 4.2 and co.z > 66.0 and co.y > -53.0:
        t = min(max((co.z - 66.0) / 3.2, 0.0), 1.0)
        t = t * t * (3.0 - 2.0 * t)
        if t > 0.01:
            vg_ear_l.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
    # Right ear: x < -4.2, z > 66.0
    elif co.x < -4.2 and co.z > 66.0 and co.y > -53.0:
        t = min(max((co.z - 66.0) / 3.2, 0.0), 1.0)
        t = t * t * (3.0 - 2.0 * t)
        if t > 0.01:
            vg_ear_r.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")
    # Lower jaw / chin: y < -52.5, z < 54.6 (keeps upper nose/bridge on b_Head_05)
    elif co.y < -52.5 and co.z < 54.6:
        ty = min(max((-52.5 - co.y) / 4.5, 0.0), 1.0)
        tz = min(max((54.6 - co.z) / 2.2, 0.0), 1.0)
        t = ty * tz
        if t > 0.05:
            vg_jaw.add([v.index], head_w * t, "REPLACE")
            vg_head.add([v.index], head_w * (1.0 - t), "REPLACE")

# ---------------------------------------------------------------------------
# 4. Add cute low-poly faceted fox eyes + tiny catchlight on cheek facets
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
    bsdf.inputs["Roughness"].default_value = 0.25
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat

mat_eye_dark = make_eye_material("Eyes_Fox", (0.055, 0.04, 0.035, 1.0))
mat_eye_shine = make_eye_material("Eyes_Fox_Highlight", (0.96, 0.96, 0.98, 1.0))
mesh.materials.append(mat_eye_dark)
eye_dark_mat_idx = len(mesh.materials) - 1
mesh.materials.append(mat_eye_shine)
eye_shine_mat_idx = len(mesh.materials) - 1

def add_stylized_eye(bm, uv_layer, center, normal, up, side_sign, mat_dark, mat_shine):
    """Build a crisp 6-sided low-poly almond eye + tiny catchlight triangle."""
    # tangent pointing from inner corner (toward nose) to outer corner (toward ear)
    right = up.cross(normal).normalized() * side_sign
    # Slight upward fox-eye slant (outer corner slightly higher)
    slant = 0.18
    t_x = (right + up * slant).normalized()
    t_y = (up - right * slant).normalized()
    # Slight outward offset so zero Z-fighting against cheek polygon, sleek in profile
    base = center + normal * 0.12
    # 6 almond contour points (x along eye width, y along eye height)
    rx, ry = 1.65, 1.05
    ring_2d = [
        (-rx, -0.10),       # inner corner
        (-rx * 0.35, ry),   # upper inner
        (rx * 0.42, ry * 0.95),  # upper outer
        (rx, 0.12),         # outer corner
        (rx * 0.35, -ry * 0.85), # lower outer
        (-rx * 0.35, -ry * 0.85),# lower inner
    ]
    c_vert = bm.verts.new(base + normal * 0.32)
    ring_verts = [
        bm.verts.new(base + t_x * px + t_y * py + normal * 0.04)
        for (px, py) in ring_2d
    ]
    created_verts = [c_vert] + ring_verts
    for i in range(len(ring_verts)):
        v1 = ring_verts[i]
        v2 = ring_verts[(i + 1) % len(ring_verts)]
        f = bm.faces.new((c_vert, v1, v2) if side_sign > 0 else (c_vert, v2, v1))
        f.material_index = mat_dark
        for loop in f.loops:
            loop[uv_layer].uv = WHITE_UV

    # Tiny white specular catchlight flush on upper-inner eye facet
    sc = base + t_x * (-0.38) + t_y * 0.28 + normal * 0.36
    sr = 0.34
    sv0 = bm.verts.new(sc + t_y * sr)
    sv1 = bm.verts.new(sc - t_x * sr * 0.85 - t_y * sr * 0.6)
    sv2 = bm.verts.new(sc + t_x * sr * 0.85 - t_y * sr * 0.6)
    sf = bm.faces.new((sv0, sv1, sv2) if side_sign > 0 else (sv0, sv2, sv1))
    sf.material_index = mat_shine
    for loop in sf.loops:
        loop[uv_layer].uv = WHITE_UV
    created_verts.extend([sv0, sv1, sv2])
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

def set_ears(perk_l=0.0, perk_r=None, splay=0.0, swivel_l=0.0, swivel_r=0.0):
    """
    perk > 0: ears perked forward/alert; perk < 0: folded back (airplane ears)
    splay > 0: ears splayed outward laterally
    swivel: twist ear opening left/right
    """
    if perk_r is None:
        perk_r = perk_l
    set_rot("b_EarL", -perk_l * 0.45, swivel_l, -splay * 0.65)
    set_rot("b_EarR", -perk_r * 0.45, swivel_r, splay * 0.65)

def apply_sit_base(hip_drop=15.3, chest_lift=-0.12):
    """Clean seated base derived from Fox.blend's verified Sit pose."""
    set_loc("b_Hip_01", -hip_drop, -5.8, 0.0)
    set_rot("b_Hip_01", 0.0, 0.0, 0.72)
    set_rot("b_Spine01_02", 0.0, 0.0, chest_lift)
    set_rot("b_Spine02_03", 0.0, 0.0, chest_lift - 0.04)
    set_rot("b_Neck_04", 0.0, 0.0, -0.26)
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
    # Fluffy tail curled beside haunches
    set_rot("b_Tail01_012", -0.44, -0.54, -0.82)
    set_rot("b_Tail02_013", -0.39, -0.67, -0.19)
    set_rot("b_Tail03_014", -0.17, -0.55, -0.13)

def apply_sleep_donut(breath=0.0):
    """Reference-1 curled fox ball: all 4 legs tucked completely inside/under belly,
    spine curled into a tight warm C-ball, fluffy tail wrapped snugly right under nose."""
    # Drop hip low onto the ground, resting compactly on tucked belly/legs
    set_loc("b_Hip_01", -34.0 + breath * 0.5, 0.0, 0.0)
    set_rot("b_Hip_01", 0.04, 0.25, 0.14)
    # Tight horizontal C-curl across spine + neck + head so face tucks beside rump/tail
    set_rot("b_Spine01_02", 0.04, 0.68 + breath * 0.03, -0.04)
    set_rot("b_Spine02_03", 0.04, 0.74 + breath * 0.03, -0.06)
    set_rot("b_Neck_04", 0.10, 0.58, -0.32)
    set_rot("b_Head_05", 0.12, 0.45, 0.18)

    # Front legs folded & tucked COMPLETELY inside the chest/belly (zero paw tips poking out!)
    set_rot("b_RightUpperArm_06", -0.55, 0.30, -1.45)
    set_rot("b_RightForeArm_07", 0.0, 0.0, 2.55)
    set_rot("b_RightHand_08", 0.0, 0.0, -1.05)
    arm_obj.pose.bones["b_RightForeArm_07"].scale = (0.72, 0.72, 0.72)

    set_rot("b_LeftUpperArm_09", 0.55, -0.30, -1.45)
    set_rot("b_LeftForeArm_010", 0.0, 0.0, 2.55)
    set_rot("b_LeftHand_011", 0.0, 0.0, -1.05)
    arm_obj.pose.bones["b_LeftForeArm_010"].scale = (0.72, 0.72, 0.72)

    # Hind legs folded & tucked tightly inward under the belly (zero paws poking out!)
    set_rot("b_LeftLeg01_015", 0.52, -0.35, 1.92)
    set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.72)
    set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.85)
    set_rot("b_LeftFoot02_018", 0.0, 0.0, -1.15)
    arm_obj.pose.bones["b_LeftFoot01_017"].scale = (0.70, 0.70, 0.70)

    set_rot("b_RightLeg01_019", -0.52, 0.35, 1.92)
    set_rot("b_RightLeg02_020", 0.0, 0.0, -2.72)
    set_rot("b_RightFoot01_021", 0.0, 0.0, 1.85)
    set_rot("b_RightFoot02_022", 0.0, 0.0, -1.15)
    arm_obj.pose.bones["b_RightFoot01_021"].scale = (0.70, 0.70, 0.70)

    # Big fluffy tail wraps tightly around the front right underneath the nose & chin!
    set_rot("b_Tail01_012", 0.10, 1.12, -0.48)
    set_rot("b_Tail02_013", 0.06, 1.15 + breath * 0.04, -0.06)
    set_rot("b_Tail03_014", 0.04, 0.98, -0.04)

    # Calm upright-relaxed ears & peacefully closed eyes (matching Reference 1)
    set_ears(perk_l=0.15, splay=0.18)
    set_eye_open(0.10, tilt_happy=-0.10)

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

# --- J. New Wake (30f): uncurl from sleep -> sit -> shake head -> stand ---
begin_action("Wake")
reset_pose()
apply_sleep_donut()
key_all(0)
reset_pose()
apply_sit_base()
set_ears(perk_l=-0.10, splay=0.25)
set_eye_open(0.55)
key_all(14)
reset_pose()
set_rot("b_Head_05", 0.28, 0.15, 0.0)
set_ears(perk_l=0.40, splay=0.20)
set_eye_open(0.95)
key_all(22)
reset_pose()
set_ears(perk_l=0.50)
set_eye_open(1.0)
key_all(30)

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

# --- N. New LieAlert (48f loop): real-fox grounded sphinx lie (belly & front legs flat on floor, head alert) ---
begin_action("LieAlert")
for f, br, look in [(0, 0.0, 0.0), (12, 1.0, 0.14), (24, 0.0, 0.0), (36, -0.6, -0.14), (48, 0.0, 0.0)]:
    reset_pose()
    set_rot("b_Hip_01", 0.0, 0.0, 0.08)
    set_rot("b_Spine01_02", 0.0, look * 0.12, -0.06 + br * 0.02)
    set_rot("b_Spine02_03", 0.0, look * 0.14, -0.04 + br * 0.02)
    # Head held comfortably UP & alert while body rests flat on the ground
    set_rot("b_Neck_04", 0.0, look * 0.28, 0.18)
    set_rot("b_Head_05", look * 0.10, look * 0.32, -0.12)
    # Front legs resting FLAT & STRAIGHT forward along the ground (true sphinx lie, zero mantis bend!)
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
    # Fluffy tail resting flat along ground beside flank
    set_rot("b_Tail01_012", 0.10, 0.82, -0.52)
    set_rot("b_Tail02_013", 0.06, 0.85 + br * 0.06, -0.10)
    set_rot("b_Tail03_014", 0.04, 0.65, -0.04)
    set_ears(perk_l=0.65, splay=0.06, swivel_l=look * 0.45, swivel_r=-look * 0.40)
    set_eye_open(0.95)
    ground_hip_to_floor(0.5)
    key_all(f)

# --- O. Upgraded LieDown (36f): smooth real-fox settle from sphinx lie -> tucking into sleep ball ---
begin_action("LieDown")
# Frame 0: clean grounded sphinx lie
reset_pose()
set_rot("b_Hip_01", 0.0, 0.0, 0.08)
set_rot("b_Neck_04", 0.0, 0.0, 0.18)
set_rot("b_Head_05", 0.0, 0.0, -0.12)
set_rot("b_LeftUpperArm_09", -0.08, 0.0, 1.46)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 0.06)
set_rot("b_RightUpperArm_06", 0.08, 0.0, 1.46)
set_rot("b_RightForeArm_07", 0.0, 0.0, 0.06)
set_rot("b_LeftLeg01_015", 0.26, -0.16, 1.38)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.28)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.45)
set_rot("b_RightLeg01_019", -0.26, 0.16, 1.38)
set_rot("b_RightLeg02_020", 0.0, 0.0, -2.28)
set_rot("b_RightFoot01_021", 0.0, 0.0, 1.45)
set_rot("b_Tail01_012", 0.10, 0.82, -0.52)
set_rot("b_Tail02_013", 0.06, 0.85, -0.10)
set_ears(perk_l=0.45, splay=0.12)
set_eye_open(0.80)
ground_hip_to_floor(0.5)
key_all(0)
# Frame 18: curling spine, lowering head, sweeping tail inward
reset_pose()
set_rot("b_Hip_01", 0.02, 0.14, 0.12)
set_rot("b_Spine01_02", 0.02, 0.38, -0.04)
set_rot("b_Spine02_03", 0.02, 0.42, -0.04)
set_rot("b_Neck_04", 0.06, 0.34, -0.12)
set_rot("b_Head_05", 0.08, 0.25, 0.06)
set_rot("b_LeftUpperArm_09", 0.15, -0.15, 0.20)
set_rot("b_LeftForeArm_010", 0.0, 0.0, 1.25)
set_rot("b_RightUpperArm_06", -0.15, 0.15, 0.20)
set_rot("b_RightForeArm_07", 0.0, 0.0, 1.25)
set_rot("b_LeftLeg01_015", 0.38, -0.25, 1.65)
set_rot("b_LeftLeg02_016", 0.0, 0.0, -2.52)
set_rot("b_LeftFoot01_017", 0.0, 0.0, 1.65)
set_rot("b_RightLeg01_019", -0.38, 0.25, 1.65)
set_rot("b_RightLeg02_020", 0.0, 0.0, -2.52)
set_rot("b_RightFoot01_021", 0.0, 0.0, 1.65)
set_rot("b_Tail01_012", 0.10, 0.98, -0.50)
set_rot("b_Tail02_013", 0.06, 1.02, -0.08)
set_rot("b_Tail03_014", 0.04, 0.82, -0.04)
set_ears(perk_l=0.22, splay=0.16)
set_eye_open(0.35)
ground_hip_to_floor(0.5)
key_all(18)
# Frame 36: arrives cleanly at the exact Sleep curled ball pose!
reset_pose()
apply_sleep_donut(breath=0.0)
key_all(36)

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
