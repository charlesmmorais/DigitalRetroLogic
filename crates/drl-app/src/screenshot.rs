//! `DRL_SCREENSHOT=<file.bmp>`: saves a screenshot of the window after a
//! few frames, then closes it (for checking the layout without a person).
//! Ported from DigitalBinaryLogic.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::ColorImage;

/// A pending screenshot.
pub struct Screenshot {
    path: PathBuf,
    frame: u32,
    at: u32,
    done: Arc<AtomicBool>,
    requested: bool,
}

impl Screenshot {
    /// Reads `DRL_SCREENSHOT`.
    pub fn from_env() -> Option<Screenshot> {
        let path = std::env::var_os("DRL_SCREENSHOT")?;
        Some(Screenshot {
            path: PathBuf::from(path),
            frame: 0,
            // DRL_SCREENSHOT_FRAME=<n> waits longer (default: frame 45).
            at: std::env::var("DRL_SCREENSHOT_FRAME")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(45),
            done: Arc::new(AtomicBool::new(false)),
            requested: false,
        })
    }

    /// Call once per frame.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        ctx.request_repaint();
        if self.frame == self.at && !self.requested {
            self.requested = true;
            let path = self.path.clone();
            let done = Arc::clone(&self.done);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                move |img| {
                    if let Err(e) = write_bmp(&path, &img) {
                        eprintln!("screenshot failed: {e}");
                    }
                    done.store(true, Ordering::SeqCst);
                },
            )));
        }
        if self.done.load(Ordering::SeqCst) || self.frame > self.at.saturating_add(600) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn write_bmp(path: &Path, img: &ColorImage) -> std::io::Result<()> {
    let [w, h] = img.size;
    let row = (w * 3).div_ceil(4) * 4;
    let data_len = row * h;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"BM")?;
    f.write_all(&((54 + data_len) as u32).to_le_bytes())?;
    f.write_all(&[0; 4])?;
    f.write_all(&54u32.to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(w as i32).to_le_bytes())?;
    f.write_all(&(h as i32).to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&24u16.to_le_bytes())?;
    f.write_all(&[0; 24])?;
    let pad = vec![0u8; row - w * 3];
    for y in (0..h).rev() {
        for x in 0..w {
            let c = img.pixels.get(y * w + x).copied().unwrap_or_default();
            f.write_all(&[c.b(), c.g(), c.r()])?;
        }
        f.write_all(&pad)?;
    }
    f.flush()
}
