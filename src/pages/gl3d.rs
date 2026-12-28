//! The Live PC 3D engine: a small OpenGL renderer that draws a model of the computer with real
//! lighting (sun + coloured RGB point lights), metal highlights, a glass side panel, 4x multisampling
//! and bloom, so the RGB parts glow. It runs on the graphics card inside egui's own OpenGL context.
//! Everything is built from code (no model files), and every moving part follows live readings.

use eframe::glow::{self, HasContext};
use std::sync::{Arc, Mutex};

pub type M4 = [f32; 16];
pub type V3 = [f32; 3];

// ---------- small math ----------

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [0.0; 16];
    for c in 0..4 {
        for rr in 0..4 {
            r[c * 4 + rr] = (0..4).map(|k| a[k * 4 + rr] * b[c * 4 + k]).sum();
        }
    }
    r
}

pub fn ident() -> M4 {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}

pub fn translate(t: V3) -> M4 {
    let mut m = ident();
    m[12] = t[0];
    m[13] = t[1];
    m[14] = t[2];
    m
}

pub fn scale(s: f32) -> M4 {
    let mut m = ident();
    m[0] = s;
    m[5] = s;
    m[10] = s;
    m
}

pub fn rot_x(a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    [1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0]
}

pub fn rot_z(a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    [c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mulv(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-6);
    mulv(a, 1.0 / l)
}

pub fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> M4 {
    let f = 1.0 / (fovy / 2.0).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = (far + near) / (near - far);
    m[11] = -1.0;
    m[14] = 2.0 * far * near / (near - far);
    m
}

pub fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> M4 {
    let mut m = ident();
    m[0] = 2.0 / (r - l);
    m[5] = 2.0 / (t - b);
    m[10] = -2.0 / (f - n);
    m[12] = -(r + l) / (r - l);
    m[13] = -(t + b) / (t - b);
    m[14] = -(f + n) / (f - n);
    m
}

pub fn look_at(eye: V3, at: V3, up: V3) -> M4 {
    let f = norm(sub(at, eye));
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [s[0], u[0], -f[0], 0.0, s[1], u[1], -f[1], 0.0, s[2], u[2], -f[2], 0.0, -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0]
}

/// World point to clip space.
pub fn project(m: &M4, p: V3) -> [f32; 4] {
    let mut r = [0.0; 4];
    for (i, ri) in r.iter_mut().enumerate() {
        *ri = m[i] * p[0] + m[4 + i] * p[1] + m[8 + i] * p[2] + m[12 + i];
    }
    r
}

// ---------- mesh building ----------

/// Surface: colour (linear), light it gives off, highlight strength, highlight tightness,
/// mode (0 plain, 1 rainbow light, 2 processor thread cell, 3 graphics card light, 5 perforated mesh,
/// 6 blade with rainbow glow) and an index used by the mode.
#[derive(Clone, Copy)]
pub struct Mat {
    pub col: V3,
    pub emis: V3,
    pub spec: f32,
    pub shin: f32,
    pub mode: f32,
    pub idx: f32,
}

impl Mat {
    pub const fn new(col: V3, spec: f32, shin: f32) -> Mat {
        Mat { col, emis: [0.0; 3], spec, shin, mode: 0.0, idx: 0.0 }
    }
    pub fn mode(mut self, m: f32, idx: f32) -> Mat {
        self.mode = m;
        self.idx = idx;
        self
    }
    pub fn emis(mut self, e: V3) -> Mat {
        self.emis = e;
        self
    }
}

#[derive(Default)]
pub struct MeshB {
    pub v: Vec<f32>,
}

impl MeshB {
    fn vert(&mut self, p: V3, n: V3, m: &Mat) {
        self.v.extend_from_slice(&p);
        self.v.extend_from_slice(&n);
        self.v.extend_from_slice(&m.col);
        self.v.extend_from_slice(&m.emis);
        self.v.extend_from_slice(&[m.spec, m.shin, m.mode, m.idx]);
    }
    pub fn tri(&mut self, a: V3, b: V3, c: V3, m: &Mat) {
        let n = norm(cross(sub(b, a), sub(c, a)));
        self.vert(a, n, m);
        self.vert(b, n, m);
        self.vert(c, n, m);
    }
    pub fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, m: &Mat) {
        self.tri(a, b, c, m);
        self.tri(a, c, d, m);
    }
    pub fn cube(&mut self, a: V3, b: V3, m: &Mat) {
        let [x0, y0, z0] = a;
        let [x1, y1, z1] = b;
        self.quad([x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], m);
        self.quad([x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], m);
        self.quad([x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], m);
        self.quad([x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], m);
        self.quad([x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], m);
        self.quad([x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], m);
    }
    /// Box with bevelled vertical edges (softer, more real-looking than a plain box).
    pub fn bevel(&mut self, a: V3, b: V3, r: f32, m: &Mat) {
        let r = r.min((b[0] - a[0]) / 2.0).min((b[1] - a[1]) / 2.0);
        self.cube([a[0] + r, a[1], a[2]], [b[0] - r, b[1], b[2]], m);
        self.cube([a[0], a[1] + r, a[2]], [a[0] + r, b[1] - r, b[2]], m);
        self.cube([b[0] - r, a[1] + r, a[2]], [b[0], b[1] - r, b[2]], m);
        for (cx, cy) in [(a[0] + r, a[1] + r), (b[0] - r, a[1] + r), (b[0] - r, b[1] - r), (a[0] + r, b[1] - r)] {
            self.cylinder([cx, cy, a[2]], [0.0, 0.0, 1.0], r, b[2] - a[2], 8, m, true);
        }
    }
    fn basis(axis: V3) -> (V3, V3) {
        let a = norm(axis);
        let t = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let u = norm(cross(a, t));
        let v = cross(a, u);
        (u, v)
    }
    pub fn cylinder(&mut self, base: V3, axis: V3, r: f32, len: f32, seg: usize, m: &Mat, caps: bool) {
        let a = norm(axis);
        let (u, v) = Self::basis(a);
        let top = add(base, mulv(a, len));
        for i in 0..seg {
            let t0 = i as f32 / seg as f32 * std::f32::consts::TAU;
            let t1 = (i + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let d0 = add(mulv(u, t0.cos()), mulv(v, t0.sin()));
            let d1 = add(mulv(u, t1.cos()), mulv(v, t1.sin()));
            let (p0, p1) = (add(base, mulv(d0, r)), add(base, mulv(d1, r)));
            let (q0, q1) = (add(top, mulv(d0, r)), add(top, mulv(d1, r)));
            // smooth side normals
            self.vert(p0, d0, m);
            self.vert(p1, d1, m);
            self.vert(q1, d1, m);
            self.vert(p0, d0, m);
            self.vert(q1, d1, m);
            self.vert(q0, d0, m);
            if caps {
                self.tri(top, q0, q1, m);
                self.tri(base, p1, p0, m);
            }
        }
    }
    /// Flat ring (annulus) in the plane across `axis`.
    pub fn ring(&mut self, c: V3, axis: V3, r0: f32, r1: f32, seg: usize, m: &Mat) {
        let (u, v) = Self::basis(axis);
        for i in 0..seg {
            let t0 = i as f32 / seg as f32 * std::f32::consts::TAU;
            let t1 = (i + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let d0 = add(mulv(u, t0.cos()), mulv(v, t0.sin()));
            let d1 = add(mulv(u, t1.cos()), mulv(v, t1.sin()));
            self.quad(add(c, mulv(d0, r0)), add(c, mulv(d0, r1)), add(c, mulv(d1, r1)), add(c, mulv(d1, r0)), m);
        }
    }
    /// A round tube along a path (cables, heat pipes).
    pub fn tube(&mut self, pts: &[V3], r: f32, seg: usize, m: &Mat) {
        for w in pts.windows(2) {
            let d = sub(w[1], w[0]);
            let l = dot(d, d).sqrt();
            if l > 1e-4 {
                self.cylinder(w[0], d, r, l, seg, m, false);
            }
        }
        for p in &pts[1..pts.len().saturating_sub(1)] {
            self.sphere(*p, r, seg / 2, m);
        }
    }
    pub fn sphere(&mut self, c: V3, r: f32, seg: usize, m: &Mat) {
        let seg = seg.max(4);
        for i in 0..seg {
            let a0 = i as f32 / seg as f32 * std::f32::consts::PI;
            let a1 = (i + 1) as f32 / seg as f32 * std::f32::consts::PI;
            for j in 0..seg * 2 {
                let b0 = j as f32 / (seg * 2) as f32 * std::f32::consts::TAU;
                let b1 = (j + 1) as f32 / (seg * 2) as f32 * std::f32::consts::TAU;
                let p = |a: f32, b: f32| [a.sin() * b.cos(), a.cos(), a.sin() * b.sin()];
                let (n00, n01, n11, n10) = (p(a0, b0), p(a0, b1), p(a1, b1), p(a1, b0));
                for (n1, n2, n3) in [(n00, n11, n01), (n00, n10, n11)] {
                    self.vert(add(c, mulv(n1, r)), n1, m);
                    self.vert(add(c, mulv(n2, r)), n2, m);
                    self.vert(add(c, mulv(n3, r)), n3, m);
                }
            }
        }
    }
}

/// Fan rotor of radius 1 turning around the X axis: curved blades and a hub.
pub fn fan_rotor(blade: &Mat, hub: &Mat, blades: usize) -> MeshB {
    let mut b = MeshB::default();
    let steps = 6;
    for k in 0..blades {
        let a0 = k as f32 / blades as f32 * std::f32::consts::TAU;
        for s in 0..steps {
            let r0 = 0.30 + 0.62 * s as f32 / steps as f32;
            let r1 = 0.30 + 0.62 * (s + 1) as f32 / steps as f32;
            // blades sweep back and twist
            let sw = |r: f32| a0 + (r - 0.3) * 0.75;
            let w = |r: f32| 0.42 + r * 0.18;
            let pt = |r: f32, a: f32, lead: bool| -> V3 { [if lead { 0.10 } else { -0.10 }, r * a.cos(), r * a.sin()] };
            let (la0, la1) = (sw(r0), sw(r1));
            let p00 = pt(r0, la0, true);
            let p01 = pt(r0, la0 + w(r0), false);
            let p10 = pt(r1, la1, true);
            let p11 = pt(r1, la1 + w(r1), false);
            let mut mm = *blade;
            mm.idx = k as f32 / blades as f32;
            b.quad(p00, p10, p11, p01, &mm);
        }
    }
    b.cylinder([-0.16, 0.0, 0.0], [1.0, 0.0, 0.0], 0.30, 0.32, 20, hub, true);
    b
}

// ---------- GPU side ----------

const VS: &str = r#"#version 330 core
layout(location=0) in vec3 aPos; layout(location=1) in vec3 aN; layout(location=2) in vec3 aCol;
layout(location=3) in vec3 aEmis; layout(location=4) in vec4 aMat;
uniform mat4 uVP; uniform mat4 uModel;
out vec3 vPos; out vec3 vN; out vec3 vCol; out vec3 vEmis; out vec4 vMat; out vec3 vLocal;
void main(){ vec4 w = uModel*vec4(aPos,1.0); vPos=w.xyz; vN=mat3(uModel)*aN; vCol=aCol; vEmis=aEmis; vMat=aMat; vLocal=aPos; gl_Position=uVP*w; }
"#;

const FS: &str = r#"#version 330 core
in vec3 vPos; in vec3 vN; in vec3 vCol; in vec3 vEmis; in vec4 vMat; in vec3 vLocal;
uniform vec3 uEye; uniform vec3 uSun; uniform vec3 uSunCol; uniform vec3 uAmb;
uniform vec3 uLp[14]; uniform vec3 uLc[14]; uniform float uLr[14]; uniform int uLn;
uniform float uHue; uniform float uCores[32]; uniform float uGpu; uniform float uRam; uniform float uAlpha; uniform float uGlass;
uniform sampler2D uShadow; uniform mat4 uLightVP; uniform vec3 uBg;
uniform sampler2D uDecal; uniform vec4 uDecalR;
out vec4 frag;
vec3 rainbow(float h){ return clamp(abs(mod(h*6.0+vec3(0.0,4.0,2.0),6.0)-3.0)-1.0,0.0,1.0); }
float shadowAt(vec3 p, vec3 n){
  vec4 lc=uLightVP*vec4(p+n*0.06,1.0); vec3 q=lc.xyz/lc.w*0.5+0.5;
  if(q.x<0.0||q.x>1.0||q.y<0.0||q.y>1.0||q.z>1.0) return 1.0;
  float s=0.0; vec2 tx=vec2(1.0/2048.0);
  for(int x=-2;x<=2;x++) for(int y=-2;y<=2;y++){ s+= (q.z-0.0012 <= texture(uShadow,q.xy+vec2(x,y)*tx).r) ? 1.0 : 0.0; }
  return s/25.0; }
void main(){
  if(int(vMat.z+0.5)==9){ float r=length(vN.xy); float a=smoothstep(1.0,0.0,r)*vMat.x; frag=vec4(vEmis*a,a); return; }
  vec3 N=normalize(vN); vec3 V=normalize(uEye-vPos); if(dot(N,V)<0.0) N=-N;
  vec3 base=vCol; vec3 emis=vEmis; float spec=vMat.x; float shin=vMat.y; int mode=int(vMat.z+0.5); float idx=vMat.w;
  if(mode==1){ float h=fract(uHue+idx*0.17+vPos.y*0.03+vPos.x*0.01); emis=rainbow(h)*vEmis.r*(0.7+uRam*0.6); }
  if(mode==2){ float l=uCores[int(idx)]; vec3 c=mix(vec3(0.0,0.18,0.35),vec3(0.0,0.9,1.0),clamp(l*2.0,0.0,1.0)); emis=mix(c,vec3(1.0,0.38,0.08),clamp((l-0.6)*2.5,0.0,1.0))*1.6; }
  if(mode==3){ emis=vEmis*(0.25+uGpu*1.4); }
  if(mode==7){ vec2 uv=(abs(N.x)>0.5?vPos.zy:(abs(N.y)>0.5?vPos.xz:vPos.xy))*1.6; uv.x+=floor(uv.y)*0.5; vec2 g=fract(uv)-0.5; if(length(g)<0.33) discard; }
  if(mode==10){ vec2 duv=vec2((vPos.x-uDecalR.x)/(uDecalR.z-uDecalR.x), 1.0-(vPos.y-uDecalR.y)/(uDecalR.w-uDecalR.y));
    float a=texture(uDecal,duv).r; base=mix(base,vec3(0.8),a); emis=vec3(0.80,1.0,0.90)*a*(0.75+uGpu*0.9); spec*=1.0-a; }
  if(mode==5){ vec2 uv=(abs(N.x)>0.5?vPos.zy:(abs(N.y)>0.5?vPos.xz:vPos.xy))*1.6; uv.x+=floor(uv.y)*0.5; vec2 g=fract(uv)-0.5; if(length(g)<0.30) base*=0.12; }
  if(mode==6){ float r=length(vLocal.yz); emis=rainbow(fract(uHue+idx+r*0.5))*vEmis.r*(0.55+0.45*(1.0-r)); }
  float sh=shadowAt(vPos,N);
  vec3 col=base*uAmb*(0.6+0.4*N.y)*(0.55+0.45*sh);
  float nd=max(dot(N,uSun),0.0); vec3 H=normalize(uSun+V);
  col+=(base*uSunCol*nd + uSunCol*spec*pow(max(dot(N,H),0.0),shin)*nd)*sh;
  vec3 Rf=reflect(-V,N);
  vec3 env=mix(vec3(0.015,0.012,0.03),vec3(0.30,0.24,0.50),clamp(Rf.y*0.5+0.5,0.0,1.0)) + vec3(1.0,0.97,1.0)*smoothstep(0.90,0.99,Rf.z)*0.9;
  for(int i=0;i<14;i++){ if(i>=uLn) break; vec3 L=uLp[i]-vPos; float d=length(L); L/=max(d,0.001);
    float att=uLr[i]*uLr[i]/(uLr[i]*uLr[i]+d*d); float n2=max(dot(N,L),0.0);
    col+=(base*n2+spec*pow(max(dot(N,normalize(L+V)),0.0),shin)*n2)*uLc[i]*att; }
  float fr=pow(1.0-max(dot(N,V),0.0),5.0);
  col+=env*spec*0.32*(0.35+fr);
  col+=fr*(0.04+spec*0.2)*vec3(0.55,0.45,1.0);
  col+=emis;
  if(mode==8){ float d=length(vPos.xz-vec2(22.0,10.0)); col=mix(col,uBg,smoothstep(26.0,75.0,d)); }
  float a=uAlpha;
  if(uGlass>0.5){ a=0.06+fr*0.55; col=vec3(0.35,0.33,0.5)*0.4+uSunCol*pow(max(dot(N,H),0.0),80.0)*1.5; }
  frag=vec4(col,a);
}
"#;

const DEPTH_FS: &str = r#"#version 330 core
in vec4 vMat; void main(){}
"#;

const QVS: &str = r#"#version 330 core
out vec2 uv; void main(){ vec2 p=vec2(float((gl_VertexID<<1)&2), float(gl_VertexID&2)); uv=p; gl_Position=vec4(p*2.0-1.0,0.0,1.0); }
"#;

const BRIGHT: &str = r#"#version 330 core
in vec2 uv; uniform sampler2D uTex; out vec4 frag;
void main(){ vec3 c=texture(uTex,uv).rgb; float l=max(max(c.r,c.g),c.b); frag=vec4(c*smoothstep(1.05,2.4,l),1.0); }
"#;

const BLUR: &str = r#"#version 330 core
in vec2 uv; uniform sampler2D uTex; uniform vec2 uDir; out vec4 frag;
void main(){ float w[5]=float[](0.227,0.194,0.121,0.054,0.016); vec3 c=texture(uTex,uv).rgb*w[0];
 for(int i=1;i<5;i++){ c+=texture(uTex,uv+uDir*float(i)).rgb*w[i]; c+=texture(uTex,uv-uDir*float(i)).rgb*w[i]; } frag=vec4(c,1.0); }
"#;

const COMP: &str = r#"#version 330 core
in vec2 uv; uniform sampler2D uScene; uniform sampler2D uBloom; uniform sampler2D uBloom2; out vec4 frag;
vec3 aces(vec3 x){ return clamp((x*(2.51*x+0.03))/(x*(2.43*x+0.59)+0.14),0.0,1.0); }
void main(){ vec3 c=texture(uScene,uv).rgb + texture(uBloom,uv).rgb*0.85 + texture(uBloom2,uv).rgb*0.65;
 vec2 d=uv-0.5; c*=1.0-dot(d,d)*0.7; c=aces(c*0.80); frag=vec4(pow(c,vec3(1.0/2.2)),1.0); }
"#;

struct Prog {
    p: glow::Program,
}

impl Prog {
    unsafe fn new(gl: &glow::Context, vs: &str, fs: &str) -> Result<Prog, String> {
        let p = gl.create_program()?;
        let mut shaders = vec![];
        for (k, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let s = gl.create_shader(k)?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(p, s);
            shaders.push(s);
        }
        gl.link_program(p);
        if !gl.get_program_link_status(p) {
            return Err(gl.get_program_info_log(p));
        }
        for s in shaders {
            gl.detach_shader(p, s);
            gl.delete_shader(s);
        }
        Ok(Prog { p })
    }
    unsafe fn loc(&self, gl: &glow::Context, n: &str) -> Option<glow::UniformLocation> {
        gl.get_uniform_location(self.p, n)
    }
}

struct Buf {
    vao: glow::VertexArray,
    _vbo: glow::Buffer,
    count: i32,
}

unsafe fn upload(gl: &glow::Context, m: &MeshB) -> Result<Buf, String> {
    let vao = gl.create_vertex_array()?;
    gl.bind_vertex_array(Some(vao));
    let vbo = gl.create_buffer()?;
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    let bytes: &[u8] = std::slice::from_raw_parts(m.v.as_ptr() as *const u8, m.v.len() * 4);
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
    let stride = 16 * 4;
    for (i, (size, off)) in [(3, 0), (3, 3), (3, 6), (3, 9), (4, 12)].iter().enumerate() {
        gl.enable_vertex_attrib_array(i as u32);
        gl.vertex_attrib_pointer_f32(i as u32, *size, glow::FLOAT, false, stride, off * 4);
    }
    gl.bind_vertex_array(None);
    Ok(Buf { vao, _vbo: vbo, count: (m.v.len() / 16) as i32 })
}

struct Targets {
    w: i32,
    h: i32,
    msaa_fb: glow::Framebuffer,
    msaa_rb: [glow::Renderbuffer; 2],
    scene_fb: glow::Framebuffer,
    scene_tex: glow::Texture,
    half: [(glow::Framebuffer, glow::Texture); 2],
    quarter: [(glow::Framebuffer, glow::Texture); 2],
}

unsafe fn tex_fb(gl: &glow::Context, w: i32, h: i32) -> Result<(glow::Framebuffer, glow::Texture), String> {
    let t = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA16F as i32, w, h, 0, glow::RGBA, glow::HALF_FLOAT, glow::PixelUnpackData::Slice(None));
    for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
    }
    let f = gl.create_framebuffer()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t), 0);
    Ok((f, t))
}

impl Targets {
    unsafe fn new(gl: &glow::Context, w: i32, h: i32) -> Result<Targets, String> {
        let msaa_fb = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(msaa_fb));
        let c = gl.create_renderbuffer()?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(c));
        gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, 4, glow::RGBA16F, w, h);
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(c));
        let d = gl.create_renderbuffer()?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(d));
        gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, 4, glow::DEPTH_COMPONENT24, w, h);
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::RENDERBUFFER, Some(d));
        if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
            return Err("multisample target not supported".into());
        }
        let (scene_fb, scene_tex) = tex_fb(gl, w, h)?;
        let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
        let (qw, qh) = ((w / 6).max(1), (h / 6).max(1));
        let half = [tex_fb(gl, hw, hh)?, tex_fb(gl, hw, hh)?];
        let quarter = [tex_fb(gl, qw, qh)?, tex_fb(gl, qw, qh)?];
        Ok(Targets { w, h, msaa_fb, msaa_rb: [c, d], scene_fb, scene_tex, half, quarter })
    }
    unsafe fn delete(&self, gl: &glow::Context) {
        gl.delete_framebuffer(self.msaa_fb);
        for r in self.msaa_rb {
            gl.delete_renderbuffer(r);
        }
        gl.delete_framebuffer(self.scene_fb);
        gl.delete_texture(self.scene_tex);
        for (f, t) in self.half.iter().chain(self.quarter.iter()) {
            gl.delete_framebuffer(*f);
            gl.delete_texture(*t);
        }
    }
}

pub struct Light {
    pub p: V3,
    pub c: V3,
    pub r: f32,
}

pub struct DrawFan {
    pub model: M4,
    pub rgb: bool,
}

/// Everything that changes from frame to frame.
pub struct Frame {
    pub vp: M4,
    pub eye: V3,
    pub hue: f32,
    pub cores: Vec<f32>,
    pub gpu: f32,
    pub ram: f32,
    pub lights: Vec<Light>,
    pub fans: Vec<DrawFan>,
    pub bg: V3,
    pub light_vp: M4,
    pub sun: V3,
    /// camera-facing glowing dots (air flow), already in vertex format
    pub particles: Vec<f32>,
    /// lit name on the graphics card's side
    pub card_text: String,
    /// film mode: render off screen at this size and save the picture here
    pub film: Option<(i32, i32, std::path::PathBuf)>,
}

pub struct Gpu3d {
    main: Prog,
    bright: Prog,
    blur: Prog,
    comp: Prog,
    quad_vao: glow::VertexArray,
    scene: Buf,
    glass: Buf,
    rotor_rgb: Buf,
    rotor_plain: Buf,
    targets: Option<Targets>,
    depth: Prog,
    shadow_fb: glow::Framebuffer,
    shadow_tex: glow::Texture,
    dyn_vao: glow::VertexArray,
    dyn_vbo: glow::Buffer,
    decal_tex: glow::Texture,
    decal_text: String,
    film_fb: Option<(glow::Framebuffer, glow::Renderbuffer, i32, i32)>,
}

const SHADOW: i32 = 2048;

/// Draws the card's name with a font from Windows (Bahnschrift looks like the printing on real cards).
fn card_bitmap(text: &str) -> (i32, i32, Vec<u8>) {
    use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
    let (w, h) = (1024usize, 128usize);
    let mut px = vec![0u8; w * h];
    static FONT: std::sync::OnceLock<Option<FontVec>> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        ["bahnschrift.ttf", "segoeuib.ttf", "arialbd.ttf"].iter().find_map(|f| std::fs::read(format!("{dir}\\Fonts\\{f}")).ok().and_then(|b| FontVec::try_from_vec(b).ok()))
    });
    let Some(font) = font else { return (w as i32, h as i32, px) };
    let spacing = 0.10;
    let measure = |size: f32| -> f32 {
        let sf = font.as_scaled(PxScale::from(size));
        text.chars().map(|c| sf.h_advance(font.glyph_id(c)) + size * spacing).sum::<f32>() - size * spacing
    };
    let mut size = 92.0;
    let fit = measure(size);
    if fit > w as f32 * 0.96 {
        size *= w as f32 * 0.96 / fit;
    }
    let sf = font.as_scaled(PxScale::from(size));
    let total = measure(size);
    let mut x = (w as f32 - total) * 0.5;
    let base = (h as f32 + sf.ascent() * 0.72) * 0.5;
    for c in text.chars() {
        let id = font.glyph_id(c);
        let g = id.with_scale_and_position(PxScale::from(size), ab_glyph::point(x, base));
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| {
                let (xx, yy) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                    let i = yy as usize * w + xx as usize;
                    px[i] = px[i].max((cov * 255.0) as u8);
                }
            });
        }
        x += sf.h_advance(id) + size * spacing;
    }
    (w as i32, h as i32, px)
}

pub type Shared3d = Arc<Mutex<Option<Result<Gpu3d, String>>>>;

impl Gpu3d {
    pub unsafe fn new(gl: &glow::Context, scene: &MeshB, glass: &MeshB, rgb: &MeshB, plain: &MeshB) -> Result<Gpu3d, String> {
        Ok(Gpu3d {
            main: Prog::new(gl, VS, FS)?,
            bright: Prog::new(gl, QVS, BRIGHT)?,
            blur: Prog::new(gl, QVS, BLUR)?,
            comp: Prog::new(gl, QVS, COMP)?,
            quad_vao: gl.create_vertex_array()?,
            scene: upload(gl, scene)?,
            glass: upload(gl, glass)?,
            rotor_rgb: upload(gl, rgb)?,
            rotor_plain: upload(gl, plain)?,
            targets: None,
            depth: Prog::new(gl, VS, DEPTH_FS)?,
            shadow_fb: {
                let f = gl.create_framebuffer()?;
                f
            },
            shadow_tex: gl.create_texture()?,
            dyn_vao: gl.create_vertex_array()?,
            dyn_vbo: gl.create_buffer()?,
            decal_tex: gl.create_texture()?,
            decal_text: String::from("\u{0}"),
            film_fb: None,
        })
        .and_then(|g: Gpu3d| g.init_extra(gl))
    }

    unsafe fn init_extra(self, gl: &glow::Context) -> Result<Gpu3d, String> {
        let prev_fb = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
        let r = self.init_extra2(gl);
        gl.bind_framebuffer(glow::FRAMEBUFFER, std::num::NonZeroU32::new(prev_fb as u32).map(glow::NativeFramebuffer));
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        r
    }

    unsafe fn init_extra2(self, gl: &glow::Context) -> Result<Gpu3d, String> {
        gl.bind_texture(glow::TEXTURE_2D, Some(self.shadow_tex));
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::DEPTH_COMPONENT24 as i32, SHADOW, SHADOW, 0, glow::DEPTH_COMPONENT, glow::UNSIGNED_INT, glow::PixelUnpackData::Slice(None));
        for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::NEAREST), (glow::TEXTURE_MAG_FILTER, glow::NEAREST), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow_fb));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::TEXTURE_2D, Some(self.shadow_tex), 0);
        gl.draw_buffer(glow::NONE);
        gl.read_buffer(glow::NONE);
        if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
            return Err("shadow target not supported".into());
        }
        gl.bind_vertex_array(Some(self.dyn_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.dyn_vbo));
        for (i, (size, off)) in [(3, 0), (3, 3), (3, 6), (3, 9), (4, 12)].iter().enumerate() {
            gl.enable_vertex_attrib_array(i as u32);
            gl.vertex_attrib_pointer_f32(i as u32, *size, glow::FLOAT, false, 16 * 4, off * 4);
        }
        gl.bind_vertex_array(None);
        Ok(self)
    }

    unsafe fn quad(&self, gl: &glow::Context, prog: &Prog, tex: &[(&str, glow::Texture)], dir: Option<[f32; 2]>) {
        gl.use_program(Some(prog.p));
        for (i, (n, t)) in tex.iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.bind_texture(glow::TEXTURE_2D, Some(*t));
            gl.uniform_1_i32(prog.loc(gl, n).as_ref(), i as i32);
        }
        if let Some(d) = dir {
            gl.uniform_2_f32(prog.loc(gl, "uDir").as_ref(), d[0], d[1]);
        }
        gl.bind_vertex_array(Some(self.quad_vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }

    pub unsafe fn paint(&mut self, gl: &glow::Context, f: &Frame, info: &egui::PaintCallbackInfo) -> Result<(), String> {
        let vp = info.viewport_in_pixels();
        let (w, h) = match &f.film {
            Some((fw, fh, _)) => (*fw, *fh),
            None => (vp.width_px.max(1), vp.height_px.max(1)),
        };
        let prev_fb = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
        if self.targets.as_ref().map(|t| t.w != w || t.h != h).unwrap_or(true) {
            if let Some(t) = self.targets.take() {
                t.delete(gl);
            }
            self.targets = Some(Targets::new(gl, w, h)?);
        }
        let t = self.targets.as_ref().unwrap();
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::BLEND);
        // 0. shadow map from the light coming through the glass
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow_fb));
        gl.viewport(0, 0, SHADOW, SHADOW);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_mask(true);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::DEPTH_BUFFER_BIT);
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(1.5, 3.0);
        let dp = &self.depth;
        gl.use_program(Some(dp.p));
        gl.uniform_matrix_4_f32_slice(dp.loc(gl, "uVP").as_ref(), false, &f.light_vp);
        let dm = dp.loc(gl, "uModel");
        gl.uniform_matrix_4_f32_slice(dm.as_ref(), false, &ident());
        gl.bind_vertex_array(Some(self.scene.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, self.scene.count);
        for fan in &f.fans {
            gl.uniform_matrix_4_f32_slice(dm.as_ref(), false, &fan.model);
            let b = if fan.rgb { &self.rotor_rgb } else { &self.rotor_plain };
            gl.bind_vertex_array(Some(b.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, b.count);
        }
        gl.disable(glow::POLYGON_OFFSET_FILL);
        // 1. the scene, multisampled, in high dynamic range
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.msaa_fb));
        gl.viewport(0, 0, w, h);
        gl.clear_color(f.bg[0], f.bg[1], f.bg[2], 1.0);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        gl.depth_mask(true);
        gl.disable(glow::BLEND);
        let m = &self.main;
        gl.use_program(Some(m.p));
        gl.uniform_matrix_4_f32_slice(m.loc(gl, "uVP").as_ref(), false, &f.vp);
        gl.uniform_3_f32(m.loc(gl, "uEye").as_ref(), f.eye[0], f.eye[1], f.eye[2]);
        let sun = norm(f.sun);
        gl.uniform_3_f32(m.loc(gl, "uSun").as_ref(), sun[0], sun[1], sun[2]);
        gl.uniform_matrix_4_f32_slice(m.loc(gl, "uLightVP").as_ref(), false, &f.light_vp);
        gl.uniform_3_f32(m.loc(gl, "uBg").as_ref(), f.bg[0], f.bg[1], f.bg[2]);
        gl.active_texture(glow::TEXTURE3);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.shadow_tex));
        gl.uniform_1_i32(m.loc(gl, "uShadow").as_ref(), 3);
        if self.decal_text != f.card_text {
            let (w, h, px) = card_bitmap(&f.card_text);
            gl.active_texture(glow::TEXTURE4);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.decal_tex));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::R8 as i32, w, h, 0, glow::RED, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&px)));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.generate_mipmap(glow::TEXTURE_2D);
            for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            self.decal_text = f.card_text.clone();
        }
        gl.active_texture(glow::TEXTURE4);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.decal_tex));
        gl.uniform_1_i32(m.loc(gl, "uDecal").as_ref(), 4);
        let d = crate::pages::pcmodel::CARD_TEXT_RECT;
        gl.uniform_4_f32(m.loc(gl, "uDecalR").as_ref(), d[0], d[1], d[2], d[3]);
        gl.active_texture(glow::TEXTURE0);
        gl.uniform_3_f32(m.loc(gl, "uSunCol").as_ref(), 0.62, 0.58, 0.70);
        gl.uniform_3_f32(m.loc(gl, "uAmb").as_ref(), 0.07, 0.06, 0.12);
        let n = f.lights.len().min(14);
        let mut lp = vec![0.0f32; 42];
        let mut lc = vec![0.0f32; 42];
        let mut lr = vec![0.0f32; 14];
        for (i, l) in f.lights.iter().take(14).enumerate() {
            lp[i * 3..i * 3 + 3].copy_from_slice(&l.p);
            lc[i * 3..i * 3 + 3].copy_from_slice(&l.c);
            lr[i] = l.r;
        }
        gl.uniform_3_f32_slice(m.loc(gl, "uLp").as_ref(), &lp);
        gl.uniform_3_f32_slice(m.loc(gl, "uLc").as_ref(), &lc);
        gl.uniform_1_f32_slice(m.loc(gl, "uLr").as_ref(), &lr);
        gl.uniform_1_i32(m.loc(gl, "uLn").as_ref(), n as i32);
        let mut cores = [0.0f32; 32];
        for (i, c) in f.cores.iter().take(32).enumerate() {
            cores[i] = *c;
        }
        gl.uniform_1_f32_slice(m.loc(gl, "uCores").as_ref(), &cores);
        gl.uniform_1_f32(m.loc(gl, "uHue").as_ref(), f.hue);
        gl.uniform_1_f32(m.loc(gl, "uGpu").as_ref(), f.gpu);
        gl.uniform_1_f32(m.loc(gl, "uRam").as_ref(), f.ram);
        gl.uniform_1_f32(m.loc(gl, "uAlpha").as_ref(), 1.0);
        gl.uniform_1_f32(m.loc(gl, "uGlass").as_ref(), 0.0);
        let model = m.loc(gl, "uModel");
        gl.uniform_matrix_4_f32_slice(model.as_ref(), false, &ident());
        gl.bind_vertex_array(Some(self.scene.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, self.scene.count);
        for fan in &f.fans {
            gl.uniform_matrix_4_f32_slice(model.as_ref(), false, &fan.model);
            let b = if fan.rgb { &self.rotor_rgb } else { &self.rotor_plain };
            gl.bind_vertex_array(Some(b.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, b.count);
        }
        // air flow: glowing dots, added on top of what is behind them
        if !f.particles.is_empty() {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE);
            gl.depth_mask(false);
            gl.uniform_matrix_4_f32_slice(model.as_ref(), false, &ident());
            gl.bind_vertex_array(Some(self.dyn_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.dyn_vbo));
            let bytes: &[u8] = std::slice::from_raw_parts(f.particles.as_ptr() as *const u8, f.particles.len() * 4);
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gl.draw_arrays(glow::TRIANGLES, 0, (f.particles.len() / 16) as i32);
            gl.depth_mask(true);
        }
        // glass side panel last, blended
        gl.enable(glow::BLEND);
        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        gl.depth_mask(false);
        gl.uniform_matrix_4_f32_slice(model.as_ref(), false, &ident());
        gl.uniform_1_f32(m.loc(gl, "uGlass").as_ref(), 1.0);
        gl.bind_vertex_array(Some(self.glass.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, self.glass.count);
        gl.depth_mask(true);
        gl.disable(glow::BLEND);
        gl.disable(glow::DEPTH_TEST);
        // 2. resolve the samples
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t.msaa_fb));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(t.scene_fb));
        gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        // 3. bloom: bright parts, blurred at two sizes
        let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
        let (qw, qh) = ((w / 6).max(1), (h / 6).max(1));
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.half[0].0));
        gl.viewport(0, 0, hw, hh);
        self.quad(gl, &self.bright, &[("uTex", t.scene_tex)], None);
        for _ in 0..2 {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.half[1].0));
            self.quad(gl, &self.blur, &[("uTex", t.half[0].1)], Some([1.5 / hw as f32, 0.0]));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.half[0].0));
            self.quad(gl, &self.blur, &[("uTex", t.half[1].1)], Some([0.0, 1.5 / hh as f32]));
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.quarter[0].0));
        gl.viewport(0, 0, qw, qh);
        self.quad(gl, &self.bright, &[("uTex", t.half[0].1)], None);
        for _ in 0..3 {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.quarter[1].0));
            self.quad(gl, &self.blur, &[("uTex", t.quarter[0].1)], Some([1.6 / qw as f32, 0.0]));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.quarter[0].0));
            self.quad(gl, &self.blur, &[("uTex", t.quarter[1].1)], Some([0.0, 1.6 / qh as f32]));
        }
        let prev = std::num::NonZeroU32::new(prev_fb as u32).map(glow::NativeFramebuffer);
        if let Some((_, _, path)) = &f.film {
            // 4b. film: tone map into an off-screen picture and save it
            if self.film_fb.as_ref().map(|x| x.2 != w || x.3 != h).unwrap_or(true) {
                let fb = gl.create_framebuffer()?;
                let rb = gl.create_renderbuffer()?;
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, w, h);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(rb));
                self.film_fb = Some((fb, rb, w, h));
            }
            let (fb, _, _, _) = self.film_fb.unwrap();
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
            gl.viewport(0, 0, w, h);
            self.quad(gl, &self.comp, &[("uScene", t.scene_tex), ("uBloom", t.half[0].1), ("uBloom2", t.quarter[0].1)], None);
            let mut px = vec![0u8; (w * h * 4) as usize];
            gl.read_pixels(0, 0, w, h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
            let row = (w * 4) as usize;
            let mut flipped = vec![0u8; px.len()];
            for y in 0..h as usize {
                flipped[y * row..(y + 1) * row].copy_from_slice(&px[(h as usize - 1 - y) * row..(h as usize - y) * row]);
            }
            if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, flipped) {
                let _ = img.save(path);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, prev);
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE0);
            return Ok(());
        }
        // 4. back onto egui's screen, tone mapped
        gl.bind_framebuffer(glow::FRAMEBUFFER, prev);
        gl.viewport(vp.left_px, vp.from_bottom_px, w, h);
        let clip = info.clip_rect_in_pixels();
        gl.enable(glow::SCISSOR_TEST);
        gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
        self.quad(gl, &self.comp, &[("uScene", t.scene_tex), ("uBloom", t.half[0].1), ("uBloom2", t.quarter[0].1)], None);
        gl.bind_vertex_array(None);
        gl.active_texture(glow::TEXTURE0);
        Ok(())
    }
}
