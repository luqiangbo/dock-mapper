"""
Reproducible Blender 5.3 build script for DockMapper's 5 interactive 3D weather props.
Outputs WeatherProps.glb (smooth plush style matching our 48-bone Fox.glb):
  - Prop_Daisy     (Sunny):   cute white-and-gold daisy cluster with green leaves
  - Prop_Butterfly (Sunny):   warm golden-amber 3D butterfly (flaps wings in D3D11)
  - Prop_Mushroom  (Rainy):   plush red-cap toadstool umbrella with white spots
  - Prop_Snowman   (Snowy):   chubby 2-tier mini snowman with carrot nose & red scarf
  - Prop_Lantern   (Night):   cozy wooden forest lantern with glowing warm amber core
  - Prop_Sakura    (Sakura):  rounded moss stone with blooming pink sakura blossoms
"""
import math
import os
import bpy
import bmesh
from mathutils import Vector, Matrix, Euler

DIR = os.path.dirname(os.path.abspath(__file__))
OUT_GLB = os.path.join(DIR, "WeatherProps.glb")

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene

def make_mat(name, rgba, roughness=0.45, emission=None):
    mat = bpy.data.materials.new(name=name)
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    bsdf.inputs["Base Color"].default_value = rgba
    bsdf.inputs["Roughness"].default_value = roughness
    if emission is not None and "Emission Color" in bsdf.inputs:
        bsdf.inputs["Emission Color"].default_value = emission
        bsdf.inputs["Emission Strength"].default_value = 1.0
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat

def new_prop(name):
    me = bpy.data.meshes.new(name)
    obj = bpy.data.objects.new(name, me)
    scene.collection.objects.link(obj)
    return obj, me

def add_uv_sphere(bm, center, radius_vec, segs=12, rings=8, mat_idx=0):
    ret = bmesh.ops.create_uvsphere(bm, u_segments=segs, v_segments=rings, radius=1.0)
    verts = ret["verts"]
    cx, cy, cz = center
    rx, ry, rz = radius_vec
    for v in verts:
        v.co = Vector((v.co.x * rx + cx, v.co.y * ry + cy, v.co.z * rz + cz))
    for f in set(f for v in verts for f in v.link_faces):
        f.material_index = mat_idx
        f.smooth = True
    return verts

def add_cone(bm, center, r1, r2, depth, segs=10, rot_euler=(0.0, 0.0, 0.0), mat_idx=0):
    ret = bmesh.ops.create_cone(
        bm, cap_ends=True, cap_tris=False, segments=segs, radius1=r1, radius2=r2, depth=depth
    )
    verts = ret["verts"]
    rot = Euler(rot_euler, "XYZ").to_matrix().to_4x4()
    trn = Matrix.Translation(Vector(center))
    xf = trn @ rot
    for v in verts:
        v.co = xf @ v.co
    for f in set(f for v in verts for f in v.link_faces):
        f.material_index = mat_idx
        f.smooth = True
    return verts

def finalize_mesh(obj, bm, mats):
    bm.normal_update()
    bm.to_mesh(obj.data)
    bm.free()
    for m in mats:
        obj.data.materials.append(m)
    obj.data.update()

# Shared materials
m_leaf = make_mat("Prop_Leaf", (0.24, 0.58, 0.24, 1.0), 0.55)
m_petal_w = make_mat("Prop_WhitePetal", (0.98, 0.97, 0.92, 1.0), 0.35)
m_gold = make_mat("Prop_Gold", (0.98, 0.74, 0.16, 1.0), 0.32)
m_bfly_wing = make_mat("Prop_BflyWing", (0.98, 0.68, 0.18, 1.0), 0.28)
m_bfly_body = make_mat("Prop_BflyBody", (0.20, 0.13, 0.09, 1.0), 0.45)
m_shroom_red = make_mat("Prop_ShroomRed", (0.86, 0.18, 0.16, 1.0), 0.35)
m_shroom_stem = make_mat("Prop_ShroomStem", (0.95, 0.90, 0.80, 1.0), 0.55)
m_snow = make_mat("Prop_Snow", (0.95, 0.97, 1.00, 1.0), 0.45)
m_carrot = make_mat("Prop_Carrot", (0.96, 0.44, 0.10, 1.0), 0.40)
m_scarf = make_mat("Prop_Scarf", (0.88, 0.18, 0.20, 1.0), 0.55)
m_coal = make_mat("Prop_Coal", (0.09, 0.09, 0.11, 1.0), 0.30)
m_wood = make_mat("Prop_Wood", (0.34, 0.21, 0.12, 1.0), 0.60)
m_glow = make_mat("Prop_LanternGlow", (1.00, 0.84, 0.42, 1.0), 0.20, emission=(1.0, 0.78, 0.32, 1.0))
m_stone = make_mat("Prop_Stone", (0.56, 0.58, 0.55, 1.0), 0.70)
m_sakura = make_mat("Prop_SakuraPink", (0.99, 0.70, 0.80, 1.0), 0.35)
m_sakura_core = make_mat("Prop_SakuraCore", (0.96, 0.40, 0.56, 1.0), 0.35)

# ---------------------------------------------------------------------------
# 1. Prop_Daisy (Sunny): cute grass tuft + 2 blooming white-and-gold daisies
#    Normalized scale ~ 1.0 unit tall (Fox standing height ~ 1.65 units)
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Daisy")
bm = bmesh.new()
for ang in [0.0, 1.1, 2.2, 3.4, 4.7]:
    dx, dy = math.cos(ang) * 0.16, math.sin(ang) * 0.16
    add_cone(bm, (dx, dy, 0.12), 0.08, 0.01, 0.26, segs=6, rot_euler=(dy * 2.2, -dx * 2.2, 0.0), mat_idx=0)
# Flower 1
add_cone(bm, (0.0, 0.0, 0.18), 0.028, 0.022, 0.36, segs=6, mat_idx=0)
add_uv_sphere(bm, (0.0, 0.0, 0.37), (0.08, 0.08, 0.05), segs=10, rings=6, mat_idx=2)
for k in range(7):
    a = 2.0 * math.pi * k / 7.0
    add_uv_sphere(bm, (math.cos(a) * 0.13, math.sin(a) * 0.13, 0.36), (0.07, 0.045, 0.025), segs=8, rings=5, mat_idx=1)
# Flower 2 (smaller, tilted)
add_cone(bm, (0.16, -0.09, 0.13), 0.022, 0.018, 0.26, segs=6, rot_euler=(0.15, 0.22, 0.0), mat_idx=0)
add_uv_sphere(bm, (0.19, -0.11, 0.26), (0.06, 0.06, 0.04), segs=10, rings=6, mat_idx=2)
for k in range(6):
    a = 2.0 * math.pi * k / 6.0
    add_uv_sphere(bm, (0.19 + math.cos(a) * 0.095, -0.11 + math.sin(a) * 0.095, 0.255), (0.052, 0.036, 0.02), segs=8, rings=5, mat_idx=1)
finalize_mesh(obj, bm, [m_leaf, m_petal_w, m_gold])

# ---------------------------------------------------------------------------
# 2. Prop_Butterfly (Sunny): adorable 3D golden butterfly
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Butterfly")
bm = bmesh.new()
# Body
add_uv_sphere(bm, (0.0, 0.0, 0.0), (0.032, 0.12, 0.032), segs=8, rings=6, mat_idx=0)
# Upper wings (left & right, slightly angled up)
for s in (-1.0, 1.0):
    add_uv_sphere(bm, (s * 0.14, 0.04, 0.06), (0.14, 0.11, 0.016), segs=10, rings=6, mat_idx=1)
    # Lower wings
    add_uv_sphere(bm, (s * 0.10, -0.08, 0.03), (0.095, 0.08, 0.014), segs=10, rings=6, mat_idx=2)
finalize_mesh(obj, bm, [m_bfly_body, m_bfly_wing, m_gold])

# ---------------------------------------------------------------------------
# 3. Prop_Mushroom (Rainy): storybook red-and-white toadstool umbrella!
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Mushroom")
bm = bmesh.new()
# Plump cream stem
add_cone(bm, (0.0, 0.0, 0.34), 0.18, 0.12, 0.68, segs=14, mat_idx=0)
add_uv_sphere(bm, (0.0, 0.0, 0.08), (0.20, 0.20, 0.10), segs=12, rings=6, mat_idx=0)
# Wide domed red cap (flattened slightly underneath)
ret = bmesh.ops.create_uvsphere(bm, u_segments=18, v_segments=12, radius=1.0)
for v in ret["verts"]:
    z = v.co.z
    rz = 0.38 if z >= 0.0 else 0.10
    v.co = Vector((v.co.x * 0.62, v.co.y * 0.62, z * rz + 0.66))
for f in set(f for v in ret["verts"] for f in v.link_faces):
    f.material_index = 1
    f.smooth = True
# Cute white toadstool spots on cap
spots = [
    (0.0, 0.0, 1.02, 0.10),
    (0.32, 0.16, 0.90, 0.085),
    (-0.28, 0.24, 0.89, 0.08),
    (0.10, -0.36, 0.88, 0.085),
    (-0.34, -0.18, 0.87, 0.075),
    (0.38, -0.22, 0.83, 0.07),
]
for sx, sy, sz, sr in spots:
    add_uv_sphere(bm, (sx, sy, sz), (sr, sr, sr * 0.65), segs=8, rings=6, mat_idx=2)
finalize_mesh(obj, bm, [m_shroom_stem, m_shroom_red, m_petal_w])

# ---------------------------------------------------------------------------
# 4. Prop_Snowman (Snowy): chubby mini snowman with carrot nose & red scarf!
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Snowman")
bm = bmesh.new()
# Lower & upper snowball
add_uv_sphere(bm, (0.0, 0.0, 0.28), (0.32, 0.32, 0.29), segs=14, rings=10, mat_idx=0)
add_uv_sphere(bm, (0.0, 0.0, 0.68), (0.23, 0.23, 0.22), segs=14, rings=10, mat_idx=0)
# Red cozy scarf ring + hanging tail
add_uv_sphere(bm, (0.0, 0.0, 0.50), (0.24, 0.24, 0.065), segs=14, rings=6, mat_idx=1)
add_uv_sphere(bm, (0.16, -0.16, 0.39), (0.06, 0.045, 0.12), segs=8, rings=6, mat_idx=1)
# Carrot nose pointing -Y (forward toward camera!)
add_cone(bm, (0.0, -0.28, 0.68), 0.045, 0.008, 0.18, segs=8, rot_euler=(math.pi * 0.5, 0.0, 0.0), mat_idx=2)
# Coal eyes & 2 buttons
for sx in (-0.08, 0.08):
    add_uv_sphere(bm, (sx, -0.20, 0.74), (0.028, 0.028, 0.028), segs=8, rings=6, mat_idx=3)
for bz in (0.36, 0.22):
    add_uv_sphere(bm, (0.0, -0.30, bz), (0.030, 0.026, 0.030), segs=8, rings=6, mat_idx=3)
finalize_mesh(obj, bm, [m_snow, m_scarf, m_carrot, m_coal])

# ---------------------------------------------------------------------------
# 5. Prop_Lantern (Night): cozy forest lantern with glowing warm amber core!
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Lantern")
bm = bmesh.new()
# Wooden base & pointed roof
add_cone(bm, (0.0, 0.0, 0.06), 0.24, 0.21, 0.12, segs=8, mat_idx=0)
add_cone(bm, (0.0, 0.0, 0.56), 0.28, 0.06, 0.22, segs=8, mat_idx=0)
add_uv_sphere(bm, (0.0, 0.0, 0.68), (0.055, 0.055, 0.055), segs=8, rings=6, mat_idx=0)
# 4 corner posts
for k in range(4):
    a = math.pi * 0.25 + k * math.pi * 0.5
    add_cone(bm, (math.cos(a) * 0.17, math.sin(a) * 0.17, 0.29), 0.024, 0.024, 0.36, segs=6, mat_idx=0)
# Warm glowing amber lantern glass core
add_uv_sphere(bm, (0.0, 0.0, 0.29), (0.145, 0.145, 0.175), segs=12, rings=8, mat_idx=1)
finalize_mesh(obj, bm, [m_wood, m_glow])

# ---------------------------------------------------------------------------
# 6. Prop_Sakura (Sakura): rounded garden stone + tiny blooming sakura branch!
# ---------------------------------------------------------------------------
obj, _ = new_prop("Prop_Sakura")
bm = bmesh.new()
# Rounded Zen garden stone
add_uv_sphere(bm, (0.0, 0.0, 0.14), (0.34, 0.28, 0.16), segs=14, rings=8, mat_idx=0)
# Little dark wood branch arching gracefully up
add_cone(bm, (0.02, 0.0, 0.36), 0.042, 0.024, 0.44, segs=8, rot_euler=(0.18, 0.28, 0.0), mat_idx=1)
add_cone(bm, (0.14, -0.05, 0.52), 0.022, 0.012, 0.24, segs=6, rot_euler=(-0.20, 0.65, 0.0), mat_idx=1)
# Cluster of plush pink sakura blossoms!
blossoms = [
    (0.08, -0.04, 0.58, 0.11),
    (0.22, -0.08, 0.60, 0.10),
    (-0.04, 0.04, 0.48, 0.09),
    (0.16, 0.06, 0.46, 0.085),
    (0.02, -0.10, 0.42, 0.08),
]
for bx, by, bz, br in blossoms:
    add_uv_sphere(bm, (bx, by, bz), (br * 0.45, br * 0.45, br * 0.45), segs=8, rings=6, mat_idx=3)
    for k in range(5):
        a = 2.0 * math.pi * k / 5.0
        add_uv_sphere(
            bm,
            (bx + math.cos(a) * br * 0.72, by + math.sin(a) * br * 0.72, bz),
            (br * 0.56, br * 0.44, br * 0.32),
            segs=8,
            rings=5,
            mat_idx=2,
        )
finalize_mesh(obj, bm, [m_stone, m_wood, m_sakura, m_sakura_core])

bpy.ops.export_scene.gltf(
    filepath=OUT_GLB,
    export_format="GLB",
    export_apply=True,
    export_materials="EXPORT",
    export_yup=True,
)
print(f"[build_weather_props] DONE -> {OUT_GLB} ({os.path.getsize(OUT_GLB)} bytes)")
