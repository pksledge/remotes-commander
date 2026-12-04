//! The app icon, drawn in code: a mint rounded square with a dark ">_" prompt.
//! Shared by the app (window icon) and the installer (shortcut icon).

/// RGBA pixels of a square icon `size` pixels wide.
pub fn pixels(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let radius = s * 0.22;
    let mint = [0x3d, 0xdc, 0x97];
    let ink = [0x14, 0x16, 0x21];
    let stroke = s * 0.085;
    // ">" as two strokes and "_" as one, in units of the icon size.
    let segs = [
        ((0.26, 0.33), (0.47, 0.50)),
        ((0.47, 0.50), (0.26, 0.67)),
        ((0.54, 0.70), (0.76, 0.70)),
    ];
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Coverage of the rounded square, with a soft one-pixel edge.
            let qx = (px - s / 2.0).abs() - (s / 2.0 - radius);
            let qy = (py - s / 2.0).abs() - (s / 2.0 - radius);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let d = segs
                .iter()
                .map(|&((ax, ay), (bx, by))| seg_dist(px, py, ax * s, ay * s, bx * s, by * s))
                .fold(f32::MAX, f32::min);
            let ink_amount = (stroke / 2.0 - d + 0.5).clamp(0.0, 1.0);
            let i = ((y * size + x) * 4) as usize;
            for c in 0..3 {
                out[i + c] = (mint[c] as f32 * (1.0 - ink_amount) + ink[c] as f32 * ink_amount) as u8;
            }
            out[i + 3] = (alpha * 255.0) as u8;
        }
    }
    out
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}
