//! A window without a screen, for pictures of the interface. Time stands still unless it is moved on by hand.

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{PhysicalSize, PlatformError};
use std::{cell::Cell, io, path::Path, rc::Rc, time::Duration};

pub struct Headless {
    pub window: Rc<MinimalSoftwareWindow>,
    time: Rc<Cell<Duration>>,
}

struct Quiet {
    window: Rc<MinimalSoftwareWindow>,
    time: Rc<Cell<Duration>>,
}

impl Platform for Quiet {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.time.get()
    }
}

/// A finished picture with straight (not premultiplied) alpha.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Headless {
    pub fn install(scale: f32) -> Result<Self, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let time = Rc::new(Cell::new(Duration::ZERO));
        let quiet = Quiet { window: window.clone(), time: time.clone() };
        slint::platform::set_platform(Box::new(quiet)).map_err(|e| PlatformError::Other(e.to_string()))?;
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        Ok(Self { window, time })
    }

    /// Moves the clock on in steps of one frame, so animations and timers run as they would on a screen.
    pub fn advance(&self, by: Duration) {
        let (step, end) = (Duration::from_millis(16), self.time.get() + by);
        while self.time.get() < end {
            self.time.set((self.time.get() + step).min(end));
            slint::platform::update_timers_and_animations();
        }
    }

    pub fn resize(&self, width: f32, height: f32) {
        let scale = self.window.scale_factor();
        self.window.set_size(PhysicalSize::new((width * scale).round() as u32, (height * scale).round() as u32));
    }

    /// Paints a frame into the same buffer again and again, as on a screen.
    pub fn frame(&self, pixels: &mut Vec<PremultipliedRgbaColor>) {
        let size = self.window.window().size();
        pixels.resize((size.width * size.height) as usize, PremultipliedRgbaColor::default());
        self.window.request_redraw();
        self.window.draw_if_needed(|r| {
            r.render(pixels, size.width as usize);
        });
    }

    pub fn picture(&self) -> Picture {
        let size = self.window.window().size();
        let mut pixels = Vec::new();
        self.frame(&mut pixels);
        let straight = |c: u8, a: u8| if a == 0 { 0 } else { (c as u32 * 255 / a as u32).min(255) as u8 };
        let rgba = pixels
            .iter()
            .flat_map(|p| [straight(p.red, p.alpha), straight(p.green, p.alpha), straight(p.blue, p.alpha), p.alpha])
            .collect();
        Picture { width: size.width, height: size.height, rgba }
    }
}

impl Picture {
    /// Puts the picture on a made-up desktop, to judge the glass.
    pub fn on_desktop(&mut self, dark: bool) {
        let (w, h) = (self.width as f32, self.height as f32);
        for (i, p) in self.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i as u32 % self.width) as f32 / w, (i as u32 / self.width) as f32 / h);
            let back = desktop(x, y, dark);
            for c in 0..3 {
                p[c] = ((p[c] as f32 * p[3] as f32 + back[c] * (255.0 - p[3] as f32)) / 255.0) as u8;
            }
            p[3] = 255;
        }
    }

    /// Writes a PNG without compression. It is only used for checks, so this saves a dependency.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        let mut raw = Vec::with_capacity(self.rgba.len() + self.height as usize);
        for line in self.rgba.chunks_exact(self.width as usize * 4) {
            raw.push(0);
            raw.extend_from_slice(line);
        }
        let mut data = vec![0x78, 0x01];
        let mut blocks = raw.chunks(65_535).peekable();
        while let Some(b) = blocks.next() {
            data.push(blocks.peek().is_none() as u8);
            data.extend_from_slice(&(b.len() as u16).to_le_bytes());
            data.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
            data.extend_from_slice(b);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &v in &raw {
            a = (a + v as u32) % 65_521;
            b = (b + a) % 65_521;
        }
        data.extend_from_slice(&(b << 16 | a).to_be_bytes());

        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut head = Vec::new();
        head.extend_from_slice(&self.width.to_be_bytes());
        head.extend_from_slice(&self.height.to_be_bytes());
        head.extend_from_slice(&[8, 6, 0, 0, 0]);
        for (name, body) in [(b"IHDR", &head), (b"IDAT", &data), (b"IEND", &Vec::new())] {
            png.extend_from_slice(&(body.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend_from_slice(name);
            png.extend_from_slice(body);
            let crc = crc32(&png[start..]);
            png.extend_from_slice(&crc.to_be_bytes());
        }
        std::fs::write(file, png)
    }
}

/// The colour of a made-up wallpaper at a place from 0 to 1: dunes at dusk, or by day.
fn desktop(x: f32, y: f32, dark: bool) -> [f32; 3] {
    let hill = |height: f32, wave: f32, at: f32| y > height + 0.07 * (x * wave + at).sin();
    let layers: [[f32; 3]; 4] = if dark {
        [[19.0, 42.0, 58.0], [27.0, 74.0, 84.0], [16.0, 52.0, 64.0], [10.0, 34.0, 46.0]]
    } else {
        [[196.0, 226.0, 230.0], [240.0, 214.0, 178.0], [222.0, 188.0, 150.0], [196.0, 158.0, 124.0]]
    };
    let glow = (1.0 - (x - 0.75).hypot((y - 0.1) * 0.8) * 1.4).max(0.0) * if dark { 60.0 } else { 40.0 };
    let base = if hill(0.86, 5.0, 1.0) {
        layers[3]
    } else if hill(0.66, 4.0, 3.0) {
        layers[2]
    } else if hill(0.48, 3.0, 0.4) {
        layers[1]
    } else {
        layers[0].map(|c| c + glow)
    };
    base.map(|c| c.min(255.0))
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, &b| {
        (0..8).fold(crc ^ b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 })
    })
}
