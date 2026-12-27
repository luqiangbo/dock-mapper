//! D3D11 GPU skinning, four-sample edges and pose-dependent projected soft shadows.
use super::{
    ball::BALL_RADIUS,
    camera,
    engine::{Action, Pose},
    model::{self, Animator, Model, Vertex},
};
use glam::{Mat4, Quat, Vec3};
use std::{ffi::c_void, mem::size_of, sync::Arc};
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::D3DCompile, *},
        Direct3D11::*,
        Dxgi::{Common::*, IDXGISwapChain1},
    },
    core::{PCSTR, s},
};
type Result<T> = std::result::Result<T, String>;
fn err(e: windows::core::Error) -> String {
    format!("小狗三维呈现失败：{e}")
}
const SHADER: &str = r#"
cbuffer Frame : register(b0) {
    column_major float4x4 bones[64];
    float4 view; // heading, width, height, model scale
    float4 features; // eye opening, ground anchor x/y, contact shadow scale
    float4 cameraBasis; // elevation sin/cos, depth scale, weather (0=none,1=sun,2=rain,3=snow,4=night,5=sakura)
    float4 drawPass; // shadow/mode, offset x/clock, offset z/opacity, opacity
};
Texture2D baseTex : register(t0);
SamplerState linSamp : register(s0);
struct V {float3 p:POSITION;float3 n:NORMAL;float4 c:COLOR;uint4 j:BLENDINDICES;float4 w:BLENDWEIGHT;float2 eye:TEXCOORD0;float2 uv:TEXCOORD1;};
struct P {float4 p:SV_POSITION;float3 n:NORMAL;float4 c:COLOR;float h:TEXCOORD0;float2 uv:TEXCOORD1;};
struct B {float4 p:SV_POSITION;float2 uv:TEXCOORD0;};
struct W {float4 p:SV_POSITION;float2 uv:TEXCOORD0;float alpha:TEXCOORD1;float kind:TEXCOORD2;};
float3 turn(float3 p) {float c=cos(view.x),s=sin(view.x);return float3(c*p.x+s*p.z,p.y,-s*p.x+c*p.z);}
float hash11(float p) { p = frac(p * 0.1031); p *= p + 33.33; p *= p + p; return frac(p); }
P vs(V v) {
    if(v.eye.x>0.5) v.p.y=lerp(v.eye.y,v.p.y,features.x);
    float4 p=0;float3 n=0;
    [unroll] for(uint k=0;k<4;k++){p+=mul(bones[v.j[k]],float4(v.p,1))*v.w[k];n+=mul((float3x3)bones[v.j[k]],v.n)*v.w[k];}
    float3 q=turn(p.xyz);n=turn(n);
    if(drawPass.x>0.5) {
        int wt = (int)round(cameraBasis.w);
        // Sunny casts longer crisp shadow; rainy diffuses shorter; key light comes from (-0.45, 0.85, +0.5).
        float sx = (wt == 0 || wt == 1 || wt == 5) ? 0.42 : (wt == 2 ? 0.22 : (wt == 3 ? 0.30 : 0.38));
        float sz = (wt == 0 || wt == 1 || wt == 5) ? -0.36 : (wt == 2 ? -0.18 : (wt == 3 ? -0.26 : -0.32));
        float h=max(0,q.y);
        q.x+=h*sx+drawPass.y*(0.24+h*0.32);
        q.z+=h*sz+drawPass.z*(0.24+h*0.32);
        q.y=0.003;
    }
    float x=q.x*view.w;float y=(q.y*cameraBasis.y-q.z*cameraBasis.x)*view.w;
    P o;o.p=float4((x+features.y-view.y/2)*2/view.y, (y+view.z/2-features.z)*2/view.z, 0.5-(q.z*cameraBasis.y+q.y*cameraBasis.x)*cameraBasis.z,1);
    o.n=n;o.c=v.c;o.h=max(0,p.y);o.uv=v.uv;return o;
}
float4 ps(P p):SV_TARGET {
    int wt = (int)round(cameraBasis.w);
    if(drawPass.x>0.5) {
        float a=drawPass.w*exp(-p.h*0.075);
        float3 scol = (wt == 4) ? float3(0.05,0.06,0.13)
                    : (wt == 3) ? float3(0.14,0.18,0.26)
                    : float3(0.10,0.085,0.075);
        return float4(scol*a,a);
    }
    float3 n=normalize(p.n);
    float key=max(0,dot(n,normalize(float3(-0.45,0.85,0.5))));
    float fill=max(0,dot(n,normalize(float3(0.7,0.3,-0.4))));
    float rim=pow(1.0-saturate(abs(n.z)),2.4);
    float3 tint = (wt == 0) ? float3(1.02,1.00,0.98)
                : (wt == 1) ? float3(1.06,1.00,0.92)
                : (wt == 2) ? float3(0.84,0.90,0.98)
                : (wt == 3) ? float3(0.95,0.99,1.06)
                : (wt == 5) ? float3(1.06,0.96,0.99)
                : float3(0.68,0.78,0.98);
    float3 rimCol = (wt == 0) ? float3(0.12,0.10,0.08)
                  : (wt == 1) ? float3(0.16,0.11,0.05)
                  : (wt == 2) ? float3(0.08,0.11,0.16)
                  : (wt == 3) ? float3(0.14,0.18,0.24)
                  : (wt == 5) ? float3(0.22,0.12,0.16)
                  : float3(0.12,0.18,0.30);
    float baseAmb = (wt == 4) ? 0.38 : (wt == 2 ? 0.48 : 0.50);
    float4 texSample = baseTex.Sample(linSamp, p.uv);
    float3 albedo = p.c.rgb * pow(saturate(texSample.rgb), 2.2);
    float3 litColor=albedo*tint*(baseAmb+0.62*key+0.12*fill)+rimCol*rim*0.55;
    // Night (wt == 4): warm glowing lantern point-light illuminating the fox from the left!
    if (wt == 4) {
        float lanternDot = max(0, dot(n, normalize(float3(-0.85, 0.35, -0.20))));
        litColor += albedo * float3(1.0, 0.66, 0.24) * (0.16 + 0.46 * lanternDot);
    }
    // Emissive lantern core boost (drawPass.z > 0.5 marks self-lit prop)
    if (drawPass.z > 0.5) {
        litColor += albedo * float3(0.45, 0.32, 0.10);
    }
    float outA = (drawPass.w > 0.001) ? drawPass.w : texSample.a;
    return float4(pow(saturate(litColor),1/2.2)*outA,outA);
}
B blob_vs(uint id : SV_VertexID) {
    float2 corner = float2((id & 1) ? 1.0 : -1.0, (id & 2) ? 1.0 : -1.0);
    int wt = (int)round(cameraBasis.w);
    float s = max(features.w, 0.5);
    // Rain puddles (wt==2) and snow ground patches (wt==3) extend wider around the dog's feet.
    float rx = (wt == 2) ? 2.15 : (wt == 3 ? 2.45 : 1.28);
    float rz = (wt == 2) ? 2.55 : (wt == 3 ? 2.85 : 1.92);
    float3 local = float3(corner.x * rx * s + drawPass.y, 0.002, corner.y * rz * s + drawPass.z);
    float3 q = turn(local);
    float x = q.x * view.w;
    float y = (q.y * cameraBasis.y - q.z * cameraBasis.x) * view.w;
    B o;
    o.p = float4((x + features.y - view.y / 2) * 2 / view.y, (y + view.z / 2 - features.z) * 2 / view.z, 0.52, 1);
    o.uv = corner;
    return o;
}
float4 blob_ps(B b) : SV_TARGET {
    int wt = (int)round(cameraBasis.w);
    float r2 = dot(b.uv, b.uv);
    if (r2 >= 1.0) discard;
    float ang = atan2(b.uv.y, b.uv.x);
    float r = sqrt(r2);
    if (wt == 2) {
        // Organic wet puddle with sky sheen + 3 staggered raindrop ripple rings + soft dog AO.
        float wobble = 0.84 + 0.09 * sin(ang * 3.0 + 0.7) + 0.06 * cos(ang * 5.0 - 0.4);
        float puddle = smoothstep(wobble, wobble - 0.24, r);
        float ao = exp(-r2 * 5.5) * drawPass.w;
        float sheen = puddle * (0.20 + 0.10 * smoothstep(-0.6, 0.8, -b.uv.y));
        float3 col = float3(0.28, 0.40, 0.56) * sheen + float3(0.06, 0.07, 0.10) * ao;
        float a = saturate(sheen * 0.85 + ao);
        float t0 = frac(drawPass.x * 0.95);
        float t1 = frac(drawPass.x * 0.78 + 0.37);
        float t2 = frac(drawPass.x * 1.12 + 0.71);
        float r0 = length(b.uv - float2(0.22, -0.18));
        float r1 = length(b.uv - float2(-0.30, 0.20));
        float r2d = length(b.uv - float2(0.08, 0.28));
        float ring = exp(-pow((r0 - t0 * 0.48) * 22.0, 2.0)) * (1.0 - t0) * 0.36
                   + exp(-pow((r1 - t1 * 0.44) * 22.0, 2.0)) * (1.0 - t1) * 0.32
                   + exp(-pow((r2d - t2 * 0.40) * 22.0, 2.0)) * (1.0 - t2) * 0.28;
        ring *= puddle;
        col += float3(0.78, 0.90, 1.0) * ring;
        a = saturate(a + ring);
        return float4(col, a);
    }
    if (wt == 3) {
        // Soft powdery snow ground patch beneath the dog + cool contact shadow.
        float wobble = 0.88 + 0.07 * sin(ang * 3.0 - 0.5) + 0.05 * cos(ang * 4.0 + 1.1);
        float snow = smoothstep(wobble, wobble - 0.30, r) * 0.58;
        float ao = exp(-r2 * 6.2) * drawPass.w;
        float3 snowCol = float3(0.93, 0.96, 1.0) * snow;
        float3 col = snowCol * (1.0 - ao * 0.85) + float3(0.16, 0.22, 0.34) * ao * 0.75;
        float a = saturate(snow + ao * 0.65);
        return float4(col, a);
    }
    float falloff = exp(-r2 * 3.0) * (1.0 - r2);
    float a = drawPass.w * falloff;
    float3 scol = (wt == 4) ? float3(0.04, 0.05, 0.11) : float3(0.09, 0.075, 0.065);
    return float4(scol * a, a);
}
W footprint_vs(uint id : SV_VertexID) {
    // 16 snow paw-prints packed into bones[0..3] columns: (rel_x, rel_z, alpha, yaw).
    uint pid = id / 6;
    uint cid = id % 6;
    float2 q = float2(
        (cid == 1 || cid == 2 || cid == 4) ? 1.0 : -1.0,
        (cid == 2 || cid == 4 || cid == 5) ? 1.0 : -1.0
    );
    uint m = pid / 4;
    uint col = pid % 4;
    float4 fp = float4(bones[m][0][col], bones[m][1][col], bones[m][2][col], bones[m][3][col]);
    float sc = 0.24;
    float c = cos(fp.w), s = sin(fp.w);
    float2 rq = float2(c * q.x - s * q.y, s * q.x + c * q.y) * sc;
    // fp.xy is already in ground-world space relative to dog's anchor (after heading).
    float3 world = float3(fp.x + rq.x, 0.004, fp.y + rq.y);
    float x = world.x * view.w;
    float y = (world.y * cameraBasis.y - world.z * cameraBasis.x) * view.w;
    W o;
    o.p = float4((x + features.y - view.y / 2) * 2 / view.y, (y + view.z / 2 - features.z) * 2 / view.z, 0.51, 1);
    o.uv = q;
    o.alpha = fp.z;
    o.kind = 0.0;
    return o;
}
float4 footprint_ps(W w) : SV_TARGET {
    if (w.alpha <= 0.01) discard;
    // Cute indented dog paw print: main pad + 3 toe pads pressed into the snow!
    float mainPad = exp(-dot(w.uv - float2(0.0, -0.22), w.uv - float2(0.0, -0.22)) * 7.5);
    float t1 = exp(-dot(w.uv - float2(-0.42, 0.28), w.uv - float2(-0.42, 0.28)) * 18.0);
    float t2 = exp(-dot(w.uv - float2(0.0, 0.44), w.uv - float2(0.0, 0.44)) * 18.0);
    float t3 = exp(-dot(w.uv - float2(0.42, 0.28), w.uv - float2(0.42, 0.28)) * 18.0);
    float mask = saturate(mainPad + t1 + t2 + t3);
    float a = w.alpha * mask * 0.46;
    float3 col = float3(0.42, 0.52, 0.68) * a;
    return float4(col, a);
}
W weather_vs(uint id : SV_VertexID) {
    uint pid = id / 6;
    uint cid = id % 6;
    float2 q = float2(
        (cid == 1 || cid == 2 || cid == 4) ? 1.0 : -1.0,
        (cid == 2 || cid == 4 || cid == 5) ? 1.0 : -1.0
    );
    int wt = (int)round(cameraBasis.w);
    float time = drawPass.y;
    float h0 = hash11(pid * 1.37 + 0.19);
    float h1 = hash11(pid * 2.91 + 0.73);
    float h2 = hash11(pid * 4.13 + 0.41);
    float spanX = 68.0 * (view.w / 23.0);
    float spanY = 66.0 * (view.w / 23.0);
    float2 offset = float2(0.0, 0.0);
    float2 size = float2(0.0, 0.0);
    float alpha = 0.0;
    if (wt == 1 && pid < 6) {
        // Soft sunlit dust/pollen motes.
        float ph = time * (0.45 + h0 * 0.35) + h1 * 6.283;
        offset = float2((h0 - 0.5) * spanX * 1.5 + sin(ph) * 6.0, -24.0 + (h1 - 0.5) * spanY * 0.9 + cos(ph * 0.8) * 5.0);
        size = float2(1.8, 1.8) * (view.w / 23.0);
        alpha = (0.18 + 0.20 * sin(ph * 1.7)) * (0.6 + 0.4 * h2);
    } else if (wt == 2 && pid < 28) {
        // Slanted rain streaks falling quickly around the dog.
        float fall = frac(h1 + time * (1.55 + h2 * 0.55));
        float rx = (h0 - 0.5) * spanX * 1.7 - (fall - 0.5) * 14.0;
        float ry = -spanY * 1.05 + fall * spanY * 1.35;
        offset = float2(rx, ry);
        size = float2(0.95, 7.5 + h2 * 4.0) * (view.w / 23.0);
        q = float2(q.x - q.y * 0.22, q.y);
        alpha = sin(fall * 3.14159) * (0.34 + 0.22 * h2);
    } else if (wt == 3 && pid < 28) {
        // Drifting snowflakes with gentle horizontal sway.
        float fall = frac(h1 + time * (0.22 + h2 * 0.14));
        float sway = sin(time * (1.4 + h0 * 1.2) + h2 * 6.283) * (6.0 + h2 * 5.0);
        offset = float2((h0 - 0.5) * spanX * 1.7 + sway, -spanY * 1.05 + fall * spanY * 1.35);
        float r = (1.6 + h2 * 1.8) * (view.w / 23.0);
        size = float2(r, r);
        alpha = sin(fall * 3.14159) * (0.55 + 0.35 * h0);
    } else if (wt == 4 && pid < 14) {
        // Twinkling warm fireflies drifting around the fox & lantern.
        float ph = time * (0.7 + h0 * 0.5) + h1 * 6.283;
        offset = float2((h0 - 0.5) * spanX * 1.6 + sin(ph) * 8.0, -34.0 + (h1 - 0.5) * spanY * 0.85 + cos(ph * 1.2) * 5.0);
        float r = (1.9 + h2 * 1.3) * (view.w / 23.0);
        size = float2(r, r);
        alpha = saturate(0.25 + 0.55 * sin(ph * 2.1 + h2 * 4.0));
    } else if (wt == 5 && pid < 24) {
        // Fluttering pink sakura petals drifting gracefully on the spring breeze!
        float fall = frac(h1 + time * (0.20 + h2 * 0.12));
        float sway = sin(time * (1.8 + h0 * 1.1) + h2 * 6.283) * (10.0 + h2 * 6.0);
        float rx = (h0 - 0.5) * spanX * 1.8 + sway + (fall - 0.5) * 18.0;
        float ry = -spanY * 1.05 + fall * spanY * 1.35;
        offset = float2(rx, ry);
        float spin = time * (2.2 + h0 * 1.8) + h2 * 6.283;
        float cs = cos(spin), sn = sin(spin);
        q = float2(cs * q.x - sn * q.y, sn * q.x + cs * q.y);
        float r = (2.3 + h2 * 1.5) * (view.w / 23.0);
        size = float2(r * 1.25, r * 0.72);
        alpha = sin(fall * 3.14159) * (0.68 + 0.28 * h0);
    }
    float2 pxPos = features.yz + offset + q * size;
    W o;
    o.p = float4((pxPos.x - view.y / 2) * 2 / view.y, (view.z / 2 - pxPos.y) * 2 / view.z, 0.1, 1);
    o.uv = q;
    o.alpha = alpha;
    o.kind = cameraBasis.w;
    return o;
}
float4 weather_ps(W w) : SV_TARGET {
    if (w.alpha <= 0.005) discard;
    int wt = (int)round(w.kind);
    float mask = 0.0;
    float3 col = float3(1.0, 1.0, 1.0);
    if (wt == 2) {
        mask = saturate(1.0 - abs(w.uv.x) * 1.35) * saturate(1.0 - abs(w.uv.y) * 0.7);
        col = float3(0.76, 0.88, 1.0);
    } else if (wt == 3) {
        float r2 = dot(w.uv, w.uv);
        mask = exp(-r2 * 3.0) * saturate(1.0 - r2);
        col = float3(0.96, 0.99, 1.0);
    } else if (wt == 4) {
        float r2 = dot(w.uv, w.uv);
        mask = exp(-r2 * 3.2) * saturate(1.0 - r2);
        col = float3(1.0, 0.92, 0.64);
    } else if (wt == 5) {
        float r2 = dot(w.uv, w.uv);
        mask = smoothstep(1.0, 0.25, r2);
        col = lerp(float3(1.0, 0.72, 0.82), float3(1.0, 0.90, 0.94), saturate(w.uv.x * 0.5 + 0.5));
    } else {
        float r2 = dot(w.uv, w.uv);
        mask = exp(-r2 * 3.0) * saturate(1.0 - r2);
        col = float3(1.0, 0.93, 0.70);
    }
    float a = w.alpha * mask;
    return float4(col * a, a);
}
"#;
fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    unsafe {
        let mut code = None;
        let mut errors = None;
        if let Err(e) = D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            None,
            None,
            None,
            entry,
            target,
            1 << 15,
            0,
            &mut code,
            Some(&mut errors),
        ) {
            let detail = errors
                .map(|b| {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        b.GetBufferPointer().cast(),
                        b.GetBufferSize(),
                    ))
                    .into_owned()
                })
                .unwrap_or_else(|| e.to_string());
            return Err(format!("小狗着色器编译失败：{detail}"));
        }
        let code = code.ok_or("小狗着色器字节码为空")?;
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize())
                .to_vec(),
        )
    }
}
#[repr(C)]
struct Frame {
    bones: [[f32; 16]; model::MAX_JOINTS],
    view: [f32; 4],
    features: [f32; 4],
    camera: [f32; 4],
    pass: [f32; 4],
}
struct PropMesh {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    count: u32,
}

#[derive(Default)]
struct WeatherProps {
    daisy: Option<PropMesh>,
    butterfly: Option<PropMesh>,
    mushroom: Option<PropMesh>,
    snowman: Option<PropMesh>,
    lantern: Option<PropMesh>,
    sakura: Option<PropMesh>,
}

const WEATHER_PROPS_GLB: &[u8] =
    include_bytes!("../../../../resources/desktop-pet/fox/WeatherProps.glb");

fn load_weather_props(device: &ID3D11Device) -> WeatherProps {
    let mut out = WeatherProps::default();
    let Ok(gltf) = gltf::Gltf::from_slice(WEATHER_PROPS_GLB) else {
        return out;
    };
    let Some(blob) = gltf.blob.as_deref() else {
        return out;
    };
    for mesh in gltf.meshes() {
        let name = mesh.name().unwrap_or("");
        let mut verts = Vec::<Vertex>::new();
        let mut inds = Vec::<u32>::new();
        for prim in mesh.primitives() {
            let reader = prim.reader(|_| Some(blob));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let normals: Vec<[f32; 3]> = reader
                .read_normals()
                .map(|it| it.collect())
                .unwrap_or_default();
            let base_col = prim.material().pbr_metallic_roughness().base_color_factor();
            let base_idx = verts.len() as u32;
            for (i, pos) in positions.enumerate() {
                let n = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                verts.push(Vertex {
                    position: pos,
                    normal: n,
                    color: base_col,
                    joints: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    eye: [0.0, 0.0],
                    uv: [0.5, 0.5],
                });
            }
            if let Some(read_idx) = reader.read_indices() {
                for idx in read_idx.into_u32() {
                    inds.push(base_idx + idx);
                }
            }
        }
        if verts.is_empty() || inds.is_empty() {
            continue;
        }
        let (Ok(vb), Ok(ib)) = (
            buffer(device, &verts, D3D11_BIND_VERTEX_BUFFER),
            buffer(device, &inds, D3D11_BIND_INDEX_BUFFER),
        ) else {
            continue;
        };
        let pm = PropMesh {
            vb,
            ib,
            count: inds.len() as u32,
        };
        match name {
            "Prop_Daisy" => out.daisy = Some(pm),
            "Prop_Butterfly" => out.butterfly = Some(pm),
            "Prop_Mushroom" => out.mushroom = Some(pm),
            "Prop_Snowman" => out.snowman = Some(pm),
            "Prop_Lantern" => out.lantern = Some(pm),
            "Prop_Sakura" => out.sakura = Some(pm),
            _ => {}
        }
    }
    out
}

pub struct MeshGpu {
    context: ID3D11DeviceContext,
    vertices: ID3D11Buffer,
    indices: ID3D11Buffer,
    ball_vertices: ID3D11Buffer,
    ball_indices: ID3D11Buffer,
    ball_count: u32,
    weather_props: WeatherProps,
    constants: ID3D11Buffer,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    blob_vs: ID3D11VertexShader,
    blob_ps: ID3D11PixelShader,
    weather_vs: ID3D11VertexShader,
    weather_ps: ID3D11PixelShader,
    footprint_vs: ID3D11VertexShader,
    footprint_ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    raster: ID3D11RasterizerState,
    blend: ID3D11BlendState,
    depth: ID3D11DepthStencilState,
    shadow_depth: ID3D11DepthStencilState,
    base_srv: ID3D11ShaderResourceView,
    white_srv: ID3D11ShaderResourceView,
    sampler: ID3D11SamplerState,
    pub animator: Animator,
    count: u32,
    /// Snow paw-print ring buffer: (world_x, world_z, birth_clock, yaw).
    footprints: Vec<[f32; 4]>,
    last_print_pos: [[f32; 2]; 4],
    /// World-anchored stationary weather prop state so props stay nailed to the desktop
    /// when the fox runs away (never dragged along!), then gently sprout at the new rest spot.
    prop_anchor: Option<[f32; 2]>,
    prop_weather: u8,
    prop_scale: f32,
    prop_still_time: f32,
    prop_last_clock: f32,
    /// World-space 3D spring-lagged butterfly position (flaps behind the fox when running!).
    bfly_world: Option<Vec3>,
}
pub struct Target {
    color: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    depth: ID3D11DepthStencilView,
    width: u32,
    height: u32,
}
#[cfg(test)]
impl Target {
    /// Low-frequency visual export only. Production animation never reads back a frame.
    pub(super) fn export(
        &self,
        device: &ID3D11Device,
        composited: Option<&ID3D11Texture2D>,
    ) -> Result<image::RgbaImage> {
        unsafe {
            let ctx = device.GetImmediateContext().map_err(err)?;
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let mut resolved = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut resolved))
                .map_err(err)?;
            let resolved = resolved.ok_or("导出纹理为空")?;
            if let Some(color) = composited {
                ctx.CopyResource(&resolved, color);
            } else {
                ctx.ResolveSubresource(&resolved, 0, &self.color, 0, desc.Format);
            }
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .map_err(err)?;
            let staging = staging.ok_or("导出暂存纹理为空")?;
            ctx.CopyResource(&staging, &resolved);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .map_err(err)?;
            let mut image = image::RgbaImage::new(self.width, self.height);
            for y in 0..self.height {
                let row = std::slice::from_raw_parts(
                    (map.pData as *const u8).add(y as usize * map.RowPitch as usize),
                    self.width as usize * 4,
                );
                image.as_mut()[y as usize * self.width as usize * 4
                    ..(y + 1) as usize * self.width as usize * 4]
                    .copy_from_slice(row);
            }
            ctx.Unmap(&staging, 0);
            Ok(image)
        }
    }
}
fn buffer<T>(device: &ID3D11Device, data: &[T], bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    unsafe {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of_val(data) as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            ..Default::default()
        };
        let mut b = None;
        device
            .CreateBuffer(&desc, Some(&initial), Some(&mut b))
            .map_err(err)?;
        b.ok_or("小狗 GPU 缓冲为空".into())
    }
}
fn uv_sphere(radius: f32) -> (Vec<Vertex>, Vec<u32>) {
    let stacks = 12u32;
    let slices = 18u32;
    let mut verts = Vec::with_capacity(((stacks + 1) * (slices + 1)) as usize);
    let mut idx = Vec::with_capacity((stacks * slices * 6) as usize);
    for i in 0..=stacks {
        let v = i as f32 / stacks as f32;
        let phi = v * std::f32::consts::PI;
        let (sp, cp) = phi.sin_cos();
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * std::f32::consts::TAU;
            let (st, ct) = theta.sin_cos();
            let n = [sp * ct, cp, sp * st];
            let p = [n[0] * radius, n[1] * radius, n[2] * radius];
            // Alternating warm coral-orange and cream-white beach/tennis stripes so spin is readable.
            let stripe = ((j / 3) % 2 == 0) ^ (i == 0 || i == stacks);
            let color = if stripe {
                [0.96, 0.46, 0.22, 1.0]
            } else {
                [1.0, 0.90, 0.70, 1.0]
            };
            verts.push(Vertex {
                position: p,
                normal: n,
                color,
                joints: [0, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
                eye: [0.0, 0.0],
                uv: [u, v],
            });
        }
    }
    for i in 0..stacks {
        for j in 0..slices {
            let a = i * (slices + 1) + j;
            let b = a + slices + 1;
            idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    (verts, idx)
}
impl MeshGpu {
    pub fn new(device: &ID3D11Device, model: Arc<Model>) -> Result<Self> {
        unsafe {
            let context = device.GetImmediateContext().map_err(err)?;
            let vcode = compile(s!("vs"), s!("vs_5_0"))?;
            let pcode = compile(s!("ps"), s!("ps_5_0"))?;
            let blob_vcode = compile(s!("blob_vs"), s!("vs_5_0"))?;
            let blob_pcode = compile(s!("blob_ps"), s!("ps_5_0"))?;
            let weather_vcode = compile(s!("weather_vs"), s!("vs_5_0"))?;
            let weather_pcode = compile(s!("weather_ps"), s!("ps_5_0"))?;
            let fp_vcode = compile(s!("footprint_vs"), s!("vs_5_0"))?;
            let fp_pcode = compile(s!("footprint_ps"), s!("ps_5_0"))?;
            let mut vs = None;
            let mut ps = None;
            let mut blob_vs = None;
            let mut blob_ps = None;
            let mut weather_vs = None;
            let mut weather_ps = None;
            let mut footprint_vs = None;
            let mut footprint_ps = None;
            device
                .CreateVertexShader(&vcode, None, Some(&mut vs))
                .map_err(err)?;
            device
                .CreatePixelShader(&pcode, None, Some(&mut ps))
                .map_err(err)?;
            device
                .CreateVertexShader(&blob_vcode, None, Some(&mut blob_vs))
                .map_err(err)?;
            device
                .CreatePixelShader(&blob_pcode, None, Some(&mut blob_ps))
                .map_err(err)?;
            device
                .CreateVertexShader(&weather_vcode, None, Some(&mut weather_vs))
                .map_err(err)?;
            device
                .CreatePixelShader(&weather_pcode, None, Some(&mut weather_ps))
                .map_err(err)?;
            device
                .CreateVertexShader(&fp_vcode, None, Some(&mut footprint_vs))
                .map_err(err)?;
            device
                .CreatePixelShader(&fp_pcode, None, Some(&mut footprint_ps))
                .map_err(err)?;
            let fields = [
                (s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0),
                (s!("NORMAL"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 12),
                (s!("COLOR"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 24),
                (s!("BLENDINDICES"), 0, DXGI_FORMAT_R32G32B32A32_UINT, 40),
                (s!("BLENDWEIGHT"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 56),
                (s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32_FLOAT, 72),
                (s!("TEXCOORD"), 1, DXGI_FORMAT_R32G32_FLOAT, 80),
            ];
            let desc = fields.map(|(name, idx, format, offset)| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                SemanticIndex: idx,
                Format: format,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            });
            let mut layout = None;
            device
                .CreateInputLayout(&desc, &vcode, Some(&mut layout))
                .map_err(err)?;
            let mut raster = None;
            device
                .CreateRasterizerState(
                    &D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: D3D11_CULL_NONE,
                        DepthClipEnable: true.into(),
                        MultisampleEnable: true.into(),
                        ..Default::default()
                    },
                    Some(&mut raster),
                )
                .map_err(err)?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device
                .CreateBlendState(&bd, Some(&mut blend))
                .map_err(err)?;
            let mut depth = None;
            device
                .CreateDepthStencilState(
                    &D3D11_DEPTH_STENCIL_DESC {
                        DepthEnable: true.into(),
                        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
                        DepthFunc: D3D11_COMPARISON_LESS,
                        ..Default::default()
                    },
                    Some(&mut depth),
                )
                .map_err(err)?;
            let face = D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: D3D11_STENCIL_OP_INCR_SAT,
                StencilFunc: D3D11_COMPARISON_EQUAL,
            };
            let mut shadow_depth = None;
            device
                .CreateDepthStencilState(
                    &D3D11_DEPTH_STENCIL_DESC {
                        DepthEnable: false.into(),
                        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                        DepthFunc: D3D11_COMPARISON_ALWAYS,
                        StencilEnable: true.into(),
                        StencilReadMask: 255,
                        StencilWriteMask: 255,
                        FrontFace: face,
                        BackFace: face,
                    },
                    Some(&mut shadow_depth),
                )
                .map_err(err)?;
            let upload_tex = |img: &image::RgbaImage| -> Result<ID3D11ShaderResourceView> {
                let tdesc = D3D11_TEXTURE2D_DESC {
                    Width: img.width().max(1),
                    Height: img.height().max(1),
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                };
                let init = D3D11_SUBRESOURCE_DATA {
                    pSysMem: img.as_raw().as_ptr().cast(),
                    SysMemPitch: img.width().max(1) * 4,
                    SysMemSlicePitch: 0,
                };
                let mut tex = None;
                device
                    .CreateTexture2D(&tdesc, Some(&init), Some(&mut tex))
                    .map_err(err)?;
                let tex = tex.ok_or("桌宠贴图纹理为空")?;
                let mut srv = None;
                device
                    .CreateShaderResourceView(&tex, None, Some(&mut srv))
                    .map_err(err)?;
                srv.ok_or("桌宠贴图视图为空".into())
            };
            let white_img = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
            let white_srv = upload_tex(&white_img)?;
            let base_srv = match &model.texture {
                Some(img) => upload_tex(img)?,
                None => white_srv.clone(),
            };
            let mut sampler = None;
            device
                .CreateSamplerState(
                    &D3D11_SAMPLER_DESC {
                        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                        AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                        AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
                        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
                        ComparisonFunc: D3D11_COMPARISON_NEVER,
                        MaxLOD: f32::MAX,
                        ..Default::default()
                    },
                    Some(&mut sampler),
                )
                .map_err(err)?;
            let vertices = buffer(device, &model.vertices, D3D11_BIND_VERTEX_BUFFER)?;
            let indices = buffer(device, &model.indices, D3D11_BIND_INDEX_BUFFER)?;
            let (bv, bi) = uv_sphere(BALL_RADIUS);
            let ball_vertices = buffer(device, &bv, D3D11_BIND_VERTEX_BUFFER)?;
            let ball_indices = buffer(device, &bi, D3D11_BIND_INDEX_BUFFER)?;
            let ball_count = bi.len() as u32;
            let weather_props = load_weather_props(device);
            let constants = buffer(
                device,
                &[Frame {
                    bones: [[0.0; 16]; 64],
                    view: [0.0; 4],
                    features: [0.0; 4],
                    camera: camera::GPU_BASIS,
                    pass: [0.0; 4],
                }],
                D3D11_BIND_CONSTANT_BUFFER,
            )?;
            Ok(Self {
                context,
                vertices,
                indices,
                ball_vertices,
                ball_indices,
                ball_count,
                weather_props,
                constants,
                vs: vs.ok_or("小狗顶点着色器为空")?,
                ps: ps.ok_or("小狗像素着色器为空")?,
                blob_vs: blob_vs.ok_or("小狗接触阴影顶点着色器为空")?,
                blob_ps: blob_ps.ok_or("小狗接触阴影像素着色器为空")?,
                weather_vs: weather_vs.ok_or("小狗天气顶点着色器为空")?,
                weather_ps: weather_ps.ok_or("小狗天气像素着色器为空")?,
                footprint_vs: footprint_vs.ok_or("小狗雪地脚印顶点着色器为空")?,
                footprint_ps: footprint_ps.ok_or("小狗雪地脚印像素着色器为空")?,
                layout: layout.ok_or("小狗顶点布局为空")?,
                raster: raster.ok_or("小狗光栅状态为空")?,
                blend: blend.ok_or("小狗混合状态为空")?,
                depth: depth.ok_or("小狗深度状态为空")?,
                shadow_depth: shadow_depth.ok_or("小狗阴影模板状态为空")?,
                base_srv,
                white_srv,
                sampler: sampler.ok_or("桌宠贴图采样器为空")?,
                count: model.indices.len() as u32,
                animator: Animator::new(model),
                footprints: Vec::with_capacity(16),
                last_print_pos: [[f32::NEG_INFINITY; 2]; 4],
                prop_anchor: None,
                prop_weather: 0,
                prop_scale: 0.0,
                prop_still_time: 0.0,
                prop_last_clock: 0.0,
                bfly_world: None,
            })
        }
    }
    fn target(device: &ID3D11Device, width: u32, height: u32) -> Result<Target> {
        unsafe {
            let levels = device
                .CheckMultisampleQualityLevels(DXGI_FORMAT_R8G8B8A8_UNORM, 4)
                .map_err(err)?;
            if levels == 0 {
                return Err("显卡不支持小狗所需的四采样抗锯齿".into());
            }
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 4,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut color = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut color))
                .map_err(err)?;
            let color = color.ok_or("小狗抗锯齿纹理为空")?;
            let mut rtv = None;
            device
                .CreateRenderTargetView(&color, None, Some(&mut rtv))
                .map_err(err)?;
            desc.Format = DXGI_FORMAT_D24_UNORM_S8_UINT;
            desc.BindFlags = D3D11_BIND_DEPTH_STENCIL.0 as u32;
            let mut z = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut z))
                .map_err(err)?;
            let z = z.ok_or("小狗深度纹理为空")?;
            let mut depth = None;
            device
                .CreateDepthStencilView(&z, None, Some(&mut depth))
                .map_err(err)?;
            Ok(Target {
                color,
                rtv: rtv.ok_or("小狗渲染视图为空")?,
                depth: depth.ok_or("小狗深度视图为空")?,
                width,
                height,
            })
        }
    }
    pub fn draw(
        &mut self,
        device: &ID3D11Device,
        chain: &IDXGISwapChain1,
        target: &mut Option<Target>,
        p: &Pose,
        w: u32,
        h: u32,
        scene_size: [f32; 2],
        anchor: [f32; 2],
        draw_ball: bool,
    ) -> Result<()> {
        unsafe {
            if target
                .as_ref()
                .is_none_or(|t| t.width != w || t.height != h)
            {
                *target = Some(Self::target(device, w, h)?);
            }
            let t = target.as_ref().ok_or("小狗绘图目标未初始化")?;
            let ctx = &self.context;
            let bones = self.animator.matrices(p);
            let blink_phase = p.clock.rem_euclid(4.7);
            let natural = if blink_phase < 0.16 {
                (1.0 - (blink_phase / 0.16 * std::f32::consts::PI).sin()).max(0.04)
            } else {
                1.0
            };
            let eye = super::motion::layer(p).eye;
            let blink = if eye < 0.99 { eye } else { natural };
            let layer = super::motion::layer(p);
            let blob_scale = (1.0 + layer.lie * 0.14 + layer.sit * 0.06 + layer.tuck * 0.05)
                .clamp(0.85, 1.25);
            let mut basis = camera::GPU_BASIS;
            basis[3] = p.weather.min(5) as f32;
            let mut frame = Frame {
                bones,
                view: [p.heading, scene_size[0], scene_size[1], 23.0],
                features: [blink, anchor[0], anchor[1], blob_scale],
                camera: basis,
                pass: [0.0; 4],
            };
            ctx.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), &t.depth);
            ctx.ClearRenderTargetView(&t.rtv, &[0.0; 4]);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            ctx.RSSetState(&self.raster);
            ctx.OMSetBlendState(&self.blend, None, u32::MAX);
            ctx.OMSetDepthStencilState(&self.depth, 0);
            // Ground contact ambient-occlusion ellipse beneath the dog.
            ctx.OMSetDepthStencilState(&self.shadow_depth, 0);
            ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_STENCIL.0, 1.0, 0);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.blob_vs, None);
            ctx.PSSetShader(&self.blob_ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            let blob_opacity = match p.weather {
                0 | 1 | 5 => 0.28 + layer.lie * 0.08 + layer.sit * 0.04,
                2 => 0.22 + layer.lie * 0.06 + layer.sit * 0.03,
                3 => 0.20 + layer.lie * 0.06 + layer.sit * 0.03,
                _ => 0.32 + layer.lie * 0.08 + layer.sit * 0.05,
            }
            .clamp(0.18, 0.42);
            let orbit_offset = layer.chase_orbit;
            frame.pass = [
                if p.weather == 2 {
                    p.clock
                } else {
                    1.0
                },
                orbit_offset.x,
                orbit_offset.z,
                blob_opacity,
            ];
            ctx.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&frame as *const Frame).cast::<c_void>(),
                0,
                0,
            );
            ctx.Draw(4, 0);
            // In Snowy weather (weather == 3), stamp & draw fading paw-prints in the snow!
            if p.weather == 3 {
                let root_x = p.ground_position[0] / 23.0;
                let root_z = p.ground_position[1] / 23.0;
                let (sh, ch) = p.heading.sin_cos();
                for (i, (local_pos, grounded)) in
                    self.animator.foot_contacts().into_iter().enumerate()
                {
                    if grounded {
                        let wx = root_x + ch * local_pos.x + sh * local_pos.z;
                        let wz = root_z - sh * local_pos.x + ch * local_pos.z;
                        let prev = self.last_print_pos[i];
                        if (wx - prev[0]).hypot(wz - prev[1]) > 0.34 {
                            self.last_print_pos[i] = [wx, wz];
                            if self.footprints.len() >= 16 {
                                self.footprints.remove(0);
                            }
                            self.footprints.push([wx, wz, p.clock, p.heading]);
                        }
                    }
                }
                self.footprints.retain(|fp| {
                    let age = p.clock - fp[2];
                    age >= 0.0 && age < 5.5
                });
                if !self.footprints.is_empty() {
                    let saved = [
                        frame.bones[0],
                        frame.bones[1],
                        frame.bones[2],
                        frame.bones[3],
                    ];
                    for m in 0..4 {
                        frame.bones[m] = [0.0; 16];
                    }
                    for (idx, fp) in self.footprints.iter().take(16).enumerate() {
                        let age = (p.clock - fp[2]).clamp(0.0, 5.5);
                        let alpha = (1.0 - age / 5.5).powf(1.4);
                        let m = idx / 4;
                        let col = idx % 4;
                        // Column-major packing: bones[m][col * 4 + row].
                        frame.bones[m][col * 4] = fp[0] - root_x;
                        frame.bones[m][col * 4 + 1] = fp[1] - root_z;
                        frame.bones[m][col * 4 + 2] = alpha;
                        frame.bones[m][col * 4 + 3] = fp[3];
                    }
                    ctx.UpdateSubresource(
                        &self.constants,
                        0,
                        None,
                        (&frame as *const Frame).cast::<c_void>(),
                        0,
                        0,
                    );
                    ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_STENCIL.0, 1.0, 0);
                    ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    ctx.VSSetShader(&self.footprint_vs, None);
                    ctx.PSSetShader(&self.footprint_ps, None);
                    ctx.Draw((self.footprints.len().min(16) * 6) as u32, 0);
                    for m in 0..4 {
                        frame.bones[m] = saved[m];
                    }
                }
            } else if !self.footprints.is_empty() {
                self.footprints.clear();
                self.last_print_pos = [[f32::NEG_INFINITY; 2]; 4];
            }
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.vertices.clone())),
                Some(&(size_of::<Vertex>() as u32)),
                Some(&0),
            );
            ctx.IASetIndexBuffer(&self.indices, DXGI_FORMAT_R32_UINT, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            // Stencil admits only one triangle per pixel/sample in each translucent shadow layer.
            for i in 0..9 {
                let angle = i as f32 * 2.399963;
                let radius = if i == 0 {
                    0.0
                } else {
                    0.12 + (i as f32 / 8.0) * 0.14
                };
                frame.pass = [
                    1.0,
                    angle.cos() * radius,
                    angle.sin() * radius,
                    if i == 0 { 0.13 } else { 0.032 },
                ];
                ctx.UpdateSubresource(
                    &self.constants,
                    0,
                    None,
                    (&frame as *const Frame).cast::<c_void>(),
                    0,
                    0,
                );
                ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_STENCIL.0, 1.0, 0);
                ctx.DrawIndexed(self.count, 0, 0);
            }
            // Cast 3D ground shadow for the ball BEFORE the dog mesh so paws stay cleanly above it.
            if draw_ball {
                if let Some(ball) = p.ball_3d.filter(|b| !b.carried && b.opacity > 0.01) {
                    let local_pos = Quat::from_rotation_y(-p.heading) * ball.pos;
                    let ball_mat =
                        Mat4::from_scale_rotation_translation(Vec3::ONE, ball.rot, local_pos);
                    let saved_bone0 = frame.bones[0];
                    frame.bones[0] = ball_mat.to_cols_array();
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(self.ball_vertices.clone())),
                        Some(&(size_of::<Vertex>() as u32)),
                        Some(&0),
                    );
                    ctx.IASetIndexBuffer(&self.ball_indices, DXGI_FORMAT_R32_UINT, 0);
                    ctx.OMSetDepthStencilState(&self.shadow_depth, 0);
                    ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_STENCIL.0, 1.0, 0);
                    frame.pass = [1.0, 0.0, 0.0, 0.24 * ball.opacity.clamp(0.0, 1.0)];
                    ctx.UpdateSubresource(
                        &self.constants,
                        0,
                        None,
                        (&frame as *const Frame).cast::<c_void>(),
                        0,
                        0,
                    );
                    ctx.DrawIndexed(self.ball_count, 0, 0);
                    frame.bones[0] = saved_bone0;
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(self.vertices.clone())),
                        Some(&(size_of::<Vertex>() as u32)),
                        Some(&0),
                    );
                    ctx.IASetIndexBuffer(&self.indices, DXGI_FORMAT_R32_UINT, 0);
                }
            }
            ctx.OMSetDepthStencilState(&self.depth, 0);
            ctx.PSSetShaderResources(0, Some(&[Some(self.base_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            frame.pass = [0.0; 4];
            ctx.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&frame as *const Frame).cast::<c_void>(),
                0,
                0,
            );
            ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            ctx.DrawIndexed(self.count, 0, 0);
            // Render the true 3D ball in the exact same depth buffer (zero clipping!).
            if draw_ball {
                if let Some(ball) = p.ball_3d.filter(|b| b.opacity > 0.01) {
                    let local_pos = if ball.carried {
                        self.animator.mouth_position()
                    } else {
                        Quat::from_rotation_y(-p.heading) * ball.pos
                    };
                    let ball_mat =
                        Mat4::from_scale_rotation_translation(Vec3::ONE, ball.rot, local_pos);
                    frame.bones[0] = ball_mat.to_cols_array();
                    ctx.PSSetShaderResources(0, Some(&[Some(self.white_srv.clone())]));
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(self.ball_vertices.clone())),
                        Some(&(size_of::<Vertex>() as u32)),
                        Some(&0),
                    );
                    ctx.IASetIndexBuffer(&self.ball_indices, DXGI_FORMAT_R32_UINT, 0);
                    ctx.OMSetDepthStencilState(&self.depth, 0);
                    frame.pass = [0.0, 0.0, 0.0, ball.opacity.clamp(0.0, 1.0)];
                    ctx.UpdateSubresource(
                        &self.constants,
                        0,
                        None,
                        (&frame as *const Frame).cast::<c_void>(),
                        0,
                        0,
                    );
                    ctx.DrawIndexed(self.ball_count, 0, 0);
                }
            }
            // Render Blender-authored 3D Weather Props with world-space anchoring (never dragged!)
            {
                let dt_prop = (p.clock - self.prop_last_clock).clamp(0.0, 0.1);
                self.prop_last_clock = p.clock;
                let root_x = p.ground_position[0] / 23.0;
                let root_z = p.ground_position[1] / 23.0;
                if self.prop_weather != p.weather {
                    self.prop_weather = p.weather;
                    self.prop_anchor = None;
                    self.prop_scale = 0.0;
                    self.prop_still_time = 0.25;
                    self.bfly_world = None;
                }
                let default_offset: Option<[f32; 2]> = match p.weather {
                    1 => Some([1.18, -0.38]),
                    2 => Some([-1.12, -0.32]),
                    3 => Some([1.14, -0.24]),
                    4 => Some([-1.08, -0.24]),
                    5 => Some([1.12, -0.34]),
                    _ => None,
                };
                if let Some([ox, oz]) = default_offset {
                    let is_still = p.motion < 0.14;
                    if is_still {
                        self.prop_still_time = (self.prop_still_time + dt_prop).min(2.0);
                    } else {
                        self.prop_still_time = 0.0;
                    }
                    // Plant a fresh world-anchored prop when the fox settles at a spot
                    if self.prop_anchor.is_none() && self.prop_still_time >= 0.22 {
                        self.prop_anchor = Some([root_x + ox, root_z + oz]);
                    }
                    let mut target_scale = 0.0_f32;
                    if let Some([ax, az]) = self.prop_anchor {
                        let dist = (ax - root_x).hypot(az - root_z);
                        // Keep prop nailed to desktop; smoothly shrink away once the fox runs past it!
                        if dist < 2.25 {
                            target_scale = ((2.25 - dist) / 0.65).clamp(0.0, 1.0);
                        } else {
                            target_scale = 0.0;
                        }
                    }
                    let rate = if target_scale > self.prop_scale { 7.5 } else { 9.5 };
                    self.prop_scale += (target_scale - self.prop_scale) * (1.0 - (-rate * dt_prop).exp());
                    if self.prop_scale < 0.02 && target_scale <= 0.01 {
                        self.prop_scale = 0.0;
                        self.prop_anchor = None;
                    }
                } else {
                    self.prop_anchor = None;
                    self.prop_scale = 0.0;
                }

                let inv_heading = Quat::from_rotation_y(-p.heading);
                let draw_prop = |prop: &PropMesh,
                                 rel_world_pos: Vec3,
                                 rot: Quat,
                                 scale: Vec3,
                                 emissive: f32,
                                 frame: &mut Frame| {
                    let local_pos = inv_heading * rel_world_pos;
                    let mat = Mat4::from_scale_rotation_translation(
                        scale,
                        inv_heading * rot,
                        local_pos,
                    );
                    frame.bones[0] = mat.to_cols_array();
                    ctx.PSSetShaderResources(0, Some(&[Some(self.white_srv.clone())]));
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(prop.vb.clone())),
                        Some(&(size_of::<Vertex>() as u32)),
                        Some(&0),
                    );
                    ctx.IASetIndexBuffer(&prop.ib, DXGI_FORMAT_R32_UINT, 0);
                    ctx.OMSetDepthStencilState(&self.depth, 0);
                    frame.pass = [0.0, 0.0, emissive, 1.0];
                    ctx.UpdateSubresource(
                        &self.constants,
                        0,
                        None,
                        (frame as *const Frame).cast::<c_void>(),
                        0,
                        0,
                    );
                    ctx.DrawIndexed(prop.count, 0, 0);
                };

                let ps = self.prop_scale;
                let rel_anchor = self
                    .prop_anchor
                    .map(|[ax, az]| Vec3::new(ax - root_x, 0.0, az - root_z));
                match p.weather {
                    0 => {
                        // 无天气氛围：清爽纯净桌面，不渲染场景道具
                    }
                    1 => {
                        // ☀️ 晴天：世界坐标扎根雏菊 + 3D 弹簧滞后追随振翅蝴蝶
                        if let (Some(daisy), Some(pos)) = (&self.weather_props.daisy, rel_anchor) {
                            if ps > 0.02 {
                                let sway = (p.clock * 1.8).sin() * 0.06;
                                draw_prop(
                                    daisy,
                                    pos,
                                    Quat::from_rotation_z(sway),
                                    Vec3::splat(1.15 * ps),
                                    0.0,
                                    &mut frame,
                                );
                            }
                        }
                        if let Some(bfly) = &self.weather_props.butterfly {
                            let spook = if matches!(p.kind, Action::Pounce | Action::HappyHop) {
                                (-p.action_time * 1.8).exp() * 0.85
                            } else {
                                0.0
                            };
                            let ang = p.clock * (1.15 + spook * 1.4);
                            let radius = 1.12 + (p.clock * 0.7).sin() * 0.18 + spook * 0.35;
                            let target_w = Vec3::new(
                                root_x + ang.cos() * radius,
                                1.28 + (p.clock * 2.4).sin() * 0.24 + spook,
                                root_z + ang.sin() * radius * 0.75 - 0.15,
                            );
                            let cur = match self.bfly_world {
                                Some(prev) => {
                                    let alpha = 1.0 - (-4.2 * dt_prop).exp();
                                    let mut next = prev.lerp(target_w, alpha);
                                    // Keep butterfly smoothly inside the transparent viewport
                                    let dx = next.x - root_x;
                                    let dz = next.z - root_z;
                                    let d = dx.hypot(dz);
                                    if d > 2.35 {
                                        let s = 2.35 / d;
                                        next.x = root_x + dx * s;
                                        next.z = root_z + dz * s;
                                    }
                                    next
                                }
                                None => target_w,
                            };
                            self.bfly_world = Some(cur);
                            let vel_x = target_w.x - cur.x;
                            let vel_z = target_w.z - cur.z;
                            let fly_yaw = if vel_x.hypot(vel_z) > 0.08 {
                                vel_x.atan2(vel_z)
                            } else {
                                -ang + std::f32::consts::FRAC_PI_2
                            };
                            let flap = 0.45 + 0.65 * (p.clock * 26.0).sin().abs();
                            let rot = Quat::from_rotation_y(fly_yaw) * Quat::from_rotation_x(0.18);
                            draw_prop(
                                bfly,
                                Vec3::new(cur.x - root_x, cur.y, cur.z - root_z),
                                rot,
                                Vec3::new(1.15, flap * 1.15, 1.15),
                                0.0,
                                &mut frame,
                            );
                        }
                    }
                    2 => {
                        // 🌧️ 小雨：世界坐标扎根红白蘑菇伞（跑开留在原地淡出，停驻再长出）
                        if let (Some(mush), Some(pos)) = (&self.weather_props.mushroom, rel_anchor) {
                            if ps > 0.02 {
                                let jiggle = if p.kind == Action::Shake {
                                    (p.action_time * 24.0).sin() * 0.10
                                } else {
                                    (p.clock * 1.4).sin() * 0.03
                                };
                                draw_prop(
                                    mush,
                                    pos,
                                    Quat::from_rotation_z(jiggle),
                                    Vec3::splat(1.32 * ps),
                                    0.0,
                                    &mut frame,
                                );
                            }
                        }
                    }
                    3 => {
                        // ❄️ 飘雪：世界坐标扎根迷你小雪人（打喷嚏/刨雪/小蹦时开心晃动！）
                        if let (Some(snow), Some(pos)) = (&self.weather_props.snowman, rel_anchor) {
                            if ps > 0.02 {
                                let wobble = if matches!(
                                    p.kind,
                                    Action::Sneeze | Action::DigPaw | Action::HappyHop
                                ) {
                                    (p.action_time * 18.0).sin() * 0.18 * (-p.action_time * 1.2).exp()
                                } else {
                                    (p.clock * 1.2).sin() * 0.02
                                };
                                draw_prop(
                                    snow,
                                    pos,
                                    Quat::from_rotation_y(-0.35) * Quat::from_rotation_z(wobble),
                                    Vec3::splat(1.18 * ps),
                                    0.0,
                                    &mut frame,
                                );
                            }
                        }
                    }
                    4 => {
                        // 🌙 夜晚：世界坐标扎根暖光森林小灯笼
                        if let (Some(lantern), Some(pos)) = (&self.weather_props.lantern, rel_anchor) {
                            if ps > 0.02 {
                                let sway = (p.clock * 1.1).sin() * 0.03;
                                draw_prop(
                                    lantern,
                                    pos,
                                    Quat::from_rotation_z(sway),
                                    Vec3::splat(1.16 * ps),
                                    ps,
                                    &mut frame,
                                );
                            }
                        }
                    }
                    5 => {
                        // 🌸 樱花：世界坐标扎根苔石与盛放粉樱花枝
                        if let (Some(sakura), Some(pos)) = (&self.weather_props.sakura, rel_anchor) {
                            if ps > 0.02 {
                                let sway = (p.clock * 1.6).sin() * 0.05;
                                draw_prop(
                                    sakura,
                                    pos,
                                    Quat::from_rotation_z(sway),
                                    Vec3::splat(1.22 * ps),
                                    0.0,
                                    &mut frame,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Zero-buffer GPU weather atmosphere particles rendered over the scene.
            ctx.OMSetDepthStencilState(&self.shadow_depth, 0);
            ctx.ClearDepthStencilView(&t.depth, D3D11_CLEAR_STENCIL.0, 1.0, 0);
            frame.pass = [0.0, p.clock, 0.0, 1.0];
            ctx.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&frame as *const Frame).cast::<c_void>(),
                0,
                0,
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.weather_vs, None);
            ctx.PSSetShader(&self.weather_ps, None);
            ctx.Draw(28 * 6, 0);
            ctx.OMSetRenderTargets(None, None);
            let back: ID3D11Texture2D = chain.GetBuffer(0).map_err(err)?;
            ctx.ResolveSubresource(&back, 0, &t.color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
            Ok(())
        }
    }
}
