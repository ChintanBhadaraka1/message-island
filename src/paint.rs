//! The small signs of the interface: a phone, a cross, a gear and so on. Slint's software renderer can't draw curves, so
//! they are painted here. Every shape is a distance function, which gives smooth edges at any size.

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};

type Point = (f32, f32);

struct Painter {
    out: SharedPixelBuffer<Rgba8Pixel>,
    /// Real pixels per unit of the drawing.
    zoom: f32,
    at: Point,
    turn: f32,
    size: f32,
}

impl Painter {
    /// A clear picture of this size in logical pixels.
    fn new(width: f32, height: f32, px: f32) -> Self {
        let real = |v: f32| (v * px).ceil().clamp(1.0, 4096.0) as u32;
        let out = SharedPixelBuffer::new(real(width), real(height));
        Self { out, zoom: px, at: (0.0, 0.0), turn: 0.0, size: 1.0 }
    }

    fn image(self) -> Image {
        Image::from_rgba8_premultiplied(self.out)
    }

    /// Draws with its own origin, rotation in degrees and scale on top of the current ones.
    fn place(&mut self, at: Point, degrees: f32, size: f32, draw: impl FnOnce(&mut Self)) {
        let before = (self.at, self.turn, self.size);
        self.at = self.outer(at);
        self.turn += degrees.to_radians();
        self.size *= size;
        draw(self);
        (self.at, self.turn, self.size) = before;
    }

    fn outer(&self, p: Point) -> Point {
        let (s, c) = self.turn.sin_cos();
        let (x, y) = (p.0 * self.size, p.1 * self.size);
        (self.at.0 + x * c - y * s, self.at.1 + x * s + y * c)
    }

    /// Fills where `distance` is negative. The shape lies within `reach` of `middle`.
    fn fill(&mut self, middle: Point, reach: f32, color: Color, distance: impl Fn(f32, f32) -> f32) {
        let alpha = color.alpha() as f32 / 255.0;
        if alpha <= 0.0 || self.size.is_nan() || self.size <= 0.0 {
            return;
        }
        let (mx, my) = self.outer(middle);
        let (width, height) = (self.out.width() as usize, self.out.height() as usize);
        let r = reach * self.size + 1.5 / self.zoom;
        let range = |m: f32, most: usize| {
            let from = ((m - r) * self.zoom).floor().clamp(0.0, most as f32) as usize;
            from..(((m + r) * self.zoom).ceil().clamp(0.0, most as f32) as usize).max(from)
        };
        let (cols, rows) = (range(mx, width), range(my, height));
        let (sin, cos) = self.turn.sin_cos();
        let scale = self.size * self.zoom;
        let ink = [color.red() as f32, color.green() as f32, color.blue() as f32];
        let (at, zoom, size) = (self.at, self.zoom, self.size);
        let pixels = self.out.make_mut_slice();
        for row in rows {
            for col in cols.clone() {
                let (x, y) = ((col as f32 + 0.5) / zoom - at.0, (row as f32 + 0.5) / zoom - at.1);
                let (lx, ly) = ((x * cos + y * sin) / size, (y * cos - x * sin) / size);
                let cover = (0.5 - distance(lx, ly) * scale).clamp(0.0, 1.0) * alpha;
                if cover > 0.0 {
                    let p = &mut pixels[row * width + col];
                    let keep = 1.0 - cover;
                    let a = cover * 255.0 + p.a as f32 * keep;
                    let part = |c: f32, under: u8| (c * cover + under as f32 * keep + 0.5).min(a + 0.5) as u8;
                    *p = Rgba8Pixel {
                        r: part(ink[0], p.r),
                        g: part(ink[1], p.g),
                        b: part(ink[2], p.b),
                        a: (a + 0.5) as u8,
                    };
                }
            }
        }
    }

    fn circle(&mut self, c: Point, r: f32, color: Color) {
        self.fill(c, r, color, |x, y| (x - c.0).hypot(y - c.1) - r);
    }

    /// A rectangle with round corners.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        let (hw, hh) = (w / 2.0, h / 2.0);
        let (r, c) = (radius.min(hw).min(hh), (x + hw, y + hh));
        self.fill(c, hw.hypot(hh), color, |px, py| {
            let (qx, qy) = ((px - c.0).abs() - hw + r, (py - c.1).abs() - hh + r);
            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
        });
    }

    /// Part of a circle with round ends. Angles in degrees, clockwise from the top.
    fn arc(&mut self, c: Point, r: f32, from: f32, to: f32, width: f32, color: Color) {
        let points: Vec<Point> = (0..=12)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 12.0).to_radians();
                (c.0 + r * a.sin(), c.1 - r * a.cos())
            })
            .collect();
        self.line(&points, width, color);
    }

    /// Connected lines with round ends and joins.
    fn line(&mut self, points: &[Point], width: f32, color: Color) {
        let Some(first) = points.first() else { return };
        let bounds = points.iter().fold((first.0, first.1, first.0, first.1), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        });
        let middle = ((bounds.0 + bounds.2) / 2.0, (bounds.1 + bounds.3) / 2.0);
        let reach = (bounds.2 - bounds.0).hypot(bounds.3 - bounds.1) / 2.0 + width;
        self.fill(middle, reach, color, |x, y| {
            let near = points.windows(2).map(|w| to_segment((x, y), w[0], w[1])).fold(f32::MAX, f32::min);
            near.min((x - first.0).hypot(y - first.1)) - width / 2.0
        });
    }
}

fn to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
}

/// How far a place is from the edge of a star with five points, which are 7 away from the middle.
fn star(x: f32, y: f32) -> f32 {
    let corner = |i: usize| {
        let (a, r) = ((i as f32 * 36.0).to_radians(), if i.is_multiple_of(2) { 7.0 } else { 3.3 });
        (r * a.sin(), -r * a.cos())
    };
    let (mut near, mut inside) = (f32::MAX, false);
    for i in 0..10 {
        let (a, b) = (corner(i), corner((i + 1) % 10));
        near = near.min(to_segment((x, y), a, b));
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    if inside { -near } else { near }
}

/// Paints a sign on a square of 20 by 20 logical pixels, made larger or smaller to fit `size`.
pub fn sign(name: &str, color: Color, size: f32, px: f32) -> Image {
    let size = size.clamp(4.0, 200.0);
    let mut p = Painter::new(size, size, px.clamp(0.5, 8.0));
    p.place((size / 2.0, size / 2.0), 0.0, size / 20.0, |p| draw(p, name, color));
    p.image()
}

/// The origin is in the middle.
fn draw(p: &mut Painter, name: &str, c: Color) {
    match name {
        "close" => {
            p.line(&[(-4.5, -4.5), (4.5, 4.5)], 1.8, c);
            p.line(&[(4.5, -4.5), (-4.5, 4.5)], 1.8, c);
        }
        "check" => p.line(&[(-5.2, 0.4), (-1.6, 4.0), (5.4, -3.8)], 2.1, c),
        "pause" => {
            p.rect(-4.6, -5.5, 3.2, 11.0, 1.2, c);
            p.rect(1.4, -5.5, 3.2, 11.0, 1.2, c);
        }
        "play" => {
            for i in 0..9 {
                let t = i as f32 / 8.0;
                p.line(&[(-3.2 + 7.6 * t, -4.8 * (1.0 - t)), (-3.2 + 7.6 * t, 4.8 * (1.0 - t))], 1.8, c);
            }
        }
        "phone" | "missed" => {
            p.place(
                (0.0, if name == "missed" { 2.0 } else { 0.0 }),
                if name == "missed" { 0.0 } else { -45.0 },
                1.0,
                |p| {
                    // A handset: a bow with a thick piece at both ends
                    p.arc((0.0, 7.6), 8.4, -46.0, 46.0, 3.4, c);
                    p.place((-6.3, 2.4), -46.0, 1.0, |p| p.rect(-2.0, -1.4, 4.2, 5.2, 1.4, c));
                    p.place((6.3, 2.4), 46.0, 1.0, |p| p.rect(-2.2, -1.4, 4.2, 5.2, 1.4, c));
                },
            );
            if name == "missed" {
                p.line(&[(-4.4, -7.6), (0.0, -3.6), (4.4, -7.6)], 1.7, c);
            }
        }
        "meeting" => {
            p.rect(-8.2, -5.2, 11.0, 10.4, 2.6, c);
            for i in 0..6 {
                let t = i as f32 / 5.0;
                p.line(&[(4.7 + 3.0 * t, -1.6 - 2.2 * t), (4.7 + 3.0 * t, 1.6 + 2.2 * t)], 1.4, c);
            }
        }
        "gear" => {
            for i in 0..8 {
                p.place((0.0, 0.0), i as f32 * 45.0, 1.0, |p| p.rect(-1.5, -7.9, 3.0, 4.4, 1.0, c));
            }
            p.arc((0.0, 0.0), 4.4, 0.0, 180.0, 2.6, c);
            p.arc((0.0, 0.0), 4.4, 180.0, 360.0, 2.6, c);
        }
        "star" => p.fill((0.0, 0.0), 8.4, c, |x, y| star(x, y + 0.4) - 0.9),
        "star-line" => p.fill((0.0, 0.0), 8.4, c, |x, y| (star(x, y + 0.4) - 0.2).abs() - 0.75),
        "bubble" => {
            p.rect(-8.0, -6.6, 16.0, 11.0, 5.0, c);
            for i in 0..6 {
                let t = i as f32 / 5.0;
                p.line(&[(-4.2, 3.4 + 3.4 * t), (-4.2 + 3.6 * (1.0 - t), 3.4 + 3.4 * t)], 1.2, c);
            }
        }
        "alert" => {
            p.rect(-1.3, -7.2, 2.6, 9.0, 1.3, c);
            p.circle((0.0, 5.6), 1.7, c);
        }
        _ => {}
    }
}

#[cfg(test)]
const SIGNS: [&str; 12] =
    ["close", "check", "pause", "play", "phone", "missed", "meeting", "gear", "star", "star-line", "bubble", "alert"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sign_is_painted_inside_its_square() {
        for name in SIGNS {
            for px in [1.0, 2.5] {
                let image = sign(name, Color::from_argb_u8(200, 255, 30, 30), 20.0, px);
                let p = image.to_rgba8_premultiplied().unwrap();
                assert!(p.as_slice().iter().any(|c| c.a > 100), "{name} is empty");
                assert!(p.as_slice().iter().all(|c| c.r <= c.a && c.g <= c.a && c.b <= c.a), "{name}");
                let width = p.width() as usize;
                let edge = |i: usize| {
                    i.is_multiple_of(width) || i % width == width - 1 || i < width || i >= width * (width - 1)
                };
                assert!(p.as_slice().iter().enumerate().all(|(i, c)| !edge(i) || c.a < 40), "{name} is cut off");
            }
        }
        sign("no such sign", Color::default(), f32::NAN, f32::NAN);
    }
}
