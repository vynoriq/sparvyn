//! Live PC: a 3D view of the inside of the computer that moves with the real readings. Processor
//! threads glow with their load, memory lights flow faster when memory is busy, the graphics card's
//! fans turn at the speed its driver reports, and every part is named with its model.
//! The 3D is a small renderer of our own on top of egui's painter (boxes, discs, depth sorting).

use crate::app::Shared;
use crate::sys::live::{self, Now};
use crate::ui::{self, Tone};
use crate::util::fmt_bytes;
use super::gl3d::{self, mul, project, rot_x, rot_z, scale, translate, DrawFan, Frame, Light};
use super::pcmodel as pm;
use egui::{pos2, vec2, Color32, FontFamily, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui};

type V3 = [f32; 3];

#[derive(Clone, Copy)]
struct Rgba(f32, f32, f32, f32);

impl Rgba {
    fn c(self) -> Color32 {
        let f = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
        Color32::from_rgba_unmultiplied(f(self.0), f(self.1), f(self.2), f(self.3))
    }
    fn shade(self, k: f32) -> Rgba {
        Rgba(self.0 * k, self.1 * k, self.2 * k, self.3)
    }
    fn a(self, a: f32) -> Rgba {
        Rgba(self.0, self.1, self.2, a)
    }
    fn mix(self, o: Rgba, t: f32) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        Rgba(self.0 + (o.0 - self.0) * t, self.1 + (o.1 - self.1) * t, self.2 + (o.2 - self.2) * t, self.3 + (o.3 - self.3) * t)
    }
}

fn hue(h: f32, s: f32, v: f32) -> Rgba {
    let c: Color32 = egui::ecolor::Hsva::new(h.rem_euclid(1.0), s, v, 1.0).into();
    Rgba(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0)
}

struct Cam {
    yaw: f32,
    pitch: f32,
    dist: f32,
    target: V3,
    f: f32,
    c: Pos2,
}

impl Cam {
    fn rot(&self, d: V3) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let x1 = d[0] * cy + d[2] * sy;
        let z1 = -d[0] * sy + d[2] * cy;
        let y2 = d[1] * cp - z1 * sp;
        let z2 = d[1] * sp + z1 * cp;
        [x1, y2, z2]
    }
    fn view(&self, p: V3) -> V3 {
        self.rot([p[0] - self.target[0], p[1] - self.target[1], p[2] - self.target[2]])
    }
    /// screen point and distance from the camera
    fn proj(&self, p: V3) -> (Pos2, f32) {
        let v = self.view(p);
        let zc = (self.dist - v[2]).max(1.0);
        (pos2(self.c.x + self.f * v[0] / zc, self.c.y - self.f * v[1] / zc), zc)
    }
    fn faces_camera(&self, n: V3, p: V3) -> bool {
        let nv = self.rot(n);
        let pv = self.view(p);
        nv[0] * -pv[0] + nv[1] * -pv[1] + nv[2] * (self.dist - pv[2]) > 0.0
    }
}

enum Item {
    Poly { pts: Vec<Pos2>, cols: Vec<Color32>, edge: Option<Color32> },
    Glow { c: Pos2, r: f32, col: Rgba },
}

struct Scene {
    cam: Cam,
    items: Vec<(f32, Item)>,
    /// added to every depth: the case shell is drawn behind everything else
    bias: f32,
}

const LIGHT: V3 = [-0.35, 0.80, 0.48];

impl Scene {
    fn poly(&mut self, pts: &[V3], cols: &[Rgba], edge: Option<Color32>, bias: f32) {
        let mut sp = Vec::with_capacity(pts.len());
        let mut depth = 0.0;
        for p in pts {
            let (s, z) = self.cam.proj(*p);
            sp.push(s);
            depth += z;
        }
        depth = depth / pts.len() as f32 + bias + self.bias;
        self.items.push((depth, Item::Poly { pts: sp, cols: cols.iter().map(|c| c.c()).collect(), edge }));
    }

    /// A shaded box; `glow` boxes are lights and are not shaded.
    fn cube(&mut self, a: V3, b: V3, col: Rgba, glow: bool) {
        let [x0, y0, z0] = a;
        let [x1, y1, z1] = b;
        let faces: [([V3; 4], V3); 6] = [
            ([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0]),
            ([[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]], [0.0, 0.0, -1.0]),
            ([[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]], [1.0, 0.0, 0.0]),
            ([[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]], [-1.0, 0.0, 0.0]),
            ([[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]], [0.0, 1.0, 0.0]),
            ([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0]),
        ];
        for (q, n) in faces {
            let mid = [(q[0][0] + q[2][0]) / 2.0, (q[0][1] + q[2][1]) / 2.0, (q[0][2] + q[2][2]) / 2.0];
            if !self.cam.faces_camera(n, mid) {
                continue;
            }
            let k = if glow { 1.0 } else { 0.42 + 0.58 * (n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]).max(0.0) };
            let c = col.shade(k);
            let edge = (!glow && col.3 > 0.9).then(|| c.shade(1.25).a(0.5).c());
            self.poly(&q, &[c, c, c, c], edge, 0.0);
        }
    }

    /// A box whose colour changes along Y (for light bars).
    fn bar_y(&mut self, a: V3, b: V3, steps: usize, col: impl Fn(f32) -> Rgba) {
        for i in 0..steps {
            let t0 = i as f32 / steps as f32;
            let t1 = (i + 1) as f32 / steps as f32;
            let ya = a[1] + (b[1] - a[1]) * t0;
            let yb = a[1] + (b[1] - a[1]) * t1;
            self.cube([a[0], ya, a[2]], [b[0], yb, b[2]], col((t0 + t1) / 2.0), true);
        }
    }

    fn glow(&mut self, p: V3, r: f32, col: Rgba, bias: f32) {
        let (c, z) = self.cam.proj(p);
        let r = r * self.cam.f / z;
        self.items.push((z + bias, Item::Glow { c, r, col }));
    }

    /// A fan in the plane across `axis` (0 = faces left/right, 1 = faces up/down).
    #[allow(clippy::too_many_arguments)]
    fn fan(&mut self, c: V3, axis: usize, r: f32, angle: f32, rgb: Option<f32>, frame: Rgba, blade: Rgba) {
        let at = |u: f32, v: f32| -> V3 {
            if axis == 0 { [c[0], c[1] + u, c[2] + v] } else { [c[0] + u, c[1], c[2] + v] }
        };
        let s = r * 1.08;
        self.poly(&[at(-s, -s), at(s, -s), at(s, s), at(-s, s)], &[frame; 4], Some(frame.shade(1.4).c()), 0.0);
        let segs = 36;
        if let Some(h) = rgb {
            let g = hue(h, 0.75, 1.0).a(0.55);
            self.poly(&(0..segs).map(|i| { let a = i as f32 / segs as f32 * std::f32::consts::TAU; at(a.cos() * r * 0.9, a.sin() * r * 0.9) }).collect::<Vec<_>>(), &vec![g; segs], None, -0.01);
        } else {
            let g = frame.shade(0.6);
            self.poly(&(0..segs).map(|i| { let a = i as f32 / segs as f32 * std::f32::consts::TAU; at(a.cos() * r * 0.97, a.sin() * r * 0.97) }).collect::<Vec<_>>(), &vec![g; segs], None, -0.01);
        }
        for i in 0..segs {
            let a0 = i as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let col = match rgb {
                Some(h) => hue(h + i as f32 / segs as f32, 0.85, 1.0),
                None => frame.shade(1.6),
            };
            let (r0, r1) = (r * 0.88, r * 1.0);
            self.poly(&[at(a0.cos() * r0, a0.sin() * r0), at(a0.cos() * r1, a0.sin() * r1), at(a1.cos() * r1, a1.sin() * r1), at(a1.cos() * r0, a1.sin() * r0)], &[col; 4], None, -0.02);
        }
        let blades = 7;
        for i in 0..blades {
            let a = angle + i as f32 / blades as f32 * std::f32::consts::TAU;
            let p = |rr: f32, da: f32| at((a + da).cos() * rr, (a + da).sin() * rr);
            let tip = blade.a(blade.3 * 0.85);
            self.poly(&[p(r * 0.28, 0.0), p(r * 0.86, 0.22), p(r * 0.86, 0.68), p(r * 0.28, 0.45)], &[blade, tip, tip, blade], None, -0.03);
        }
        let hub = match rgb {
            Some(h) => hue(h + 0.5, 0.5, 0.95),
            None => frame.shade(1.8),
        };
        self.poly(&(0..14).map(|i| { let a = i as f32 / 14.0 * std::f32::consts::TAU; at(a.cos() * r * 0.27, a.sin() * r * 0.27) }).collect::<Vec<_>>(), &vec![hub; 14], None, -0.04);
    }

    fn paint(mut self, painter: &egui::Painter) {
        self.items.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, it) in self.items {
            match it {
                Item::Poly { pts, cols, edge } => {
                    if pts.len() < 3 {
                        continue;
                    }
                    let mut m = Mesh::default();
                    for (p, c) in pts.iter().zip(&cols) {
                        m.colored_vertex(*p, *c);
                    }
                    for i in 1..pts.len() as u32 - 1 {
                        m.add_triangle(0, i, i + 1);
                    }
                    painter.add(Shape::mesh(m));
                    if let Some(e) = edge {
                        painter.add(Shape::closed_line(pts, Stroke::new(0.8, e)));
                    }
                }
                Item::Glow { c, r, col } => {
                    for k in 0..8 {
                        let t = k as f32 / 8.0;
                        painter.circle_filled(c, r * (1.0 - t * 0.85), col.a(col.3 * 0.055 * (0.3 + t)).c());
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct LivePage {
    yaw: f32,
    pitch: f32,
    last_drag: f64,
    auto_t: f64,
    last_t: f64,
    fan_case: f32,
    fan_cpu: f32,
    fan_gpu: f32,
    flow: f32,
    pulse: f32,
    hue: f32,
    cores: Vec<f32>,
    gpu_util: f32,
    ram: f32,
    gl: gl3d::Shared3d,
    meshes: Option<std::sync::Arc<[gl3d::MeshB; 4]>>,
    mesh_key: (usize, usize),
    /// zoom as a log offset of the camera distance (0 = normal)
    zoom: f32,
    air: f32,
    gair: f32,
    gpu_fan_vis: f32,
    open_t: f64,
    /// show mode: a bigger PC in the picture only (index 0 = this PC's own part)
    show: bool,
    show_cpu: usize,
    show_gpu: usize,
    show_ram: usize,
    /// film mode frame (negative = warming up, not saved)
    film_frame: i32,
    film_warm: u32,
}

fn tag(painter: &egui::Painter, area: Rect, anchor: Pos2, off: egui::Vec2, title: &str, body: &str, accent: Color32) -> Rect {
    let tf = FontId::new(11.0, FontFamily::Name("semibold".into()));
    let bf = FontId::proportional(13.0);
    let g1 = painter.layout_no_wrap(title.to_string(), tf, accent);
    let g2 = painter.layout_no_wrap(body.to_string(), bf, Color32::from_rgb(0xEE, 0xF1, 0xF6));
    let w = g1.size().x.max(g2.size().x) + 20.0;
    let h = g1.size().y + g2.size().y + 14.0;
    let mut p = anchor + off;
    if off.x < 0.0 {
        p.x -= w;
    }
    p.x = p.x.clamp(area.left() + 6.0, area.right() - w - 6.0);
    p.y = p.y.clamp(area.top() + 34.0, area.bottom() - h - 6.0);
    let r = Rect::from_min_size(p, vec2(w, h));
    let join = pos2(if off.x < 0.0 { r.right() } else { r.left() }, r.center().y);
    painter.line_segment([anchor, join], Stroke::new(1.2, accent.gamma_multiply(0.8)));
    painter.circle_filled(anchor, 3.5, accent);
    painter.circle_stroke(anchor, 6.5, Stroke::new(1.0, accent.gamma_multiply(0.5)));
    painter.rect_filled(r, 8.0, Color32::from_rgba_unmultiplied(10, 13, 24, 215));
    painter.rect_stroke(r, 8.0, Stroke::new(1.0, accent.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    painter.galley(p + vec2(10.0, 6.0), g1, accent);
    painter.galley(p + vec2(10.0, 8.0 + 13.0), g2, Color32::WHITE);
    r
}

fn short_gpu(n: &str) -> String {
    n.replace("NVIDIA ", "").replace("GeForce ", "").replace("AMD ", "").replace("Radeon ", "Radeon ")
}

/// The name printed on the side of the card, the way the maker prints it.
fn card_text(n: &str) -> String {
    let s = n.replace("(R)", "").replace("(TM)", "").replace("NVIDIA ", "").replace("AMD ", "").replace("Intel ", "");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase();
    if s.is_empty() { "GRAPHICS".into() } else { s }
}

const SHOW_CPUS: [(&str, usize); 5] = [("This PC's own", 0), ("Core i7-14700K", 28), ("Core i9-14900K", 32), ("Core Ultra 9 285K", 24), ("Ryzen 9 9950X3D", 32)];
const SHOW_GPUS: [&str; 5] = ["This PC's own", "NVIDIA GeForce RTX 5080", "NVIDIA GeForce RTX 5090", "NVIDIA GeForce RTX 4090", "AMD Radeon RX 9070 XT"];
/// (label, sticks, GB per stick)
const SHOW_RAMS: [(&str, usize, u64); 5] = [("This PC's own", 0, 0), ("64 GB  (2 × 32 GB)", 2, 32), ("64 GB  (4 × 16 GB)", 4, 16), ("128 GB  (4 × 32 GB)", 4, 32), ("192 GB  (4 × 48 GB)", 4, 48)];

/// Film mode story: quiet at first, then a game starts and everything works hard.
fn film_load(n: &mut Now, t: f32) {
    let k = ((t - 10.5) / 1.5).clamp(0.0, 1.0);
    let k = k * k * (3.0 - 2.0 * k);
    let wob = |i: usize| (t * 3.1 + i as f32 * 1.7).sin() * 0.5 + 0.5;
    n.cpu_total = 7.0 + k * 66.0 + wob(0) * 6.0;
    let cn = n.cores.len().max(16);
    n.cores = (0..cn).map(|i| (4.0 + 10.0 * wob(i)) * (1.0 - k) + k * (45.0 + 50.0 * wob(i + 3))).collect();
    n.cpu_ghz = Some(4.4 + k * 1.3);
    if n.gpus.is_empty() {
        n.gpus.push(Default::default());
    }
    let g = &mut n.gpus[0];
    g.util = Some(3.0 + k * (93.0 + wob(5) * 3.0));
    g.temp = Some(38.0 + k * (28.0 + (t - 12.0).max(0.0) * 0.4));
    g.power = Some(24.0 + k * (290.0 + wob(7) * 25.0));
    g.fan = Some(k * 58.0);
    n.ram_used = ((11.0 + k * 27.0) * 1073741824.0) as u64;
}

/// Film mode camera path: (seconds) -> yaw, pitch, zoom, point looked at. Smooth through the keys.
fn film_camera(t: f32) -> (f32, f32, f32, [f32; 3]) {
    // t, yaw, pitch, zoom, target
    const K: [(f32, f32, f32, f32, [f32; 3]); 9] = [
        (0.0, 0.95, 0.02, 0.45, [22.0, 22.0, 8.0]),
        (3.0, 0.45, 0.10, 0.05, [22.0, 23.0, 8.0]),
        (5.5, 0.30, 0.26, -0.55, [18.5, 34.0, 6.0]),
        (8.0, 0.10, 0.22, -0.60, [12.0, 35.0, 8.0]),
        (10.5, 0.35, 0.16, -0.50, [16.0, 18.0, 12.0]),
        (14.0, -0.15, 0.10, -0.25, [18.0, 20.0, 10.0]),
        (17.0, -1.65, 0.08, -0.05, [0.0, 22.0, 8.0]),
        (19.5, -0.70, 0.14, 0.05, [20.0, 23.0, 8.0]),
        (22.0, 0.42, 0.08, 0.12, [22.0, 23.0, 8.0]),
    ];
    let i = K.iter().rposition(|k| k.0 <= t).unwrap_or(0).min(K.len() - 2);
    let (a, b) = (K[i], K[i + 1]);
    let pa = K[i.saturating_sub(1)];
    let pb = K[(i + 2).min(K.len() - 1)];
    let u = ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    let cr = |p0: f32, p1: f32, p2: f32, p3: f32| {
        let u2 = u * u;
        let u3 = u2 * u;
        0.5 * (2.0 * p1 + (-p0 + p2) * u + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
    };
    let tg = [0, 1, 2].map(|j| cr(pa.4[j], a.4[j], b.4[j], pb.4[j]));
    (cr(pa.1, a.1, b.1, pb.1), cr(pa.2, a.2, b.2, pb.2), cr(pa.3, a.3, b.3, pb.3), tg)
}

fn short_cpu(n: &str) -> String {
    let s = n.replace("(R)", "").replace("(TM)", "").replace("Intel Core", "Core").replace(" Processor", "");
    let s = s.split(" with ").next().unwrap_or(&s).trim().to_string();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl LivePage {
    pub fn ui(&mut self, ui: &mut Ui, _sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let now = live::get(&ctx);
        ui::page_header(ui, "Live PC", "The inside of this computer, live. What you see moves with the real readings from this PC.");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            self.show_bar(ui);
            let mut now_f = now.clone();
            if crate::util::FILM.get().is_some() {
                film_load(&mut now_f, self.film_frame.max(0) as f32 / 30.0);
            }
            let shown = if self.show { self.flex(&now_f) } else { now_f };
            if !self.scene3d(ui, &shown) {
                self.scene(ui, &shown);
            }
            ui.add_space(10.0);
            parts_cards(ui, &now);
        });
    }

    /// The switch and choices for show mode. Only the picture changes; the cards below and every
    /// other page keep showing this PC's real parts.
    fn show_bar(&mut self, ui: &mut Ui) {
        // for screenshots: SPARVYN_SHOW="cpu,gpu,ram" choice numbers
        if let Ok(v) = std::env::var("SPARVYN_SHOW") {
            let x: Vec<usize> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            if x.len() == 3 {
                self.show = true;
                (self.show_cpu, self.show_gpu, self.show_ram) = (x[0].min(4), x[1].min(4), x[2].min(4));
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let lbl = if self.show { "Show mode: on" } else { "Show mode" };
            if ui.add(egui::Button::new(egui::RichText::new(lbl).size(14.0)).selected(self.show).min_size(vec2(150.0, 32.0)).corner_radius(8.0)).on_hover_text("Show a bigger PC in this picture, just for fun. Your PC and the real details below do not change.").clicked() {
                self.show = !self.show;
            }
            if self.show {
                egui::ComboBox::from_id_salt("show_cpu").selected_text(SHOW_CPUS[self.show_cpu].0).show_ui(ui, |ui| {
                    for (i, (n, _)) in SHOW_CPUS.iter().enumerate() {
                        ui.selectable_value(&mut self.show_cpu, i, *n);
                    }
                });
                egui::ComboBox::from_id_salt("show_gpu").selected_text(short_gpu(SHOW_GPUS[self.show_gpu])).show_ui(ui, |ui| {
                    for (i, n) in SHOW_GPUS.iter().enumerate() {
                        ui.selectable_value(&mut self.show_gpu, i, short_gpu(n));
                    }
                });
                egui::ComboBox::from_id_salt("show_ram").selected_text(SHOW_RAMS[self.show_ram].0).show_ui(ui, |ui| {
                    for (i, (n, _, _)) in SHOW_RAMS.iter().enumerate() {
                        ui.selectable_value(&mut self.show_ram, i, *n);
                    }
                });
                ui.label(egui::RichText::new("Only this picture changes. The details below stay real.").size(12.0).color(Color32::from_gray(150)));
            }
        });
        ui.add_space(8.0);
    }

    /// A copy of the readings with the chosen bigger parts. Use stays real.
    fn flex(&self, now: &Now) -> Now {
        let mut n = now.clone();
        let mut st = n.stat.clone().unwrap_or_default();
        let (cpu, threads) = SHOW_CPUS[self.show_cpu];
        if threads > 0 {
            st.cpu = cpu.to_string();
            st.threads = threads as u32;
            if !now.cores.is_empty() {
                let k = now.cores.len();
                n.cores = (0..threads).map(|i| (now.cores[i % k] * (0.75 + 0.5 * ((i * 37 % 11) as f32 / 10.0))).min(100.0)).collect();
            }
        }
        if self.show_gpu > 0 {
            if n.gpus.is_empty() {
                n.gpus.push(Default::default());
            }
            n.gpus[0].name = SHOW_GPUS[self.show_gpu].to_string();
        }
        let (_, sticks, gb) = SHOW_RAMS[self.show_ram];
        if sticks > 0 {
            let first = st.sticks.first().cloned().unwrap_or_default();
            st.sticks = (0..sticks).map(|i| live::Stick { capacity: gb << 30, slot: format!("DIMM{i}"), ..first.clone() }).collect();
            st.slots = st.slots.max(sticks as u32);
            n.ram_total = (sticks as u64 * gb) << 30;
        }
        n.stat = Some(st);
        n
    }

    fn step(&mut self, now: &Now, t: f64) {
        let dt = if self.last_t == 0.0 { 0.016 } else { (t - self.last_t).clamp(0.0, 0.1) as f32 };
        self.last_t = t;
        let k = (dt * 4.0).min(1.0);
        if self.cores.len() != now.cores.len() {
            self.cores = now.cores.clone();
        }
        for (s, v) in self.cores.iter_mut().zip(&now.cores) {
            *s += (v - *s) * k;
        }
        let gu = now.gpus.first().and_then(|g| g.util).unwrap_or(0.0);
        self.gpu_util += (gu - self.gpu_util) * k;
        let ram = if now.ram_total > 0 { now.ram_used as f32 / now.ram_total as f32 } else { 0.0 };
        self.ram += (ram - self.ram) * k;
        let cpu = now.cpu_total / 100.0;
        // measured GPU fan speed; the others have no sensor in Windows, so they show the processor load
        let gfan = now.gpus.first().and_then(|g| g.fan).unwrap_or(0.0) / 100.0;
        self.fan_gpu += dt * gfan * 14.0;
        self.fan_cpu += dt * (2.2 + cpu * 9.0);
        self.fan_case += dt * (1.8 + cpu * 4.0);
        self.flow += dt * (0.05 + self.ram * 0.35);
        self.pulse += dt * (0.25 + cpu * 1.4);
        self.hue += dt * 0.06;
        self.air += dt * (0.10 + cpu * 0.30);
        self.gpu_fan_vis += (gfan - self.gpu_fan_vis) * k;
        self.gair += dt * (0.18 + gfan * 0.6 + self.gpu_util / 100.0 * 0.3);
    }

    fn scene(&mut self, ui: &mut Ui, now: &Now) {
        let w = ui.available_width();
        let h = (w * 0.52).clamp(440.0, 660.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::drag());
        let t = ui.input(|i| i.time);
        self.step(now, t);
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw = (self.yaw + d.x * 0.008).clamp(-1.25, 1.25);
            self.pitch = (self.pitch + d.y * 0.006).clamp(-0.45, 0.75);
            self.last_drag = t;
        } else if t - self.last_drag > 6.0 {
            self.auto_t += 0.016;
            let a = self.auto_t;
            let ty = 0.42 * (a * 0.22).sin() as f32;
            let tp = 0.08 + 0.22 * (a * 0.17).sin() as f32;
            self.yaw += (ty - self.yaw) * 0.02;
            self.pitch += (tp - self.pitch) * 0.02;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        ui.ctx().request_repaint();
        let painter = ui.painter_at(rect);
        // background: dark room with a soft purple light
        let mut bg = Mesh::default();
        let (top, bot) = (Color32::from_rgb(0x0A, 0x0D, 0x18), Color32::from_rgb(0x16, 0x10, 0x26));
        bg.colored_vertex(rect.left_top(), top);
        bg.colored_vertex(rect.right_top(), top);
        bg.colored_vertex(rect.right_bottom(), bot);
        bg.colored_vertex(rect.left_bottom(), bot);
        bg.add_triangle(0, 1, 2);
        bg.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(bg));

        let cam = Cam { yaw: self.yaw, pitch: self.pitch, dist: 125.0, target: [22.0, 24.5, 8.0], f: h * 2.05, c: rect.center() + vec2(0.0, 6.0) };
        let mut s = Scene { cam, items: Vec::new(), bias: 0.0 };
        let stat = now.stat.clone().unwrap_or_default();
        let wall = Rgba(0.58, 0.56, 0.72, 1.0);
        let dark = Rgba(0.10, 0.11, 0.14, 1.0);
        let steel = Rgba(0.30, 0.32, 0.37, 1.0);
        // case shell
        s.bias = 1000.0;
        s.cube([0.0, 0.0, -1.2], [44.0, 47.0, 0.0], wall, false);
        s.cube([0.0, 47.0, -1.2], [44.0, 48.0, 22.0], wall.shade(0.95), false);
        s.cube([-1.0, 0.0, -1.2], [0.0, 48.0, 22.0], wall.shade(0.92), false);
        s.cube([44.0, 0.0, -1.2], [45.0, 48.0, 22.0], wall.shade(0.9), false);
        s.cube([0.0, 0.0, 0.0], [44.0, 11.0, 22.0], Rgba(0.55, 0.54, 0.66, 1.0), false);
        s.bias = 0.0;
        // motherboard and its parts
        s.cube([5.0, 13.0, 0.0], [31.0, 45.0, 0.5], dark, false);
        for (i, y) in [17.0f32, 24.0, 30.0, 39.0].iter().enumerate() {
            let c = Rgba(0.20, 0.55, 0.65, 0.35 + 0.05 * i as f32);
            s.cube([6.0, *y, 0.5], [30.0, y + 0.12, 0.55], c, true);
        }
        s.cube([5.2, 34.0, 0.5], [8.6, 44.6, 3.2], steel, false); // rear I/O cover
        s.cube([8.8, 40.6, 0.5], [19.5, 44.4, 2.4], steel.shade(0.9), false); // power stage heatsink
        s.cube([22.0, 14.0, 0.5], [29.5, 18.5, 1.6], steel.shade(1.1), false); // chipset heatsink
        s.cube([9.0, 21.4, 0.5], [27.0, 23.0, 1.2], steel.shade(1.2), false); // M.2 SSD heatsink
        s.cube([30.0, 25.0, 0.5], [31.0, 33.0, 2.6], Rgba(0.15, 0.15, 0.17, 1.0), false); // 24-pin
        // processor: one cell per thread, lit by its load
        let (cx0, cy0, cx1, cy1) = (12.6, 31.6, 17.4, 36.4);
        s.cube([cx0 - 0.6, cy0 - 0.6, 0.5], [cx1 + 0.6, cy1 + 0.6, 0.8], Rgba(0.22, 0.22, 0.24, 1.0), false);
        s.cube([cx0, cy0, 0.8], [cx1, cy1, 1.05], Rgba(0.70, 0.71, 0.74, 1.0), false);
        let n = self.cores.len().max(1);
        let cols = (n as f32).sqrt().ceil() as usize;
        let rows = n.div_ceil(cols);
        let (cw, chh) = ((cx1 - cx0) / cols as f32, (cy1 - cy0) / rows as f32);
        for (i, u) in self.cores.iter().enumerate() {
            let (cx, cy) = (i % cols, i / cols);
            let x = cx0 + cx as f32 * cw;
            let y = cy1 - (cy + 1) as f32 * chh;
            let l = (u / 100.0).clamp(0.0, 1.0);
            let col = Rgba(0.05, 0.25, 0.40, 1.0).mix(Rgba(0.0, 0.90, 1.0, 1.0), (l * 2.0).min(1.0)).mix(Rgba(1.0, 0.45, 0.10, 1.0), ((l - 0.6) * 2.5).max(0.0));
            s.poly(&[[x + 0.12, y + 0.12, 1.07], [x + cw - 0.12, y + 0.12, 1.07], [x + cw - 0.12, y + chh - 0.12, 1.07], [x + 0.12, y + chh - 0.12, 1.07]], &[col; 4], None, -0.05);
        }
        let heat = (now.cpu_total / 100.0).clamp(0.0, 1.0);
        s.glow([15.0, 34.0, 1.6], 3.2 + heat * 3.0, Rgba(0.1, 0.8, 1.0, 1.0).mix(Rgba(1.0, 0.35, 0.1, 1.0), heat * 1.4), -0.3);
        // tower cooler: see-through fins over the processor
        let mut y = 27.0;
        while y < 43.0 {
            s.cube([11.6, y, 1.6], [18.4, y + 0.3, 15.0], Rgba(0.82, 0.84, 0.88, 0.30), false);
            y += 1.0;
        }
        for x in [13.0f32, 15.0, 17.0] {
            s.cube([x - 0.35, 43.0, 4.0], [x + 0.35, 43.8, 13.0], Rgba(0.72, 0.45, 0.30, 1.0), false); // heat pipes
        }
        s.fan([19.0, 35.0, 8.3], 0, 6.4, self.fan_cpu, Some(self.hue), Rgba(0.14, 0.14, 0.17, 1.0), Rgba(0.95, 0.95, 1.0, 0.45));
        // memory slots and sticks with flowing light
        let slots = (stat.slots.max(stat.sticks.len() as u32)).clamp(2, 8) as usize;
        let sticks = stat.sticks.len().max(if now.ram_total > 0 { 1 } else { 0 });
        let used: Vec<usize> = if sticks * 2 == slots { (0..sticks).map(|i| i * 2 + 1).collect() } else { (0..sticks).collect() };
        for i in 0..slots {
            let x = 22.2 + i as f32 * 1.35;
            s.cube([x, 26.8, 0.5], [x + 0.75, 42.2, 1.1], Rgba(0.16, 0.17, 0.20, 1.0), false);
            if let Some(k) = used.iter().position(|u| *u == i) {
                s.cube([x + 0.07, 27.2, 1.1], [x + 0.68, 41.8, 4.6], Rgba(0.08, 0.08, 0.10, 1.0), false);
                let (flow, ram) = (self.flow, self.ram);
                s.bar_y([x + 0.12, 27.2, 4.6], [x + 0.63, 41.8, 5.7], 14, |tt| hue(flow + tt * 0.55 + k as f32 * 0.18, 0.80, 0.6 + ram * 0.4));
                s.glow([x + 0.37, 34.5, 6.0], 1.8, hue(self.flow + 0.25 + k as f32 * 0.18, 0.7, 1.0).a(0.7), -0.2);
            }
        }
        // data moving between the processor, memory and graphics card
        let paths: [(&[V3], f32, Rgba); 3] = [
            (&[[17.5, 34.0, 0.6], [21.0, 34.0, 0.6], [21.0, 30.0, 0.6], [23.0, 30.0, 0.6]], self.pulse, Rgba(0.2, 0.95, 1.0, 1.0)),
            (&[[15.0, 31.5, 0.6], [15.0, 26.0, 0.6], [20.0, 26.0, 0.6], [20.0, 20.6, 0.6]], self.pulse * 0.6 + self.gpu_util * 0.01, Rgba(0.5, 1.0, 0.4, 1.0)),
            (&[[17.5, 32.0, 0.6], [24.0, 24.0, 0.6], [26.0, 18.5, 0.6]], self.pulse * 0.4, Rgba(1.0, 0.6, 0.9, 1.0)),
        ];
        for (pts, ph, col) in paths {
            let segs: Vec<f32> = pts.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt()).collect();
            let total: f32 = segs.iter().sum();
            for k in 0..4 {
                let mut d = ((ph + k as f32 / 4.0).fract()) * total;
                for (i, l) in segs.iter().enumerate() {
                    if d <= *l {
                        let t = d / l;
                        let p = [pts[i][0] + (pts[i + 1][0] - pts[i][0]) * t, pts[i][1] + (pts[i + 1][1] - pts[i][1]) * t, 0.6];
                        s.glow(p, 0.9, col.a(1.0), -0.4);
                        break;
                    }
                    d -= l;
                }
            }
        }
        // graphics card
        let gu = (self.gpu_util / 100.0).clamp(0.0, 1.0);
        s.glow([20.5, 11.2, 9.0], 9.0 + gu * 6.0, Rgba(0.3, 1.0, 0.55, 0.55 + gu * 0.45), 4.0);
        s.cube([4.0, 15.0, 0.5], [37.5, 20.8, 15.0], Rgba(0.09, 0.09, 0.11, 1.0), false);
        s.cube([4.0, 20.8, 0.6], [37.5, 21.2, 14.6], Rgba(0.22, 0.23, 0.26, 1.0), false); // backplate
        s.cube([4.2, 19.6, 15.0], [37.3, 20.0, 15.25], Rgba(0.3, 0.95, 0.6, 0.5 + gu * 0.5), true); // light strip
        s.cube([28.0, 21.2, 9.5], [33.5, 22.6, 12.5], Rgba(0.12, 0.12, 0.13, 1.0), false); // power plug
        for (i, x) in [10.0f32, 20.75, 31.5].iter().enumerate() {
            s.fan([*x, 14.95, 7.75], 1, 4.9, self.fan_gpu + i as f32 * 0.7, None, Rgba(0.12, 0.12, 0.14, 1.0), Rgba(0.55, 0.56, 0.60, 0.95));
        }
        // case fans
        s.fan([0.7, 35.0, 10.5], 0, 6.6, -self.fan_case, None, Rgba(0.72, 0.72, 0.80, 1.0), Rgba(0.35, 0.33, 0.45, 0.85));
        for (i, y) in [18.5f32, 30.0, 41.5].iter().enumerate() {
            s.fan([43.3, *y, 10.5], 0, 5.5, self.fan_case + i as f32, Some(self.hue + 0.3 + i as f32 * 0.12), Rgba(0.10, 0.10, 0.13, 1.0), Rgba(0.9, 0.85, 1.0, 0.35));
        }
        let cam_copy = Cam { yaw: s.cam.yaw, pitch: s.cam.pitch, dist: s.cam.dist, target: s.cam.target, f: s.cam.f, c: s.cam.c };
        s.paint(&painter);

        // labels
        let pr = |p: V3| cam_copy.proj(p).0;
        let cyan = Color32::from_rgb(0x3D, 0xE1, 0xFF);
        let green = Color32::from_rgb(0x4A, 0xF2, 0x8F);
        let pink = Color32::from_rgb(0xFF, 0x6F, 0xD8);
        let amber = Color32::from_rgb(0xFF, 0xC1, 0x4D);
        let violet = Color32::from_rgb(0xB0, 0x8C, 0xFF);
        let ghz = now.cpu_ghz.map(|g| format!("  ·  {g:.2} GHz")).unwrap_or_default();
        let cpu_name = if stat.cpu.is_empty() { "Processor".into() } else { short_cpu(&stat.cpu) };
        let pt = tag(&painter, rect, pr([12.0, 42.0, 15.0]), vec2(-150.0, -40.0), "PROCESSOR", &format!("{cpu_name}  ·  {:.0}%{ghz}", now.cpu_total), cyan);
        // one cell per thread, like a heat map of the chip under the cooler
        if !self.cores.is_empty() {
            let n = self.cores.len();
            let per_row = n.min(16);
            let cell = ((pt.width() - 20.0) / per_row as f32).min(18.0);
            let rows = n.div_ceil(per_row);
            let box_r = Rect::from_min_size(pt.left_bottom() + vec2(0.0, 6.0), vec2(pt.width(), 26.0 + rows as f32 * (cell + 2.0)));
            painter.rect_filled(box_r, 8.0, Color32::from_rgba_unmultiplied(10, 13, 24, 215));
            painter.rect_stroke(box_r, 8.0, Stroke::new(1.0, cyan.gamma_multiply(0.6)), egui::StrokeKind::Inside);
            painter.text(box_r.left_top() + vec2(10.0, 6.0), egui::Align2::LEFT_TOP, format!("{n} THREADS, LIVE"), FontId::new(10.5, FontFamily::Name("semibold".into())), cyan);
            for (i, u) in self.cores.iter().enumerate() {
                let (cx, cy) = (i % per_row, i / per_row);
                let l = (u / 100.0).clamp(0.0, 1.0);
                let col = Rgba(0.05, 0.22, 0.36, 1.0).mix(Rgba(0.0, 0.90, 1.0, 1.0), (l * 2.0).min(1.0)).mix(Rgba(1.0, 0.45, 0.10, 1.0), ((l - 0.6) * 2.5).max(0.0));
                let c0 = box_r.left_top() + vec2(10.0 + cx as f32 * (cell + 2.0) - 0.0, 22.0 + cy as f32 * (cell + 2.0));
                let cr = Rect::from_min_size(c0, vec2(cell - 2.0, cell));
                painter.rect_filled(cr, 3.0, col.c());
                let fill = Rect::from_min_max(pos2(cr.left(), cr.bottom() - cr.height() * l), cr.right_bottom());
                painter.rect_filled(fill, 3.0, col.shade(1.3).a(0.9).c());
            }
        }
        let ram_t = format!("{} of {}  ·  {} sticks", fmt_bytes(now.ram_used), fmt_bytes(now.ram_total), stat.sticks.len());
        let _ = tag(&painter, rect, pr([23.5, 41.8, 5.7]), vec2(70.0, -80.0), "MEMORY", &ram_t, pink);
        if let Some(g) = now.gpus.first() {
            let mut b = short_gpu(&g.name);
            if let Some(u) = g.util {
                b += &format!("  ·  {u:.0}%");
            }
            if let Some(tc) = g.temp {
                b += &format!("  ·  {tc:.0} °C");
            }
            if let Some(f) = g.fan {
                b += &if f < 1.0 { "  ·  fans resting".to_string() } else { format!("  ·  fans {f:.0}%") };
            }
            let _ = tag(&painter, rect, pr([36.0, 18.0, 15.0]), vec2(60.0, 40.0), "GRAPHICS CARD", &b, green);
        }
        if !stat.board.is_empty() {
            let _ = tag(&painter, rect, pr([6.0, 15.0, 0.6]), vec2(-80.0, 70.0), "MOTHERBOARD", &format!("{} {}", stat.board_maker.replace("ASUSTeK COMPUTER INC.", "ASUS"), stat.board), violet);
        }
        let fan_txt = match now.fans().count() {
            0 => "3 front + 1 rear (no speed sensor in Windows)".to_string(),
            k => format!("{k} fan sensors read"),
        };
        let _ = tag(&painter, rect, pr([43.3, 41.5, 16.0]), vec2(50.0, 70.0), "CASE FANS", &fan_txt, amber);

        let (dot, word) = if self.show { (Color32::from_rgb(255, 193, 77), "SHOW MODE") } else { (Color32::from_rgb(255, 70, 70), "LIVE") };
        painter.circle_filled(rect.left_top() + vec2(20.0, 20.0), 5.0, dot.gamma_multiply(0.6 + 0.4 * ((t * 3.0).sin() as f32 * 0.5 + 0.5)));
        painter.text(rect.left_top() + vec2(32.0, 20.0), egui::Align2::LEFT_CENTER, word, FontId::new(13.0, FontFamily::Name("semibold".into())), Color32::WHITE);
        painter.text(rect.right_top() + vec2(-14.0, 20.0), egui::Align2::RIGHT_CENTER, "Drag to turn the PC", FontId::proportional(12.0), Color32::from_gray(170));
        if now.stat.is_none() {
            painter.text(rect.center_bottom() + vec2(0.0, -18.0), egui::Align2::CENTER_CENTER, "Reading the parts of this PC...", FontId::proportional(13.0), Color32::from_gray(200));
        }
    }

}

/// The cards that name and explain every part; also shown on the Hardware page.
pub fn parts_cards(ui: &mut Ui, now: &Now) {
    {
        let stat = now.stat.clone().unwrap_or_default();
        let mut cells: Vec<ui::Cell<'_>> = Vec::new();
        // processor
        let stat = stat.clone();
        let st0 = stat.clone();
        cells.push(Box::new(move |ui: &mut Ui, w: f32| {
            let stat = &st0;
            ui::cell_card(ui, w, |ui| {
                ui.label(ui::semibold("Processor", 15.0));
                if !stat.cpu.is_empty() {
                    ui.label(short_cpu(&stat.cpu));
                    ui::small(ui, format!("{} cores, {} threads  ·  socket {}  ·  base {:.1} GHz", stat.cores, stat.threads, stat.socket, stat.mhz as f32 / 1000.0));
                }
                let busiest = now.cores.iter().cloned().fold(0.0, f32::max);
                let (tone, word) = if now.cpu_total < 30.0 { (Tone::Good, "Relaxed") } else if now.cpu_total < 75.0 { (Tone::Info, "Working") } else { (Tone::Warn, "Working hard") };
                ui::status_line(ui, tone, &format!("{word}: {:.0}% in use{}, busiest thread {busiest:.0}%", now.cpu_total, now.cpu_ghz.map(|g| format!(" at {g:.2} GHz")).unwrap_or_default()));
                match now.cpu_temp() {
                    Some(t) => ui::status_line(ui, if t > 90.0 { Tone::Bad } else if t > 80.0 { Tone::Warn } else { Tone::Good }, &format!("Temperature {t:.0} °C")),
                    None => ui::small(ui, "Processor temperature: Windows has no reading for it. If a sensor tool such as LibreHardwareMonitor is running, it shows up here."),
                }
            });
        }));
        // graphics
        for g in now.gpus.clone() {
            cells.push(Box::new(move |ui: &mut Ui, w: f32| {
                ui::cell_card(ui, w, |ui| {
                    ui.label(ui::semibold("Graphics card", 15.0));
                    ui.label(&g.name);
                    ui::small(ui, format!("Driver {}", g.driver));
                    if let Some(t) = g.temp {
                        let (tone, word) = if t < 60.0 { (Tone::Good, "cool") } else if t < 80.0 { (Tone::Info, "warm") } else { (Tone::Warn, "hot") };
                        ui::status_line(ui, tone, &format!("Temperature {t:.0} °C ({word})"));
                    }
                    if let Some(u) = g.util {
                        ui.label(format!("In use {u:.0}%{}", g.clock.map(|c| format!("  ·  {c:.0} MHz")).unwrap_or_default()));
                    }
                    if let (Some(mu), Some(mt)) = (g.mem_used, g.mem_total) {
                        ui.label(format!("Video memory {:.1} of {:.1} GB{}", mu / 1024.0, mt / 1024.0, g.mem_clock.map(|c| format!("  ·  {c:.0} MHz")).unwrap_or_default()));
                    } else if let Some(mt) = g.mem_total {
                        ui.label(format!("Video memory {:.1} GB", mt / 1024.0));
                    }
                    if let Some(p) = g.power {
                        ui.label(format!("Power {p:.0} W{}", g.power_limit.map(|l| format!(" of {l:.0} W")).unwrap_or_default()));
                    }
                    match g.fan {
                        Some(f) if f < 1.0 => ui::status_line(ui, Tone::Good, "Fans stopped: the card is cool, so it keeps them still and silent."),
                        Some(f) => ui::status_line(ui, Tone::Info, &format!("Fans at {f:.0}%")),
                        None if !g.nvidia => ui::small(ui, "Temperature and fan speed are only reported by NVIDIA's driver tool."),
                        None => {}
                    }
                });
            }));
        }
        // each memory stick
        let total = now.ram_total;
        let used = now.ram_used;
        let n = stat.sticks.len().max(1) as u64;
        for (i, st) in stat.sticks.iter().cloned().enumerate() {
            cells.push(Box::new(move |ui: &mut Ui, w: f32| {
                ui::cell_card(ui, w, |ui| {
                    ui.label(ui::semibold(format!("Memory stick {}", i + 1), 15.0));
                    ui.label(format!("{} {}  ·  {} {}", st.maker, st.part, fmt_bytes(st.capacity), st.kind_name()));
                    ui::small(ui, format!("Slot {}", st.slot));
                    let share = if total > 0 { (used as u128 * st.capacity as u128 / total as u128) as u64 } else { used / n };
                    ui::status_line(ui, Tone::Good, &format!("Working. Holds about {} of its {} right now", fmt_bytes(share), fmt_bytes(st.capacity)));
                    ui::small(ui, "The sticks work as a pair (dual channel), so data is spread across both.");
                    if st.configured > 0 && st.speed > st.configured + 200 {
                        ui::status_line(ui, Tone::Info, &format!("Runs at {} MT/s, rated {} MT/s. Turning on XMP in the BIOS gives the full speed.", st.configured, st.speed));
                    } else if st.configured > 0 {
                        ui.label(format!("Speed {} MT/s", st.configured));
                    }
                });
            }));
        }
        // motherboard and its parts
        let st2 = stat.clone();
        cells.push(Box::new(move |ui: &mut Ui, w: f32| {
            ui::cell_card(ui, w, |ui| {
                ui.label(ui::semibold("Motherboard", 15.0));
                if st2.board.is_empty() {
                    ui::spinner_line(ui, "Reading...");
                    return;
                }
                ui.label(format!("{} {}", st2.board_maker.replace("ASUSTeK COMPUTER INC.", "ASUS"), st2.board));
                let mut rows: Vec<(String, String)> = Vec::new();
                if let Some(c) = st2.chipset() {
                    rows.push(("Chipset".into(), c));
                }
                rows.push(("Processor socket".into(), st2.socket.clone()));
                rows.push(("Memory slots".into(), format!("{} used of {}", st2.sticks.len(), st2.slots)));
                rows.push(("BIOS".into(), format!("{}  ({})", st2.bios, st2.bios_date)));
                for n in &st2.net {
                    rows.push((if n.to_lowercase().contains("wi-fi") || n.to_lowercase().contains("wireless") { "Wi-Fi".into() } else { "Network".into() }, n.clone()));
                }
                for b in &st2.bluetooth {
                    rows.push(("Bluetooth".into(), b.clone()));
                }
                for a in &st2.audio {
                    rows.push(("Sound".into(), a.clone()));
                }
                for d in &st2.drives {
                    rows.push((format!("Drive ({})", if d.bus == "NVMe" { "M.2 NVMe" } else { d.bus.as_str() }), format!("{}  ·  {}", d.name, fmt_bytes(d.size))));
                }
                egui::Grid::new("board").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(egui::RichText::new(k).small().color(ui::pal(ui).muted));
                        ui.label(egui::RichText::new(v).small());
                        ui.end_row();
                    }
                });
                let year = st2.bios_date.get(..4).and_then(|y| y.parse::<i32>().ok()).unwrap_or(9999);
                let now_y = chrono::Local::now().format("%Y").to_string().parse::<i32>().unwrap_or(2026);
                if now_y - year >= 2 {
                    ui::status_line(ui, Tone::Info, "The BIOS is two or more years old. The board maker's site may have a newer one.");
                }
            });
        }));
        // fans and temperatures
        let fans: Vec<(String, f32)> = now.fans().map(|f| (f.label.clone(), f.value)).collect();
        let temps: Vec<(String, f32)> = now.temps().map(|f| (f.label.clone(), f.value)).collect();
        let gfan = now.gpus.first().and_then(|g| g.fan);
        cells.push(Box::new(move |ui: &mut Ui, w: f32| {
            ui::cell_card(ui, w, |ui| {
                ui.label(ui::semibold("Fans and temperatures", 15.0));
                if let Some(f) = gfan {
                    ui.label(format!("Graphics card fans: {f:.0}%"));
                }
                for (l, v) in &fans {
                    ui.label(format!("{l}: {v:.0} RPM"));
                }
                for (l, v) in &temps {
                    ui.label(format!("{l}: {v:.0} °C"));
                }
                if fans.is_empty() {
                    ui::small(ui, "Windows cannot read the processor and case fan speeds by itself. In the 3D view those fans turn with the processor load, not a measured speed. Run a sensor tool such as LibreHardwareMonitor and the real speeds appear here.");
                }
            });
        }));
        ui::flow(ui, 330.0, cells);
    }
}

fn rainbow(h: f32) -> [f32; 3] {
    let f = |o: f32| (((h * 6.0 + o).rem_euclid(6.0) - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    [f(0.0), f(4.0), f(2.0)]
}

fn threads_panel(painter: &egui::Painter, pt: Rect, cores: &[f32], cyan: Color32) {
    if cores.is_empty() {
        return;
    }
    let n = cores.len();
    let per_row = n.min(16);
    let bw = pt.width().max(320.0);
    let cell = ((bw - 20.0) / per_row as f32).min(18.0);
    let rows = n.div_ceil(per_row);
    let box_r = Rect::from_min_size(pt.left_bottom() + vec2(0.0, 6.0), vec2(bw, 26.0 + rows as f32 * (cell + 2.0)));
    painter.rect_filled(box_r, 8.0, Color32::from_rgba_unmultiplied(10, 13, 24, 215));
    painter.rect_stroke(box_r, 8.0, Stroke::new(1.0, cyan.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    painter.text(box_r.left_top() + vec2(10.0, 6.0), egui::Align2::LEFT_TOP, format!("{n} THREADS, LIVE"), FontId::new(10.5, FontFamily::Name("semibold".into())), cyan);
    for (i, u) in cores.iter().enumerate() {
        let (cx, cy) = (i % per_row, i / per_row);
        let l = (u / 100.0).clamp(0.0, 1.0);
        let col = Rgba(0.05, 0.22, 0.36, 1.0).mix(Rgba(0.0, 0.90, 1.0, 1.0), (l * 2.0).min(1.0)).mix(Rgba(1.0, 0.45, 0.10, 1.0), ((l - 0.6) * 2.5).max(0.0));
        let c0 = box_r.left_top() + vec2(10.0 + cx as f32 * (cell + 2.0), 22.0 + cy as f32 * (cell + 2.0));
        let cr = Rect::from_min_size(c0, vec2(cell - 2.0, cell));
        painter.rect_filled(cr, 3.0, col.shade(0.5).c());
        let fill = Rect::from_min_max(pos2(cr.left(), cr.bottom() - cr.height() * l.max(0.05)), cr.right_bottom());
        painter.rect_filled(fill, 3.0, col.c());
    }
}

impl LivePage {
    fn camera(&mut self, resp: &egui::Response, t: f64) {
        let shot = crate::util::SHOT_MODE.load(std::sync::atomic::Ordering::Relaxed);
        // fixed angle for screenshots: SPARVYN_CAM="yaw,pitch"
        if let Some((y, p)) = std::env::var("SPARVYN_CAM").ok().and_then(|v| {
            let mut it = v.split(',').filter_map(|x| x.trim().parse::<f32>().ok());
            Some((it.next()?, it.next()?))
        }) {
            self.yaw = y;
            self.pitch = p;
            if let Some(z) = std::env::var("SPARVYN_ZOOM").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
                self.zoom = z;
            }
            return;
        }
        if !shot && resp.hovered() {
            let z = resp.ctx.input(|i| i.zoom_delta());
            if z != 1.0 {
                self.zoom = (self.zoom - z.ln()).clamp(-0.65, 0.45);
            }
        }
        if resp.double_clicked() && !shot {
            self.zoom = 0.0;
            self.yaw = -0.12;
            self.pitch = 0.10;
            self.last_drag = t;
        }
        if resp.dragged() && !shot {
            let d = resp.drag_delta();
            // all the way round, so the back can be seen too
            self.yaw = (self.yaw + d.x * 0.008 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            self.pitch = (self.pitch + d.y * 0.006).clamp(-0.5, 0.8);
            self.last_drag = t;
        } else if t - self.last_drag > 3.0 {
            self.auto_t += 0.016;
            let a = self.auto_t;
            let ty = -0.12 + 0.5 * (a * 0.20).sin() as f32;
            let tp = 0.10 + 0.24 * (a * 0.15).sin() as f32;
            self.yaw += (ty - self.yaw) * 0.02;
            self.pitch += (tp - self.pitch) * 0.02;
        }
    }

    /// Air moving through the case: cool air in at the front fans, warmer air out of the back fan.
    /// The warmer the processor works, the more orange the air turns on its way out.
    fn air_flow(&self, eye: [f32; 3], target: [f32; 3], load: f32) -> Vec<f32> {
        let hash = |n: u32| -> f32 {
            let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
            x ^= x >> 15;
            x = x.wrapping_mul(0x2C1B_3C6D);
            x ^= x >> 12;
            (x & 0xFFFF) as f32 / 65535.0
        };
        let view = gl3d::norm([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
        let mut v = Vec::with_capacity(420 * 6 * 16);
        // one soft streak, stretched along the way the air moves
        let mut streak = |p: [f32; 3], vel: [f32; 3], len: f32, wid: f32, col: [f32; 3], alpha: f32| {
            let a = gl3d::norm(vel);
            let sd = gl3d::norm(gl3d::cross(a, view));
            for (cx, cy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let q = [0, 1, 2].map(|i| p[i] + a[i] * cx * len + sd[i] * cy * wid);
                v.extend_from_slice(&q);
                v.extend_from_slice(&[cx, cy, 0.0]);
                v.extend_from_slice(&[0.0, 0.0, 0.0]);
                v.extend_from_slice(&col);
                v.extend_from_slice(&[alpha, 0.0, 9.0, 0.0]);
            }
        };
        let bez = |a: [f32; 3], c: [f32; 3], b: [f32; 3], t: f32| -> ([f32; 3], [f32; 3]) {
            let u = 1.0 - t;
            let p = [0, 1, 2].map(|i| u * u * a[i] + 2.0 * u * t * c[i] + t * t * b[i]);
            let d = [0, 1, 2].map(|i| 2.0 * u * (c[i] - a[i]) + 2.0 * t * (b[i] - c[i]));
            (p, d)
        };
        let cool = [0.22, 0.62, 1.5];
        let warm = [1.7, 0.55 + 0.3 * (1.0 - load), 0.12];
        let rear = pm::REAR_FAN.0;
        let cf = pm::COOLER_FAN.0;
        // 1. cool air in at the front, through the processor cooler, warm air out of the back
        for (fi, fc) in pm::FRONT_FANS.iter().enumerate() {
            for k in 0..90u32 {
                let id = fi as u32 * 1000 + k;
                let h = |o: u32| hash(id * 7 + o);
                let tt = (self.air * (0.75 + 0.5 * h(1)) + h(2)).fract();
                let (a, rr) = (h(3) * 6.283, h(4).sqrt() * pm::FRONT_R * 0.85);
                let s0 = [fc[0] - 1.0, fc[1] + a.sin() * rr, fc[2] + a.cos() * rr];
                let (b, br) = (h(5) * 6.283, h(6).sqrt() * pm::COOLER_FAN.1 * 0.8);
                // half of the air goes through the cooler, the rest rises past the memory
                let through = h(7) < 0.55;
                let mid = if through { [cf[0] + 5.5, cf[1] + b.sin() * br, cf[2] + b.cos() * br] } else { [24.0 + h(8) * 6.0, 40.0 + h(9) * 5.0, 4.0 + h(10) * 14.0] };
                let (e0, er) = (h(11) * 6.283, h(12).sqrt() * pm::REAR_FAN.1 * 0.8);
                let e = [rear[0] - 4.0, rear[1] + e0.sin() * er, rear[2] + e0.cos() * er];
                let split = 0.55;
                let (p, d, seg2) = if tt < split {
                    let c1 = [33.0, (s0[1] + mid[1]) * 0.5 + 3.0, (s0[2] + mid[2]) * 0.5];
                    let (p, d) = bez(s0, c1, mid, tt / split);
                    (p, d, false)
                } else {
                    let c2 = [(mid[0] + e[0]) * 0.5, mid[1].max(e[1]) + 1.5, (mid[2] + e[2]) * 0.5];
                    let (p, d) = bez(mid, c2, e, (tt - split) / (1.0 - split));
                    (p, d, true)
                };
                let fade = (tt * 10.0).min(1.0) * ((1.0 - tt) * 8.0).min(1.0);
                let hot = if seg2 { (0.35 + (tt - split) * 1.4).min(1.0) * (0.3 + 0.7 * load) } else { 0.0 };
                let spark = if h(13) > 0.92 { 2.2 } else { 1.0 };
                let col = [0, 1, 2].map(|i| (cool[i] + (warm[i] - cool[i]) * hot) * spark);
                let speed = if seg2 && through { 1.6 } else { 1.0 };
                let len = (0.35 + 0.5 * h(14)) * speed;
                streak(p, d, len, 0.09 + 0.06 * h(15), col, 0.42 * fade);
            }
        }
        // 2. the graphics card pushes air down and out to both sides; more when it works harder
        let gfan = (self.gpu_fan_vis).clamp(0.0, 1.0);
        let gn = (30.0 + 110.0 * gfan.max(self.gpu_util / 100.0)) as u32;
        let gcol = [0.35, 1.5, 0.75];
        for (fi, fc) in pm::GPU_FANS.iter().enumerate() {
            for k in 0..gn / 3 {
                let id = 5000 + fi as u32 * 300 + k;
                let h = |o: u32| hash(id * 7 + o);
                let tt = (self.gair * (0.7 + 0.6 * h(1)) + h(2)).fract();
                let a = h(3) * 6.283;
                let r0 = 0.5 + h(4) * pm::GPU_R * 0.8;
                let s0 = [fc[0] + a.cos() * r0, fc[1] - 0.6, fc[2] + a.sin() * r0];
                let out = [a.cos(), -0.25 - h(5) * 0.3, a.sin()];
                let dist = 4.0 + 9.0 * tt;
                let p = [s0[0] + out[0] * dist, (s0[1] + out[1] * dist).max(11.3), s0[2] + out[2] * dist];
                let fade = (tt * 6.0).min(1.0) * (1.0 - tt).powf(1.5);
                let col = [0, 1, 2].map(|i| gcol[i] * (0.6 + 0.5 * (self.gpu_util / 100.0)));
                streak(p, out, 0.30 + 0.3 * h(6), 0.08, col, 0.38 * fade);
            }
        }
        v
    }

    /// The real 3D view on the graphics card. Returns false when this PC cannot run it.
    fn scene3d(&mut self, ui: &mut Ui, now: &Now) -> bool {
        if matches!(self.gl.lock().unwrap().as_ref(), Some(Err(_))) {
            return false;
        }
        let w = ui.available_width();
        let h = (w * 0.56).clamp(460.0, 720.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        let film = crate::util::FILM.get().cloned();
        let t = match &film {
            Some(_) => 100.0 + self.film_frame as f64 / 30.0,
            None => ui.input(|i| i.time),
        };
        if self.open_t == 0.0 || t - self.last_t > 0.5 {
            self.open_t = t;
        }
        self.step(now, t);
        self.camera(&resp, t);
        let mut target = [21.0, 24.0, 7.0];
        let mut fov = 0.60;
        let mut aspect = w / h;
        if film.is_some() {
            let (y, p, z, tg) = film_camera(self.film_frame.max(0) as f32 / 30.0);
            (self.yaw, self.pitch, self.zoom, target) = (y, p, z, tg);
            fov = 0.78;
            aspect = 1080.0 / 1920.0;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        ui.ctx().request_repaint();
        let stat = now.stat.clone().unwrap_or_default();
        let sticks = if stat.sticks.is_empty() { 2 } else { stat.sticks.len() };
        let slots = if stat.slots == 0 { 4 } else { (stat.slots as usize).max(sticks) }.clamp(2, 8);
        if self.meshes.is_none() || self.mesh_key != (slots, sticks) {
            let (a, b) = pm::scene(slots, sticks);
            let (c, d) = pm::rotors();
            self.meshes = Some(std::sync::Arc::new([a, b, c, d]));
            self.mesh_key = (slots, sticks);
            *self.gl.lock().unwrap() = None;
        }
        let dist = 112.0 * self.zoom.exp();
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let eye = [target[0] + dist * sy * cp, target[1] + dist * sp, target[2] + dist * cy * cp];
        let vp = mul(&gl3d::perspective(fov, aspect, 5.0, 600.0), &gl3d::look_at(eye, target, [0.0, 1.0, 0.0]));
        let hue = self.hue;
        let hue_at = |idx: f32, p: [f32; 3]| (hue + idx * 0.17 + p[1] * 0.03 + p[0] * 0.01).rem_euclid(1.0);
        let sc = |c: [f32; 3], k: f32| [c[0] * k, c[1] * k, c[2] * k];
        let load = (now.cpu_total / 100.0).clamp(0.0, 1.0);
        let gu = (self.gpu_util / 100.0).clamp(0.0, 1.0);
        let mut lights = Vec::new();
        let cf = pm::COOLER_FAN.0;
        lights.push(Light { p: [cf[0] + 1.6, cf[1], cf[2]], c: sc(rainbow(hue_at(cf[1] * 0.05, cf)), 2.3), r: 8.0 });
        let used = pm::used_slots(slots, sticks);
        for (k, sl) in used.iter().enumerate() {
            let p = [pm::slot_x(*sl) + 0.35, 34.5, 6.4];
            lights.push(Light { p, c: sc(rainbow(hue_at(k as f32, p)), 1.6 * (0.7 + self.ram * 0.6)), r: 5.0 });
        }
        for c in pm::FRONT_FANS {
            lights.push(Light { p: [c[0] - 2.4, c[1], c[2]], c: sc(rainbow(hue_at(c[1] * 0.05, c)), 2.4), r: 10.0 });
        }
        lights.push(Light { p: [15.5, 19.3, 16.5], c: sc([0.25, 1.0, 0.55], 0.3 + gu * 1.6), r: 9.0 });
        let heat = [0.0 + load * 1.0, 0.8 - load * 0.45, 1.0 - load * 0.9];
        lights.push(Light { p: [11.5, 34.5, 3.2], c: sc(heat, 0.6 + load * 2.6), r: 5.0 });
        lights.push(Light { p: [22.0, 30.0, 19.0], c: [0.20, 0.12, 0.40], r: 20.0 });
        lights.push(Light { p: [15.0, 22.0, 19.5], c: [0.30, 0.34, 0.40], r: 13.0 });
        lights.push(Light { p: [-15.0, 26.0, 9.0], c: [0.34, 0.33, 0.40], r: 26.0 }); // light on the back
        let mut fans = Vec::new();
        let fan_m = |c: [f32; 3], r: f32, a: f32| mul(&translate(c), &mul(&rot_x(a), &scale(r * 0.97)));
        fans.push(DrawFan { model: fan_m(cf, pm::COOLER_FAN.1, self.fan_cpu), rgb: true });
        fans.push(DrawFan { model: fan_m(pm::REAR_FAN.0, pm::REAR_FAN.1, -self.fan_case), rgb: false });
        for (i, c) in pm::FRONT_FANS.iter().enumerate() {
            fans.push(DrawFan { model: fan_m(*c, pm::FRONT_R, self.fan_case + i as f32), rgb: true });
        }
        for (i, c) in pm::GPU_FANS.iter().enumerate() {
            fans.push(DrawFan { model: mul(&translate(*c), &mul(&rot_z(std::f32::consts::FRAC_PI_2), &mul(&rot_x(self.fan_gpu + i as f32 * 0.4), &scale(pm::GPU_R * 0.97)))), rgb: false });
        }
        let mut cores = self.cores.iter().map(|c| (c / 100.0).clamp(0.0, 1.0)).collect::<Vec<_>>();
        // the model has 16 cells: fold more threads onto them, spread fewer
        if cores.len() > 16 {
            let k = cores.len().div_ceil(16);
            cores = cores.chunks(k).map(|c| c.iter().cloned().fold(0.0, f32::max)).collect();
        }
        // light through the glass, for shadows
        let sun = [-0.30, 0.50, 0.81];
        let sc_c = [21.0, 20.0, 8.0];
        let sun_n = gl3d::norm(sun);
        let leye = [sc_c[0] + sun_n[0] * 90.0, sc_c[1] + sun_n[1] * 90.0, sc_c[2] + sun_n[2] * 90.0];
        let light_vp = mul(&gl3d::ortho(-62.0, 62.0, -55.0, 55.0, 20.0, 180.0), &gl3d::look_at(leye, sc_c, [0.0, 1.0, 0.0]));
        let particles = self.air_flow(eye, target, load);
        let card = card_text(&now.gpus.first().map(|g| g.name.clone()).unwrap_or_default());
        // film: wait for the readings, then save one picture per frame and close at the end
        let mut film_out = None;
        if let Some((dir, frames)) = &film {
            if self.film_warm < 90 {
                if now.stat.is_some() {
                    self.film_warm += 1;
                }
            } else {
                film_out = Some((1080, 1920, dir.join(format!("f{:05}.png", self.film_frame))));
                self.film_frame += 1;
                if self.film_frame >= *frames as i32 {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        let frame = Frame { vp, eye, hue, cores, gpu: gu, ram: self.ram, lights, fans, bg: [0.010, 0.010, 0.026], light_vp, sun, particles, card_text: card, film: film_out };
        let shared = self.gl.clone();
        let meshes = self.meshes.clone().unwrap();
        let cb = egui::PaintCallback {
            rect,
            callback: std::sync::Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let gl = painter.gl();
                let mut g = shared.lock().unwrap();
                if g.is_none() {
                    *g = Some(unsafe { gl3d::Gpu3d::new(gl, &meshes[0], &meshes[1], &meshes[2], &meshes[3]) });
                }
                if let Some(Ok(r)) = g.as_mut() {
                    if let Err(e) = unsafe { r.paint(gl, &frame, &info) } {
                        *g = Some(Err(e));
                    }
                }
            })),
        };
        ui.painter().add(cb);

        // labels on top
        let painter = ui.painter_at(rect);
        let pr = |p: [f32; 3]| -> Pos2 {
            let c = project(&vp, p);
            let wv = c[3].max(0.01);
            pos2(rect.left() + (c[0] / wv * 0.5 + 0.5) * w, rect.top() + (0.5 - c[1] / wv * 0.5) * h)
        };
        let cyan = Color32::from_rgb(0x3D, 0xE1, 0xFF);
        let green = Color32::from_rgb(0x4A, 0xF2, 0x8F);
        let pink = Color32::from_rgb(0xFF, 0x6F, 0xD8);
        let amber = Color32::from_rgb(0xFF, 0xC1, 0x4D);
        let violet = Color32::from_rgb(0xB0, 0x8C, 0xFF);
        let back = self.yaw.sin() < -0.75;
        if !back {
        let ghz = now.cpu_ghz.map(|g| format!("  ·  {g:.2} GHz")).unwrap_or_default();
        let cpu_name = if stat.cpu.is_empty() { "Processor".into() } else { short_cpu(&stat.cpu) };
        let pt = tag(&painter, rect, pr([11.3, 43.3, 16.2]), vec2(-150.0, -40.0), "PROCESSOR", &format!("{cpu_name}  ·  {:.0}%{ghz}", now.cpu_total), cyan);
        threads_panel(&painter, pt, &self.cores, cyan);
        let last = used.last().cloned().unwrap_or(0);
        let mut ram_t = format!("{} of {}", fmt_bytes(now.ram_used), fmt_bytes(now.ram_total));
        if !stat.sticks.is_empty() {
            ram_t += &format!("  ·  {} sticks", stat.sticks.len());
        }
        let _ = tag(&painter, rect, pr([pm::slot_x(last) + 0.35, 41.9, 5.5]), vec2(70.0, -80.0), "MEMORY", &ram_t, pink);
        if let Some(g) = now.gpus.first() {
            let mut b = short_gpu(&g.name);
            if let Some(u) = g.util {
                b += &format!("  ·  {u:.0}%");
            }
            if let Some(tc) = g.temp {
                b += &format!("  ·  {tc:.0} °C");
            }
            if let Some(p) = g.power {
                b += &format!("  ·  {p:.0} W");
            }
            if let Some(f) = g.fan {
                b += &if f < 1.0 { "  ·  fans resting".to_string() } else { format!("  ·  fans {f:.0}%") };
            }
            let _ = tag(&painter, rect, pr([29.5, 17.5, 13.4]), vec2(50.0, -10.0), "GRAPHICS CARD", &b, green);
        }
        if !stat.board.is_empty() {
            let _ = tag(&painter, rect, pr([7.0, 24.6, 0.6]), vec2(-150.0, -10.0), "MOTHERBOARD", &format!("{} {}", stat.board_maker.replace("ASUSTeK COMPUTER INC.", "ASUS"), stat.board), violet);
        }
        let fan_txt = match now.fans().count() {
            0 => "3 front + 1 rear  ·  no speed sensor in Windows".to_string(),
            k => format!("{k} fan sensors read"),
        };
        let ff = pm::FRONT_FANS[0];
        let _ = tag(&painter, rect, pr([ff[0] - 1.0, ff[1], ff[2] + 6.0]), vec2(50.0, 20.0), "CASE FANS", &fan_txt, amber);
        }
        if back {
            let mut parts = vec!["USB".to_string()];
            if stat.net.iter().any(|n| n.contains("Ethernet") || n.contains("GbE") || n.contains("Realtek")) {
                parts.push("network".into());
            }
            if stat.net.iter().any(|n| n.contains("Wi-Fi") || n.contains("Wireless")) {
                parts.push("Wi-Fi antennas".into());
            }
            if !stat.audio.is_empty() {
                parts.push("audio".into());
            }
            let _ = tag(&painter, rect, pr([-1.6, 41.0, 1.8]), vec2(-60.0, -70.0), "BACK PANEL", &parts.join("  ·  "), violet);
            let _ = tag(&painter, rect, pr([-1.6, 15.9, 6.0]), vec2(-80.0, 40.0), "GRAPHICS OUTPUTS", "3 × DisplayPort  ·  HDMI", green);
            let _ = tag(&painter, rect, pr([-1.6, 4.4, 3.4]), vec2(-60.0, 50.0), "POWER SUPPLY", "power cable in", amber);
        }
        let (dot, word) = if self.show { (Color32::from_rgb(255, 193, 77), "SHOW MODE") } else { (Color32::from_rgb(255, 70, 70), "LIVE") };
        painter.circle_filled(rect.left_top() + vec2(20.0, 20.0), 5.0, dot.gamma_multiply(0.6 + 0.4 * ((t * 3.0).sin() as f32 * 0.5 + 0.5)));
        painter.text(rect.left_top() + vec2(32.0, 20.0), egui::Align2::LEFT_CENTER, word, FontId::new(13.0, FontFamily::Name("semibold".into())), Color32::WHITE);
        {
            let g = painter.layout_no_wrap("Drag to turn  ·  Ctrl + scroll to zoom  ·  double-click to reset".into(), FontId::proportional(12.0), Color32::from_gray(190));
            let r = Rect::from_min_size(rect.right_top() + vec2(-14.0 - g.size().x - 10.0, 10.0), g.size() + vec2(20.0, 8.0));
            painter.rect_filled(r, 6.0, Color32::from_rgba_unmultiplied(6, 6, 16, 190));
            painter.galley(r.min + vec2(10.0, 4.0), g, Color32::from_gray(190));
        }
        // soft fade-in when the page opens, so the first frames never flash
        let fade = 1.0 - ((t - self.open_t) as f32 / 0.8).clamp(0.0, 1.0);
        if fade > 0.0 {
            painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(3, 3, 10, (fade * 255.0) as u8));
        }
        true
    }
}
