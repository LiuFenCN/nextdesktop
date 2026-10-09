//! Composite rain into the system wallpaper with rotating paths (SPI cache bust).
//!
//! Performance: paint on one thread, SPI on another — only the latest frame is
//! applied. Live BMP is written at the physical display size so Fill has no
//! letterbox (empty strip at the top).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::rain_native::{rand_f, RainParams, RainPreset};
use super::windows::set_system_wallpaper;

struct Particle {
    x: f32,
    y: f32,
    z: f32,
    vx: f32,
    vy: f32,
}

pub struct WallpaperCompositor {
    running: Arc<AtomicBool>,
    params: Arc<Mutex<RainParams>>,
    paint_thread: Option<JoinHandle<()>>,
    spi_thread: Option<JoinHandle<()>>,
    live_dir: PathBuf,
    last_live: Arc<Mutex<String>>,
    display: Arc<Mutex<(usize, usize)>>,
}

impl Default for WallpaperCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl WallpaperCompositor {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            params: Arc::new(Mutex::new(RainParams {
                preset: RainPreset::Rain,
                intensity: 0.8,
                wind_deg: 200.0,
                wind_kmh: 12.0,
                paused: false,
            immersive: false,
            })),
            paint_thread: None,
            spi_thread: None,
            live_dir: std::env::temp_dir(),
            last_live: Arc::new(Mutex::new(String::new())),
            display: Arc::new(Mutex::new((0, 0))),
        }
    }

    pub fn set_params(&self, params: RainParams) {
        if let Ok(mut p) = self.params.lock() {
            *p = params;
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn live_path(&self) -> String {
        self.last_live.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn display_size(&self) -> (usize, usize) {
        *self.display.lock().unwrap()
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // Detach — never join on the caller thread. SPI/paint can block inside
        // SystemParametersInfoW; an unbounded join freezes UI and the mouse.
        let _ = self.paint_thread.take();
        let _ = self.spi_thread.take();
    }

    pub fn start(&mut self, src_bmp: &str) -> Result<String, String> {
        self.stop();
        let src = PathBuf::from(src_bmp);
        if !src.exists() {
            return Err(format!("source bmp missing: {src_bmp}"));
        }

        let (pw, ph) = physical_display_size();
        // Cap live render size for SPI performance; WallpaperStyle=Fill
        // stretches the BMP to the full physical screen (no top letterbox).
        let (dw, dh) = if pw > 2560 {
            let scale = 2560.0 / pw as f64;
            (
                2560,
                (((ph as f64) * scale).round() as usize).clamp(720, 1600),
            )
        } else {
            (pw, ph)
        };
        *self.display.lock().unwrap() = (dw, dh);
        set_wallpaper_style_fill();

        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let params = self.params.clone();
        let dir = self.live_dir.clone();
        let last_live = self.last_live.clone();

        let (tx, rx): (SyncSender<PathBuf>, Receiver<PathBuf>) = mpsc::sync_channel(2);

        let spi_running = running.clone();
        let spi_last = last_live.clone();
        let spi_thread = std::thread::spawn(move || {
            spi_worker(rx, spi_running, spi_last);
        });

        let paint_thread = std::thread::spawn(move || {
            paint_loop(src, dw, dh, &dir, running, params, tx);
        });

        self.paint_thread = Some(paint_thread);
        self.spi_thread = Some(spi_thread);

        Ok(format!(
            "compositor start src={src_bmp} physical={pw}x{ph} live={dw}x{dh} dir={}",
            self.live_dir.display()
        ))
    }
}

/// HKCU wallpaper = Stretch so the image (and rain) covers the full screen.
/// Direct registry — PowerShell spawn here froze the mouse on every switch.
pub fn set_wallpaper_style_fill() {
    super::windows::set_wallpaper_style_registry("2", "0");
}

fn spi_worker(rx: Receiver<PathBuf>, running: Arc<AtomicBool>, last_live: Arc<Mutex<String>>) {
    let mut tick = 0u32;
    while running.load(Ordering::SeqCst) {
        let Ok(path) = rx.recv_timeout(Duration::from_millis(200)) else {
            continue;
        };
        // Drain to newest frame — skip stale ones.
        let mut latest = path;
        while let Ok(newer) = rx.try_recv() {
            latest = newer;
        }
        let s = latest.to_string_lossy().to_string();
        let _ = set_system_wallpaper(&s);
        if let Ok(mut last) = last_live.lock() {
            *last = s;
        }
        tick += 1;
        // Style is applied once at start — never re-spawn processes mid-loop.
        let _ = tick;
    }
}

fn physical_display_size() -> (usize, usize) {
    // Live-composited frames are capped at the primary display's physical
    // size; asking Win32 directly beats spawning PowerShell in this path.
    let m = super::monitors::primary();
    if m.width >= 800 && m.height >= 600 {
        return (m.width as usize, m.height as usize);
    }
    (1920, 1080)
}

fn paint_loop(
    src: PathBuf,
    dw: usize,
    dh: usize,
    dir: &Path,
    running: Arc<AtomicBool>,
    params: Arc<Mutex<RainParams>>,
    tx: SyncSender<PathBuf>,
) {
    let Some((sw, sh, source)) = load_bmp_bgra(&src) else {
        return;
    };
    let base = scale_bgra(&source, sw, sh, dw, dh);
    let mut frame = base.clone();
    let mut particles: Vec<Particle> = Vec::new();
    let mut last = Instant::now();
    let mut tick = 0.0f32;
    let mut flash = 0.0f32;
    let mut frame_i = 0u32;

    while running.load(Ordering::SeqCst) {
        // Suspended (fullscreen app on top, or battery saver): a composited
        // frame costs a full-buffer copy, a BMP write and an SPI broadcast.
        // None of it is visible, so idle instead.
        if crate::platform::suspend::is_suspended() {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().min(0.08);
        last = now;
        tick += dt;

        let cfg = *params.lock().unwrap();
        frame.copy_from_slice(&base);

        let intensity = cfg.intensity.clamp(0.0, 1.0);
        let active = !cfg.paused && intensity > 0.02 && cfg.preset != RainPreset::Clear;

        if active {
            // Keep particle budget reasonable for SPI path.
            let target = (((dw * dh) / 1600).max(80) as f32 * (0.4 + intensity * 1.4)) as usize;
            let target = target.min(2200);
            while particles.len() < target {
                particles.push(Particle {
                    x: rand_f() * dw as f32,
                    y: rand_f() * dh as f32,
                    z: rand_f(),
                    vx: 0.0,
                    vy: 0.0,
                });
            }
            if particles.len() > target {
                particles.truncate(target);
            }

            if cfg.preset == RainPreset::Thunder && rand_f() < dt * 0.4 * intensity {
                flash = 0.3 + rand_f() * 0.25;
            }
            if flash > 0.0 {
                flash = (flash - dt * 2.0).max(0.0);
                tint(&mut frame, dw, dh, (flash * 60.0) as u8);
            }

            let wind = (cfg.wind_kmh / 40.0) * cfg.wind_deg.to_radians().cos();
            let is_snow = matches!(cfg.preset, RainPreset::Snow | RainPreset::SnowShower);
            let is_rain = matches!(
                cfg.preset,
                RainPreset::Rain | RainPreset::Drizzle | RainPreset::Shower | RainPreset::Thunder
            );
            if is_rain || is_snow {
                let fall = if is_snow {
                    48.0
                } else if cfg.preset == RainPreset::Drizzle {
                    380.0
                } else {
                    780.0
                };
                for p in particles.iter_mut() {
                    if is_snow {
                        p.vy = fall * (0.5 + p.z);
                        p.vx = wind * 28.0 + (tick * 2.0 + p.y * 0.02).sin() * 16.0;
                    } else {
                        p.vy = fall * (0.7 + p.z * 0.5);
                        p.vx = wind * 90.0 + 8.0;
                    }
                    p.x += p.vx * dt;
                    p.y += p.vy * dt;
                    if p.y > dh as f32 + 20.0 {
                        p.y = -20.0;
                        p.x = rand_f() * dw as f32;
                    }
                    if p.x > dw as f32 + 24.0 {
                        p.x = -20.0;
                    }
                    if p.x < -24.0 {
                        p.x = dw as f32 + 20.0;
                    }
                    if is_snow {
                        stamp_snow(&mut frame, dw, dh, p.x, p.y, 1.2 + p.z * 2.0);
                    } else {
                        stamp_rain(&mut frame, dw, dh, p.x, p.y, 10.0 + p.z * 20.0);
                    }
                }
            }
        }

        let live = dir.join(format!("nexdesk_live_{}.bmp", frame_i % 4));
        frame_i = frame_i.wrapping_add(1);
        if save_bmp_bgra(&live, dw, dh, &frame) {
            let _ = tx.try_send(live);
        }

        // Paint ~20fps; SPI thread will drop frames if slower.
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn scale_bgra(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let sy = y * sh / dh;
        let src_row = sy * sw;
        let dst_row = y * dw;
        for x in 0..dw {
            let sx = x * sw / dw;
            let sp = (src_row + sx) * 4;
            let dp = (dst_row + x) * 4;
            out[dp] = src[sp];
            out[dp + 1] = src[sp + 1];
            out[dp + 2] = src[sp + 2];
            out[dp + 3] = 255;
        }
    }
    out
}

fn tint(frame: &mut [u8], w: usize, h: usize, add: u8) {
    if add == 0 {
        return;
    }
    for i in 0..(w * h) {
        let b = i * 4;
        frame[b] = frame[b].saturating_add(add);
        frame[b + 1] = frame[b + 1].saturating_add(add);
        frame[b + 2] = frame[b + 2].saturating_add(add);
    }
}

fn stamp_rain(frame: &mut [u8], w: usize, h: usize, x: f32, y: f32, len: f32) {
    let steps = len.max(6.0) as i32;
    for i in 0..steps {
        let py = y - len * (i as f32 / steps as f32);
        blend_px(frame, w, h, x as i32, py as i32, 200, 220, 255, 145);
    }
}

fn stamp_snow(frame: &mut [u8], w: usize, h: usize, x: f32, y: f32, r: f32) {
    let xi = x as i32;
    let yi = y as i32;
    let rad = r.max(1.0) as i32;
    for dy in -rad..=rad {
        for dx in -rad..=rad {
            if dx * dx + dy * dy <= rad * rad {
                blend_px(frame, w, h, xi + dx, yi + dy, 245, 248, 255, 160);
            }
        }
    }
}

fn blend_px(frame: &mut [u8], w: usize, h: usize, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
    if x < 0 || y < 0 || x as usize >= w || y as usize >= h || a == 0 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    let af = a as f32 / 255.0;
    frame[idx] = (frame[idx] as f32 * (1.0 - af) + b as f32 * af) as u8;
    frame[idx + 1] = (frame[idx + 1] as f32 * (1.0 - af) + g as f32 * af) as u8;
    frame[idx + 2] = (frame[idx + 2] as f32 * (1.0 - af) + r as f32 * af) as u8;
}

fn load_bmp_bgra(path: &Path) -> Option<(usize, usize, Vec<u8>)> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 54 || &data[0..2] != b"BM" {
        return None;
    }
    let off = u32::from_le_bytes(data[10..14].try_into().ok()?) as usize;
    let width = i32::from_le_bytes(data[18..22].try_into().ok()?);
    let height = i32::from_le_bytes(data[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(data[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(data[30..34].try_into().ok()?);
    if compression != 0 || !(bpp == 24 || bpp == 32) {
        return None;
    }
    let w = width.unsigned_abs() as usize;
    let h = height.unsigned_abs() as usize;
    let top_down = height < 0;
    let bytes_pp = (bpp / 8) as usize;
    let stride = (w * bytes_pp + 3) & !3;
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        let src_row = if top_down { row } else { h - 1 - row };
        let s = off + src_row * stride;
        if s + w * bytes_pp > data.len() {
            return None;
        }
        for col in 0..w {
            let sp = s + col * bytes_pp;
            let dp = (row * w + col) * 4;
            out[dp] = data[sp];
            out[dp + 1] = data[sp + 1];
            out[dp + 2] = data[sp + 2];
            out[dp + 3] = 255;
        }
    }
    Some((w, h, out))
}

/// 24-bit BMP (smaller files → faster SPI) at exact display size.
fn save_bmp_bgra(path: &Path, w: usize, h: usize, bgra: &[u8]) -> bool {
    let row = w * 3;
    let stride = (row + 3) & !3;
    let image_size = stride * h;
    let file_size = 54 + image_size;
    let mut buf = vec![0u8; file_size];
    buf[0] = b'B';
    buf[1] = b'M';
    buf[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    buf[10..14].copy_from_slice(&54u32.to_le_bytes());
    buf[14..18].copy_from_slice(&40u32.to_le_bytes());
    buf[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    buf[22..26].copy_from_slice(&(h as i32).to_le_bytes());
    buf[26..28].copy_from_slice(&1u16.to_le_bytes());
    buf[28..30].copy_from_slice(&24u16.to_le_bytes());
    buf[30..34].copy_from_slice(&0u32.to_le_bytes());
    buf[34..38].copy_from_slice(&(image_size as u32).to_le_bytes());
    for r in 0..h {
        let src_row = h - 1 - r;
        let src = src_row * w * 4;
        let dst = 54 + r * stride;
        for x in 0..w {
            let sp = src + x * 4;
            let dp = dst + x * 3;
            buf[dp] = bgra[sp];
            buf[dp + 1] = bgra[sp + 1];
            buf[dp + 2] = bgra[sp + 2];
        }
    }
    std::fs::write(path, &buf).is_ok()
}
