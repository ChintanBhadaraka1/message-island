//! The island's glass: shadow, tint and bright rim, painted pixel by pixel from the distance to a rounded rectangle.
//! That gives clean edges at every size, so it also looks right in the middle of an animation.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// The island inside the window, in real pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

impl Shape {
    /// Distance from the edge: negative inside, positive outside.
    fn distance(&self, px: f32, py: f32) -> f32 {
        let (hw, hh) = (self.w / 2.0, self.h / 2.0);
        let r = self.radius.min(hw).min(hh);
        let qx = (px - self.x - hw).abs() - (hw - r);
        let qy = (py - self.y - hh).abs() - (hh - r);
        // The square root is only needed at the corners, and `hypot` would be slow
        if qx > 0.0 && qy > 0.0 { (qx * qx + qy * qy).sqrt() - r } else { qx.max(qy) - r }
    }
}

struct Look {
    tint: [f32; 4],
    /// Extra white at the top edge, fading out downwards.
    sheen: f32,
    rim_bright: f32,
    rim_dim: f32,
    shadow: f32,
}

// Dense enough that text on a busy window behind it doesn't shine through.
const DARK: Look =
    Look { tint: [20.0, 24.0, 28.0, 0.968], sheen: 0.075, rim_bright: 0.42, rim_dim: 0.09, shadow: 0.36 };
const LIGHT: Look =
    Look { tint: [247.0, 248.0, 249.0, 0.975], sheen: 0.5, rim_bright: 1.0, rim_dim: 0.55, shadow: 0.24 };

/// `px` is the number of real pixels in a logical one.
pub fn paint(width: u32, height: u32, shape: Shape, dark: bool, px: f32) -> Image {
    let look = if dark { &DARK } else { &LIGHT };
    let (width, height) = (width.clamp(1, 4096), height.clamp(1, 4096));
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    fill(buffer.make_mut_slice(), width as usize, shape, look, px.max(0.5));
    Image::from_rgba8_premultiplied(buffer)
}

fn fill(out: &mut [Rgba8Pixel], width: usize, shape: Shape, look: &Look, px: f32) {
    let sound = |v: f32| if v.is_finite() { v } else { 0.0 };
    let shape = Shape {
        x: sound(shape.x),
        y: sound(shape.y),
        w: sound(shape.w).max(0.0),
        h: sound(shape.h).max(0.0),
        radius: sound(shape.radius).max(0.0),
    };
    let rim = 1.2 * px;
    let (blur, drop) = (13.0 * px, 5.0 * px);
    let cast = Shape { y: shape.y + drop, ..shape };
    // The rim's light runs from the top left to the bottom right, like linear-gradient(155deg) in CSS.
    let (dx, dy) = (0.422_6_f32, 0.906_3_f32);
    let run = (shape.w * dx + shape.h * dy).max(1.0);
    let radius = shape.radius.min(shape.w / 2.0).min(shape.h / 2.0);
    let sheen_run = (60.0 * px).min(shape.h).max(1.0);

    for (row, line) in out.chunks_exact_mut(width).enumerate() {
        let py = row as f32 + 0.5;
        let down = ((py - shape.y) / sheen_run).clamp(0.0, 1.0);
        let body = over(rgba(look.tint), [255.0, 255.0, 255.0, look.sheen * (1.0 - down) * (1.0 - down)]);
        let body_px = pack(body);

        // Two stretches of a row have one colour, so they are filled at once: well inside the glass, and the shadow
        // straight above or below it. Beyond the shadow nothing is painted.
        let edge = (py - shape.y).min(shape.y + shape.h - py);
        let near = rim + 1.0;
        let (inset, flat) = if edge > near {
            let (r, up) = (radius - near, radius - edge);
            let bend = if up > 0.0 { radius - (r * r - up * up).max(0.0).sqrt() } else { near };
            (bend.max(near), body_px)
        } else if edge < -1.0 {
            let s = shade(cast.distance(shape.x + shape.w / 2.0, py), blur) * look.shadow;
            (radius, pack([0.0, 0.0, 0.0, s]))
        } else {
            (f32::MAX, body_px)
        };
        let col_at = |x: f32| x.clamp(0.0, width as f32) as usize;
        let (from, to) = (col_at((shape.x + inset).ceil()), col_at((shape.x + shape.w - inset).floor()));
        let (first, last) = (col_at((shape.x - blur).floor()), col_at((shape.x + shape.w + blur).ceil()));
        if py < cast.y - blur - 1.0 && edge < -1.0 || py > cast.y + cast.h + blur + 1.0 {
            continue;
        }

        let mut col = first;
        while col < last {
            if col == from && to > from {
                line[from..to].fill(flat);
                col = to;
                continue;
            }
            let x = col as f32 + 0.5;
            let d = shape.distance(x, py);
            let inside = (0.5 - d).clamp(0.0, 1.0);
            let mut c = [0.0; 4];
            if inside < 1.0 {
                let s = shade(cast.distance(x, py), blur) * look.shadow;
                c = [0.0, 0.0, 0.0, s * (1.0 - inside)];
            }
            if inside > 0.0 {
                let ring = (d + rim + 0.5).clamp(0.0, 1.0);
                let mut glass = body;
                if ring > 0.0 {
                    let t = (((x - shape.x) * dx + (py - shape.y) * dy) / run).clamp(0.0, 1.0);
                    let light = if t < 0.32 {
                        mix(look.rim_bright, look.rim_dim, t / 0.32)
                    } else if t < 0.66 {
                        look.rim_dim
                    } else {
                        mix(look.rim_dim, look.rim_bright * 0.8, (t - 0.66) / 0.34)
                    };
                    glass = over(body, [255.0, 255.0, 255.0, light * ring]);
                }
                for (a, b) in c.iter_mut().zip(glass) {
                    *a += b * inside;
                }
            }
            line[col] = pack(c);
            col += 1;
        }
    }
}

/// How dark the shadow is at this distance from the shape that casts it: an S curve close to a Gaussian blur.
fn shade(d: f32, blur: f32) -> f32 {
    let t = (0.5 - d / (2.0 * blur)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Colour with straight alpha to premultiplied, still 0 to 255 for the colours and 0 to 1 for alpha.
fn rgba(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// Puts a colour with straight alpha on top of a premultiplied one.
fn over(under: [f32; 4], top: [f32; 4]) -> [f32; 4] {
    let t = rgba(top);
    let keep = 1.0 - t[3];
    [t[0] + under[0] * keep, t[1] + under[1] * keep, t[2] + under[2] * keep, t[3] + under[3] * keep]
}

fn pack(c: [f32; 4]) -> Rgba8Pixel {
    let a = (c[3] * 255.0 + 0.5).clamp(0.0, 255.0);
    let part = |v: f32| (v + 0.5).clamp(0.0, a) as u8;
    Rgba8Pixel { r: part(c[0]), g: part(c[1]), b: part(c[2]), a: a as u8 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted(w: u32, h: u32, shape: Shape, dark: bool) -> Vec<Rgba8Pixel> {
        let mut out = vec![Rgba8Pixel::default(); (w * h) as usize];
        fill(&mut out, w as usize, shape, if dark { &DARK } else { &LIGHT }, 1.0);
        out
    }

    #[test]
    fn corners_are_clear_and_the_middle_is_glass() {
        let shape = Shape { x: 22.0, y: 22.0, w: 156.0, h: 34.0, radius: 17.0 };
        for dark in [true, false] {
            let p = painted(200, 78, shape, dark);
            assert_eq!(p[0].a, 0, "the corner of the window lets clicks through");
            let mid = p[39 * 200 + 100];
            assert!(mid.a > 220 && mid.r <= mid.a);
            assert!(p.iter().all(|c| c.r <= c.a && c.g <= c.a && c.b <= c.a), "colours stay premultiplied");
        }
    }

    #[test]
    fn filling_in_stretches_changes_nothing() {
        // Without its flat middle, a shape of the same outline is painted pixel by pixel.
        for (w, h, radius) in [(156.0, 34.0, 17.0), (120.5, 140.25, 28.0), (90.0, 92.0, 32.0)] {
            let shape = Shape { x: 22.0, y: 22.3, w, h, radius };
            let (cols, rows) = (w as u32 + 46, h as u32 + 50);
            let quick = painted(cols, rows, shape, true);
            for (i, p) in quick.iter().enumerate() {
                let (x, y) = ((i as u32 % cols) as f32 + 0.5, (i as u32 / cols) as f32 + 0.5);
                let d = shape.distance(x, y);
                let cast = Shape { y: shape.y + 5.0, ..shape };
                let want = if d >= 0.5 { shade(cast.distance(x, y), 13.0) * DARK.shadow * 255.0 } else { 246.0 };
                let ok = if d >= 0.5 { (p.a as f32 - want).abs() < 1.6 } else { d > -0.5 || p.a as f32 >= want - 2.0 };
                assert!(ok, "{x} {y}: {} instead of {want}", p.a);
            }
        }
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        for (w, h, s) in [(1, 1, 0.0), (3, 3, -5.0), (50, 20, 500.0), (40, 40, f32::NAN)] {
            painted(w, h, Shape { x: s, y: s, w: s, h: s, radius: s }, true);
        }
    }
}
