//! The 3D model of the PC for the Live PC page, built from code. Units are centimetres:
//! x runs from the back of the case (0) to the front (44), y is height, z comes out of the
//! motherboard towards the glass side panel (22.6).

use super::gl3d::{fan_rotor, Mat, MeshB, V3};

pub const CASE_W: f32 = 44.0;
pub const GLASS_Z: f32 = 22.6;

// where things are, shared with the page for lights, fans and labels
pub const CPU: V3 = [11.5, 34.5, 0.9];
pub const COOLER_FAN: (V3, f32) = ([15.9, 34.6, 9.9], 6.0);
pub const REAR_FAN: (V3, f32) = ([1.4, 36.5, 10.5], 5.8);
pub const FRONT_FANS: [V3; 3] = [[41.9, 8.6, 11.2], [41.9, 21.9, 11.2], [41.9, 35.2, 11.2]];
pub const FRONT_R: f32 = 6.3;
/// Where the card's lit name sits on its side: x0, y0, x1, y1 (8:1, like the picture of the text).
pub const CARD_TEXT_RECT: [f32; 4] = [2.0, 15.5, 19.6, 17.7];
pub const GPU_FANS: [V3; 3] = [[7.2, 14.85, 7.0], [16.0, 14.85, 7.0], [24.8, 14.85, 7.0]];
pub const GPU_R: f32 = 4.2;
pub const GPU_STRIP: V3 = [15.5, 19.3, 13.7];
pub const BOARD_LABEL: V3 = [24.0, 14.5, 0.3];

pub fn slot_x(i: usize) -> f32 {
    17.6 + i as f32 * 1.2
}

/// Slots that hold a stick: the usual pairs (2 and 4 for two sticks in four slots).
pub fn used_slots(slots: usize, sticks: usize) -> Vec<usize> {
    if sticks * 2 == slots {
        (0..sticks).map(|i| i * 2 + 1).collect()
    } else {
        (0..sticks.min(slots)).collect()
    }
}

const WHITE: Mat = Mat::new([0.46, 0.46, 0.50], 0.22, 28.0);
const PCB: Mat = Mat::new([0.022, 0.025, 0.032], 0.25, 30.0);
const GUN: Mat = Mat::new([0.085, 0.09, 0.10], 0.9, 60.0);
const YELLOW: Mat = Mat::new([0.62, 0.42, 0.04], 0.5, 40.0);
const ALU: Mat = Mat::new([0.52, 0.53, 0.57], 1.1, 90.0);
const COPPER: Mat = Mat::new([0.62, 0.26, 0.11], 1.4, 70.0);
const NICKEL: Mat = Mat::new([0.62, 0.62, 0.65], 1.4, 110.0);
const BLACK: Mat = Mat::new([0.018, 0.018, 0.02], 0.35, 28.0);
const SHROUD: Mat = Mat::new([0.055, 0.056, 0.064], 0.85, 60.0);
const PLATE: Mat = Mat::new([0.085, 0.088, 0.10], 1.1, 90.0);
const SILVER: Mat = Mat::new([0.55, 0.56, 0.6], 1.3, 100.0);
const CABLE: Mat = Mat::new([0.014, 0.014, 0.017], 0.4, 14.0);
const CHOKE: Mat = Mat::new([0.10, 0.10, 0.11], 0.5, 30.0);

/// The case, board, cooler, memory, graphics card and the fixed parts of the fans.
pub fn scene(slots: usize, sticks: usize) -> (MeshB, MeshB) {
    let mut m = MeshB::default();
    let mesh = WHITE.mode(5.0, 0.0);
    // desk under the case, and the case's feet
    let desk = Mat::new([0.035, 0.034, 0.045], 0.55, 90.0).mode(8.0, 0.0);
    m.quad([-70.0, -2.6, 75.0], [115.0, -2.6, 75.0], [115.0, -2.6, -60.0], [-70.0, -2.6, -60.0], &desk);
    for (x, z) in [(2.0f32, 1.0f32), (CASE_W - 6.0, 1.0), (2.0, GLASS_Z - 4.0), (CASE_W - 6.0, GLASS_Z - 4.0)] {
        m.cube([x, -2.6, z], [x + 4.0, -1.0, z + 3.0], &BLACK);
    }
    // case shell
    m.cube([0.0, 0.0, -1.2], [CASE_W, 48.0, 0.0], &WHITE);
    m.cube([0.0, 47.0, -1.2], [CASE_W, 48.2, GLASS_Z], &mesh);
    m.cube([0.0, -1.0, -1.2], [CASE_W, 0.0, GLASS_Z], &WHITE);
    rear_panel(&mut m);
    m.cube([CASE_W, -1.0, -1.2], [CASE_W + 0.25, 48.2, GLASS_Z], &WHITE.mode(7.0, 0.0));
    // black frame around the glass
    for (a, b) in [
        ([-1.4, 47.6, GLASS_Z - 0.6], [CASE_W + 1.4, 48.6, GLASS_Z + 0.1]),
        ([-1.4, -1.6, GLASS_Z - 0.6], [CASE_W + 1.4, -0.6, GLASS_Z + 0.1]),
        ([-1.6, -1.6, GLASS_Z - 0.6], [-0.6, 48.6, GLASS_Z + 0.1]),
        ([CASE_W + 0.6, -1.6, GLASS_Z - 0.6], [CASE_W + 1.6, 48.6, GLASS_Z + 0.1]),
    ] {
        m.cube(a, b, &BLACK);
    }
    // power supply cover with vents and cable holes
    m.cube([0.0, 0.0, 0.0], [38.8, 11.0, GLASS_Z - 0.3], &WHITE);
    m.cube([26.0, 11.0, 12.0], [37.5, 11.06, 20.5], &mesh);
    m.cube([26.5, 10.95, 9.0], [31.0, 11.08, 13.0], &BLACK);
    // cable hole in the tray
    m.cube([28.0, 19.0, -0.1], [30.4, 33.5, 0.02], &BLACK);

    // motherboard
    m.cube([1.5, 13.5, 0.0], [25.9, 44.0, 0.2], &PCB);
    for y in [16.5f32, 24.5, 29.0, 38.6] {
        m.cube([2.0, y, 0.2], [25.4, y + 0.08, 0.23], &Mat::new([0.05, 0.11, 0.12], 0.4, 40.0));
    }
    m.bevel([1.6, 32.5, 0.2], [5.4, 43.8, 3.4], 0.5, &GUN); // rear I/O cover
    m.cube([1.65, 35.8, 3.4], [5.35, 36.25, 3.43], &YELLOW);
    m.cube([1.65, 37.0, 3.4], [5.35, 37.15, 3.43], &YELLOW);
    m.bevel([5.6, 40.6, 0.2], [16.2, 43.8, 2.6], 0.5, &GUN); // power stage heatsink
    let mut x = 6.0;
    while x < 15.8 {
        m.cube([x, 40.8, 2.6], [x + 0.14, 43.6, 2.63], &BLACK);
        x += 0.6;
    }
    for i in 0..8 {
        let x = 6.4 + i as f32 * 1.15;
        m.cube([x, 38.9, 0.2], [x + 0.8, 39.7, 1.0], &CHOKE);
        m.cylinder([x + 0.4, 38.3, 0.2], [0.0, 0.0, 1.0], 0.22, 0.9, 10, &NICKEL, true);
    }
    for i in 0..5 {
        let y = 28.5 + i as f32 * 1.4;
        m.cube([5.9, y, 0.2], [6.7, y + 0.9, 1.0], &CHOKE);
    }
    m.bevel([4.0, 22.2, 0.2], [17.0, 23.6, 1.1], 0.4, &GUN); // M.2 heatsink
    m.cube([4.2, 22.75, 1.1], [16.8, 22.95, 1.12], &YELLOW);
    m.bevel([19.0, 21.2, 0.2], [25.2, 25.0, 1.5], 0.6, &GUN); // chipset heatsink
    m.cube([19.3, 22.9, 1.5], [24.9, 23.2, 1.52], &YELLOW);
    m.cube([25.1, 25.0, 0.2], [25.9, 32.0, 2.6], &BLACK); // 24-pin
    m.cube([25.1, 16.0, 0.2], [25.9, 20.0, 1.5], &BLACK); // SATA ports
    m.cylinder([21.5, 18.2, 0.2], [0.0, 0.0, 1.0], 0.9, 0.3, 18, &SILVER, true); // CMOS battery
    // processor: socket, heat spreader and one lit cell per thread
    m.cube([CPU[0] - 2.9, CPU[1] - 2.9, 0.2], [CPU[0] + 2.9, CPU[1] + 2.9, 0.55], &Mat::new([0.3, 0.3, 0.33], 0.8, 60.0));
    m.cube([CPU[0] - 2.2, CPU[1] - 2.2, 0.55], [CPU[0] + 2.2, CPU[1] + 2.2, 0.9], &NICKEL);
    let cells = 16usize;
    for i in 0..cells {
        let (cx, cy) = ((i % 4) as f32, (i / 4) as f32);
        let x0 = CPU[0] - 2.0 + cx * 1.0 + 0.08;
        let y0 = CPU[1] + 2.0 - (cy + 1.0) * 1.0 + 0.08;
        m.quad([x0, y0, 0.92], [x0 + 0.84, y0, 0.92], [x0 + 0.84, y0 + 0.84, 0.92], [x0, y0 + 0.84, 0.92], &Mat::new([0.0; 3], 0.2, 20.0).mode(2.0, i as f32));
    }
    // tower cooler: base, copper heat pipes, a stack of aluminium fins, a top cap
    m.cube([CPU[0] - 2.3, CPU[1] - 2.3, 0.9], [CPU[0] + 2.3, CPU[1] + 2.3, 2.1], &NICKEL);
    let pipes = [(9.6, 27.8), (12.9, 29.6), (9.6, 31.4), (12.9, 37.6), (9.6, 39.4), (12.9, 41.2)];
    for (px, py) in pipes {
        let bx = CPU[0] + (px - CPU[0]) * 0.35;
        let by = CPU[1] + (py - CPU[1]) * 0.25;
        m.tube(&[[bx, by, 1.6], [bx, by, 2.8], [px, py, 4.6], [px, py, 16.3]], 0.32, 10, &COPPER);
        m.cylinder([px, py, 16.25], [0.0, 0.0, 1.0], 0.33, 0.12, 10, &NICKEL, true);
    }
    let mut z = 4.2;
    while z < 15.7 {
        m.cube([8.0, 26.4, z], [14.6, 43.2, z + 0.07], &ALU);
        z += 0.3;
    }
    m.cube([7.9, 26.3, 15.75], [14.7, 43.3, 16.2], &Mat::new([0.6, 0.6, 0.64], 0.9, 70.0));
    fan_frame(&mut m, COOLER_FAN.0, COOLER_FAN.1, true, &BLACK);
    // memory slots and sticks with light bars
    let used = used_slots(slots, sticks);
    for i in 0..slots {
        let x = slot_x(i);
        m.cube([x, 26.4, 0.2], [x + 0.7, 42.6, 1.0], &BLACK);
        m.cube([x, 42.6, 0.2], [x + 0.7, 43.4, 1.6], &Mat::new([0.15, 0.15, 0.17], 0.3, 20.0));
        if let Some(k) = used.iter().position(|u| *u == i) {
            m.bevel([x + 0.06, 26.9, 1.0], [x + 0.64, 42.1, 4.5], 0.12, &PLATE);
            m.cube([x + 0.05, 30.0, 3.2], [x + 0.65, 39.0, 3.6], &Mat::new([0.12, 0.12, 0.13], 0.9, 80.0));
            m.cube([x + 0.1, 27.1, 4.5], [x + 0.6, 41.9, 5.5], &Mat::new([0.9, 0.9, 0.92], 0.3, 20.0).mode(1.0, k as f32).emis([2.4, 0.0, 0.0]));
        }
    }
    // graphics card: fans face down, the backplate faces up, the long edge with its name faces the glass
    m.cube([0.2, 14.4, 0.3], [0.9, 21.2, 12.8], &SILVER); // bracket
    // fan shroud: lower body with a darker trim line and facets at the front end
    m.bevel([0.9, 15.0, 0.4], [30.0, 18.2, 13.4], 0.45, &SHROUD);
    m.cube([1.2, 15.0, 13.35], [29.7, 15.25, 13.46], &GUN);
    m.cube([25.6, 15.3, 13.4], [29.6, 17.9, 13.47], &Mat::new([0.10, 0.10, 0.115], 0.9, 70.0));
    for k in 0..5 {
        let x = 26.0 + k as f32 * 0.75;
        m.cube([x, 15.6, 13.47], [x + 0.35, 17.6, 13.5], &BLACK); // vent slots in the end facet
    }
    // heatsink: dark core with thin aluminium fins that show along the edge and at the end
    m.cube([0.9, 18.2, 0.6], [30.0, 19.6, 12.7], &BLACK);
    let mut x = 1.1;
    while x < 29.85 {
        m.cube([x, 18.2, 0.7], [x + 0.06, 19.6, 13.25], &ALU);
        x += 0.19;
    }
    for k in 0..5 {
        let z = 2.2 + k as f32 * 2.1;
        m.tube(&[[29.6, 18.45, z], [30.35, 18.7, z], [30.5, 19.1, z + 0.6], [29.6, 19.4, z + 0.9]], 0.22, 8, &NICKEL); // heat pipe bends
    }
    // backplate: metal plate with screws, a raised stripe and a vented end over the fins
    m.bevel([0.9, 19.6, 0.4], [30.2, 20.25, 13.5], 0.12, &PLATE);
    m.cube([24.2, 20.24, 1.2], [29.6, 20.29, 12.6], &PLATE.mode(5.0, 0.0));
    m.cube([3.5, 20.24, 5.7], [21.5, 20.31, 8.1], &GUN);
    m.cube([3.5, 20.30, 6.75], [21.5, 20.33, 7.05], &SILVER);
    for (x, z) in [(2.0f32, 1.6f32), (2.0, 12.2), (12.5, 1.6), (12.5, 12.2), (22.8, 1.6), (22.8, 12.2)] {
        m.cylinder([x, 20.25, z], [0.0, 1.0, 0.0], 0.2, 0.06, 10, &SILVER, true);
    }
    // the card's name, lit, and a light bar that follows the card's load
    let d = CARD_TEXT_RECT;
    m.quad([d[0], d[1], 13.43], [d[2], d[1], 13.43], [d[2], d[3], 13.43], [d[0], d[3], 13.43], &SHROUD.mode(10.0, 0.0));
    m.cube([24.0, 18.0, 13.2], [29.4, 18.2, 13.48], &Mat::new([0.6, 1.0, 0.75], 0.3, 20.0).mode(3.0, 0.0).emis([0.35, 1.6, 0.75]));
    for c in GPU_FANS {
        m.ring([c[0], 15.0, c[2]], [0.0, 1.0, 0.0], GPU_R * 1.0, GPU_R * 1.08, 32, &Mat::new([0.06, 0.06, 0.07], 0.6, 40.0));
    }
    // power plug on the edge; its cable goes out towards the glass, past the card's front end
    // and down through a hole in the power supply cover
    m.bevel([20.4, 15.9, 13.4], [23.6, 17.9, 14.7], 0.12, &BLACK);
    m.cube([31.2, 10.98, 13.6], [35.6, 11.1, 17.4], &BLACK);
    for k in 0..6 {
        let o = k as f32 * 0.5;
        m.tube(&[[20.75 + o, 16.9, 14.6], [20.75 + o, 16.9, 16.3], [24.0 + o, 16.2, 17.6], [30.8 + o * 0.6, 14.6, 17.2], [32.2 + o * 0.6, 12.6, 16.0], [32.4 + o * 0.6, 10.6, 15.5]], 0.24, 8, &CABLE);
    }
    // sleeved cables: 24-pin into the tray, graphics power down into the cover
    for k in 0..8 {
        let y = 25.4 + k as f32 * 0.82;
        m.tube(&[[25.9, y, 1.4], [27.0, y, 1.9], [28.4, y - 1.0, 1.0], [29.1, y - 2.0, -0.4]], 0.36, 8, &CABLE);
    }
    // case fans
    fan_frame(&mut m, REAR_FAN.0, REAR_FAN.1, false, &Mat::new([0.7, 0.7, 0.76], 0.3, 20.0));
    for c in FRONT_FANS {
        fan_frame(&mut m, c, FRONT_R, true, &BLACK);
    }
    // the glass side panel
    let mut g = MeshB::default();
    g.quad([-1.2, -1.0, GLASS_Z], [CASE_W + 1.2, -1.0, GLASS_Z], [CASE_W + 1.2, 48.2, GLASS_Z], [-1.2, 48.2, GLASS_Z], &Mat::new([0.3; 3], 1.0, 80.0));
    (m, g)
}

/// The back of the case: open grille in front of the rear fan, the motherboard's ports, the slot
/// covers with the graphics card's outputs, the power supply's back, and the cables plugged in.
fn rear_panel(m: &mut MeshB) {
    let (fc, fr) = REAR_FAN;
    let (fy0, fy1, fz0, fz1) = (fc[1] - fr * 1.05, fc[1] + fr * 1.05, fc[2] - fr * 1.05, fc[2] + fr * 1.05);
    // the wall, with a honeycomb grille you can see the fan through
    m.cube([-1.2, -1.0, -1.2], [0.0, fy0, GLASS_Z], &WHITE);
    m.cube([-1.2, fy1, -1.2], [0.0, 48.2, GLASS_Z], &WHITE);
    m.cube([-1.2, fy0, -1.2], [0.0, fy1, fz0], &WHITE);
    m.cube([-1.2, fy0, fz1], [0.0, fy1, GLASS_Z], &WHITE);
    m.cube([-1.2, fy0, fz0], [-0.95, fy1, fz1], &WHITE.mode(7.0, 0.0));

    let x0 = -1.45; // outer face of plates
    let dark = Mat::new([0.03, 0.03, 0.035], 0.5, 40.0);
    let hole = Mat::new([0.005, 0.005, 0.006], 0.1, 8.0);
    let gold = Mat::new([0.75, 0.55, 0.18], 1.3, 90.0);
    let blue = Mat::new([0.05, 0.22, 0.85], 0.4, 30.0);
    let red = Mat::new([0.75, 0.06, 0.05], 0.4, 30.0);
    let plate = Mat::new([0.10, 0.10, 0.11], 0.8, 60.0);
    // a port: dark opening with a coloured tongue
    let port = |m: &mut MeshB, y0: f32, y1: f32, z0: f32, z1: f32, tongue: &Mat| {
        m.cube([x0 - 0.08, y0, z0], [x0, y1, z1], &dark);
        m.cube([x0 - 0.1, y0 + 0.08, z0 + 0.08], [x0 - 0.06, y1 - 0.08, z1 - 0.08], &hole);
        let tm = (y0 + y1) * 0.5;
        m.cube([x0 - 0.12, tm - (y1 - y0) * 0.12, z0 + 0.18], [x0 - 0.04, tm + (y1 - y0) * 0.12, z1 - 0.18], tongue);
    };
    // motherboard ports (I/O shield)
    m.cube([x0, 32.4, 0.3], [-1.2, 43.9, 3.4], &plate);
    for (i, c) in [[0.15f32, 0.75, 0.2], [0.9, 0.3, 0.6], [0.2, 0.4, 0.95]].iter().enumerate() {
        let z = 0.9 + i as f32 * 0.8;
        m.cylinder([x0, 33.2, z], [-1.0, 0.0, 0.0], 0.32, 0.12, 14, &Mat::new(*c, 0.5, 30.0), true);
        m.cylinder([x0 - 0.12, 33.2, z], [-1.0, 0.0, 0.0], 0.14, 0.02, 10, &hole, true);
    }
    port(m, 34.3, 35.9, 0.6, 2.2, &Mat::new([0.6, 0.6, 0.6], 0.3, 20.0)); // network
    m.cube([x0 - 0.1, 35.6, 0.65], [x0 - 0.06, 35.85, 0.95], &Mat::new([0.2, 0.9, 0.3], 0.2, 10.0).emis([0.1, 1.2, 0.2]));
    m.cube([x0 - 0.1, 35.6, 1.85], [x0 - 0.06, 35.85, 2.15], &Mat::new([0.9, 0.7, 0.1], 0.2, 10.0).emis([1.0, 0.7, 0.05]));
    for (k, y) in [36.4f32, 37.4, 38.4].iter().enumerate() {
        let t = if k == 0 { &red } else { &blue };
        port(m, *y, y + 0.6, 0.5, 1.7, t);
        port(m, *y, y + 0.6, 1.9, 3.1, &blue);
    }
    port(m, 39.4, 40.0, 0.6, 1.6, &dark); // HDMI
    port(m, 39.4, 40.0, 1.9, 2.9, &dark); // DisplayPort
    for z in [0.9f32, 2.6] {
        m.cylinder([x0, 41.5, z], [-1.0, 0.0, 0.0], 0.28, 0.5, 14, &gold, true); // Wi-Fi antennas
    }
    m.cube([x0 - 0.1, 42.6, 1.4], [x0, 43.2, 2.0], &Mat::new([0.6, 0.6, 0.62], 0.6, 40.0)); // BIOS button

    // slot covers, the graphics card's bracket with its outputs
    let cover = Mat::new([0.82, 0.82, 0.85], 0.7, 60.0);
    let mut y = 11.6;
    while y < 28.0 {
        let gpu = y >= 14.3 && y < 21.0;
        if !gpu {
            m.cube([x0, y, 0.4], [-1.2, y + 1.9, 12.6], &cover);
            for k in 0..4 {
                let z = 1.6 + k as f32 * 2.6;
                m.cube([x0 - 0.02, y + 0.6, z], [x0, y + 1.3, z + 1.8], &hole);
            }
        }
        y += 2.0;
    }
    m.cube([x0, 14.4, 0.3], [-1.2, 21.2, 12.8], &Mat::new([0.12, 0.12, 0.13], 1.0, 80.0));
    for (i, z0) in [1.0f32, 3.6, 6.2].iter().enumerate() {
        let _ = i;
        port(m, 15.4, 16.4, *z0, z0 + 2.0, &dark); // DisplayPort
    }
    port(m, 15.4, 16.4, 8.8, 10.8, &dark); // HDMI
    let mut z = 1.0;
    while z < 12.0 {
        m.cube([x0 - 0.02, 17.4, z], [x0, 20.4, z + 0.5], &hole); // vents
        z += 0.9;
    }
    // thumb screws
    for yy in [12.6f32, 14.6, 17.6, 22.4, 24.4, 26.4] {
        m.cylinder([x0, yy, 13.4], [-1.0, 0.0, 0.0], 0.3, 0.35, 10, &Mat::new([0.12, 0.12, 0.13], 0.8, 50.0), true);
    }

    // the power supply's back: grille, socket and switch
    m.cube([x0, 0.6, 1.0], [-1.2, 9.2, 16.2], &Mat::new([0.04, 0.04, 0.045], 0.6, 40.0));
    m.cube([x0 - 0.03, 1.4, 6.8], [x0, 8.4, 15.4], &Mat::new([0.06, 0.06, 0.065], 0.6, 40.0).mode(5.0, 0.0));
    m.cube([x0 - 0.15, 3.2, 2.0], [x0, 5.6, 4.8], &dark);
    m.cube([x0 - 0.2, 3.5, 2.3], [x0 - 0.12, 5.3, 4.5], &hole);
    m.cube([x0 - 0.3, 6.2, 2.6], [x0, 7.2, 4.0], &Mat::new([0.04, 0.04, 0.04], 0.5, 30.0)); // switch

    // cables: power, monitor and network, down to the desk
    let cord = Mat::new([0.02, 0.02, 0.022], 0.45, 20.0);
    let plug = |m: &mut MeshB, at: V3, w: f32| m.bevel([at[0] - 2.2, at[1] - w * 0.5, at[2] - w * 0.6], [at[0], at[1] + w * 0.5, at[2] + w * 0.6], 0.15, &cord);
    plug(m, [x0 - 0.2, 4.4, 3.4], 2.0);
    m.tube(&[[x0 - 2.4, 4.4, 3.4], [-6.5, 4.4, 3.4], [-9.0, 1.5, 4.0], [-10.5, -2.2, 5.5], [-16.0, -2.3, 8.0]], 0.42, 10, &cord);
    plug(m, [x0 - 0.1, 15.9, 9.8], 1.0); // HDMI
    m.tube(&[[x0 - 2.3, 15.9, 9.8], [-6.0, 15.9, 9.8], [-8.5, 11.0, 11.0], [-9.5, -2.2, 13.0], [-14.0, -2.3, 18.0]], 0.33, 10, &cord);
    plug(m, [x0 - 0.1, 15.9, 2.0], 1.0); // DisplayPort to a second screen
    m.tube(&[[x0 - 2.3, 15.9, 2.0], [-5.0, 15.9, 2.0], [-7.0, 10.0, 1.0], [-8.0, -2.2, 0.0], [-12.0, -2.3, -4.0]], 0.33, 10, &cord);
    let lan = Mat::new([0.10, 0.22, 0.45], 0.4, 20.0);
    m.bevel([x0 - 1.6, 34.5, 0.8], [x0, 35.7, 2.0], 0.1, &lan);
    m.tube(&[[x0 - 1.6, 35.1, 1.4], [-5.0, 35.1, 1.4], [-7.5, 28.0, 0.5], [-8.5, -2.2, -1.0], [-11.0, -2.3, -6.0]], 0.25, 8, &lan);
}

/// Square frame of a fan facing along X, with a lit ring when it is an RGB fan.
fn fan_frame(m: &mut MeshB, c: V3, r: f32, rgb: bool, frame: &Mat) {
    let s = r * 1.1;
    let t = 1.2;
    let (x0, x1) = (c[0] - t, c[0] + t);
    let bar = r * 0.16;
    m.cube([x0, c[1] - s, c[2] - s], [x1, c[1] - s + bar, c[2] + s], frame);
    m.cube([x0, c[1] + s - bar, c[2] - s], [x1, c[1] + s, c[2] + s], frame);
    m.cube([x0, c[1] - s, c[2] - s], [x1, c[1] + s, c[2] - s + bar], frame);
    m.cube([x0, c[1] - s, c[2] + s - bar], [x1, c[1] + s, c[2] + s], frame);
    m.ring([x1, c[1], c[2]], [1.0, 0.0, 0.0], r * 1.0, s, 36, frame);
    m.ring([x0, c[1], c[2]], [1.0, 0.0, 0.0], r * 1.0, s, 36, frame);
    m.cylinder([x0, c[1], c[2]], [1.0, 0.0, 0.0], r * 1.02, t * 2.0, 40, frame, false);
    for (sy, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (ya, yb) = if sy < 0.0 { (c[1] - s, c[1] - s * 0.62) } else { (c[1] + s * 0.62, c[1] + s) };
        let (za, zb) = if sz < 0.0 { (c[2] - s, c[2] - s * 0.62) } else { (c[2] + s * 0.62, c[2] + s) };
        m.cube([x0, ya, za], [x1, yb, zb], frame);
    }
    if rgb {
        let glow = Mat::new([0.9; 3], 0.2, 20.0).mode(1.0, c[1] * 0.05).emis([2.6, 0.0, 0.0]);
        m.ring([x1 + 0.02, c[1], c[2]], [1.0, 0.0, 0.0], r * 0.9, r * 1.0, 48, &glow);
        m.ring([x0 - 0.02, c[1], c[2]], [1.0, 0.0, 0.0], r * 0.9, r * 1.0, 48, &glow);
    }
    // the motor arms behind the blades
    for a in [0.6f32, 2.7, 4.8] {
        let (sa, ca) = a.sin_cos();
        m.cube([x0 - 0.05, c[1] + ca * r * 0.3 - 0.15, c[2] + sa * r * 0.3 - 0.15], [x0 + 0.1, c[1] + ca * r * 0.95 + 0.15, c[2] + sa * r * 0.95 + 0.15], frame);
    }
}

pub fn rotors() -> (MeshB, MeshB) {
    let rgb = fan_rotor(&Mat::new([0.85, 0.85, 0.92], 0.5, 40.0).mode(6.0, 0.0).emis([0.75, 0.0, 0.0]), &Mat::new([0.9, 0.9, 0.95], 0.4, 30.0).mode(1.0, 0.5).emis([1.1, 0.0, 0.0]), 9);
    let plain = fan_rotor(&Mat::new([0.035, 0.035, 0.04], 0.7, 50.0), &Mat::new([0.08, 0.08, 0.09], 0.9, 60.0), 9);
    (rgb, plain)
}
