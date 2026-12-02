//! The rudder icon, drawn with signed-distance shapes so the same code makes the window icon at
//! runtime and the PNG used in the README. A teal tile with a tall blade hanging from a pivot
//! and a crossbar: an abstract rudder, not a helm wheel.

type Rgba = [u8; 4];

fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    (px - cx).hypot(py - cy) - r
}

/// Distance to a rotated rounded box (blade tilted by `angle` radians around its center).
#[allow(clippy::too_many_arguments)]
fn sd_rot_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, angle: f32) -> f32 {
    let (s, c) = angle.sin_cos();
    let (dx, dy) = (px - cx, py - cy);
    let (rx, ry) = (dx * c + dy * s, -dx * s + dy * c);
    sd_round_rect(rx, ry, 0.0, 0.0, hw, hh, r)
}

fn coverage(d: f32, aa: f32) -> f32 {
    (0.5 - d / aa).clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// `size`x`size` RGBA pixels (row-major).
pub fn rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let unit = n / 256.0;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = ((x as f32 + 0.5) / unit, (y as f32 + 0.5) / unit);
            let aa = 1.0 / unit.clamp(0.25, 1.0);
            // tile
            let tile = coverage(sd_round_rect(px, py, 128.0, 128.0, 124.0, 124.0, 52.0), aa);
            // vertical gradient teal
            let t = py / 256.0;
            let base = mix([24.0, 120.0, 112.0], [14.0, 76.0, 78.0], t);
            // shapes in cream
            let blade = sd_rot_box(px, py, 136.0, 150.0, 22.0, 70.0, 20.0, 0.30);
            let pivot = sd_circle(px, py, 112.0, 70.0, 20.0);
            let bar = sd_rot_box(px, py, 112.0, 70.0, 62.0, 9.0, 9.0, 0.0);
            let d = blade.min(pivot).min(bar);
            let hole = sd_circle(px, py, 112.0, 70.0, 8.0);
            let ink = coverage(d, aa) * (1.0 - coverage(hole, aa));
            let cream = [244.0, 240.0, 228.0];
            let col = mix(base, cream, ink);
            out.extend_from_slice(&[
                col[0] as u8,
                col[1] as u8,
                col[2] as u8,
                (tile * 255.0) as u8,
            ] as &Rgba);
        }
    }
    out
}

pub fn egui_icon() -> egui::IconData {
    egui::IconData {
        rgba: rgba(128),
        width: 128,
        height: 128,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_transparent_corners_and_content() {
        let px = rgba(64);
        assert_eq!(px.len(), 64 * 64 * 4);
        assert_eq!(px[3], 0, "corner is transparent");
        let center = (32 * 64 + 32) * 4;
        assert_eq!(px[center + 3], 255, "center is opaque");
        let distinct: std::collections::HashSet<[u8; 3]> =
            px.chunks(4).map(|c| [c[0], c[1], c[2]]).collect();
        assert!(distinct.len() > 20);
    }
}
