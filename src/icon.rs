//! The app's own icon: a white island with a small tail, like a speech bubble, on a sea-green ground. It is drawn by
//! code, so it is sharp at every size and needs no picture files in the program.

/// The icon for the tray, as red, green, blue and alpha (not premultiplied).
pub fn tray(size: u32) -> Vec<u8> {
    draw(size, false)
}

/// The icon for program files and pages. `paper` leaves the usual margin around it.
pub fn draw(size: u32, paper: bool) -> Vec<u8> {
    const FINE: u32 = 5;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let step = 1.0 / (size * FINE) as f32;
    let margin = if paper { 0.06 } else { 0.0 };
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for n in 0..FINE * FINE {
                let at = |v: u32, sub: u32| ((v * FINE + sub) as f32 + 0.5) * step;
                let (fx, fy) = (at(x, n % FINE), at(y, n / FINE));
                let place = |v: f32| (v - margin) / (1.0 - 2.0 * margin);
                if let Some(c) = colour(place(fx), place(fy)) {
                    (0..3).for_each(|i| sum[i] += c[i]);
                    sum[3] += 1.0;
                }
            }
            let part = |c: f32| if sum[3] > 0.0 { (c / sum[3] + 0.5) as u8 } else { 0 };
            let alpha = (sum[3] / (FINE * FINE) as f32 * 255.0 + 0.5) as u8;
            out.extend([part(sum[0]), part(sum[1]), part(sum[2]), alpha]);
        }
    }
    out
}

/// The colour at a place from 0 to 1, or None outside the icon.
fn colour(x: f32, y: f32) -> Option<[f32; 3]> {
    let round = |cx: f32, cy: f32, hw: f32, hh: f32, r: f32| {
        let (qx, qy) = ((x - cx).abs() - hw + r, (y - cy).abs() - hh + r);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) <= r
    };
    if !round(0.5, 0.5, 0.5, 0.5, 0.235) {
        return None;
    }
    if (x - 0.685).hypot(y - 0.455) < 0.085 {
        return Some([255.0, 122.0, 89.0]); // something new
    }
    // The tail is a triangle under the left half
    let tail = (0.56..0.79).contains(&y) && x > 0.30 && x < 0.30 + (0.79 - y) * 0.95;
    if round(0.5, 0.455, 0.355, 0.185, 0.185) || tail {
        return Some([255.0, 255.0, 255.0]);
    }
    let t = (y * 0.8 + x * 0.2).clamp(0.0, 1.0);
    Some([18.0 - 8.0 * t, 172.0 - 68.0 * t, 160.0 - 36.0 * t])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_clear_corners_and_a_solid_middle_at_every_size() {
        for size in [16, 22, 32, 256] {
            let p = draw(size, false);
            assert_eq!(p.len(), (size * size * 4) as usize);
            assert!(p[3] < 128, "the corner is round");
            assert_eq!(p[((size / 2 * size + size / 2) * 4 + 3) as usize], 255);
        }
    }
}
