//! The completion reward when every everyday postcard (`COMMON` + `RARE`) has
//! been collected: a golden secret postcard showing a 112x84 pixel-art snapshot
//! of the user's own desktop wallpaper, a pixel-art golden crown for the
//! mascot, gilded envelope/card/seal transforms, and deterministic pixel-art
//! confetti trajectories driven purely by the GPU compositor.

use std::sync::OnceLock;

use muelle_shell::icons::IconImage;
use windows::{
    UI::Color,
    Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_SYSTEM},
    core::PCWSTR,
};

use super::window::{CANVAS, SCENE};

/// A single GPU-animated pixel-art confetti flake launched from the golden
/// envelope mouth when the secret completion postcard rises.
#[derive(Clone, Copy, Debug)]
pub struct ConfettiFlake {
    pub color: Color,
    pub size: (f32, f32),
    pub start_x: f32,
    pub dx: f32,
    pub lift: f32,
    pub drop: f32,
    pub spin: f32,
    pub delay: u64,
    pub duration: u64,
}

/// Center-crops `source` to 4:3 (`112 x 84`) and converts it into a crisp,
/// warm pixel-art postcard image with subtle retro color quantization, warm
/// corner vignette, and a miniature Muelle Dock at the bottom edge.
#[must_use]
pub fn pixelate_scene(source: &IconImage) -> Option<IconImage> {
    let (dst_w, dst_h) = SCENE;
    if source.width == 0 || source.height == 0 {
        return None;
    }
    let expected = (source.width as usize)
        .checked_mul(source.height as usize)?
        .checked_mul(4)?;
    if source.bgra.len() < expected {
        return None;
    }

    // Center-crop source to 112:84 (4:3) before downsampling.
    let (src_w, src_h) = (source.width, source.height);
    let (crop_w, crop_h) =
        if u64::from(src_w) * u64::from(dst_h) > u64::from(src_h) * u64::from(dst_w) {
            (
                ((u64::from(src_h) * u64::from(dst_w)) / u64::from(dst_h)).max(1) as u32,
                src_h,
            )
        } else {
            (
                src_w,
                ((u64::from(src_w) * u64::from(dst_h)) / u64::from(dst_w)).max(1) as u32,
            )
        };
    let crop_x = (src_w - crop_w) / 2;
    let crop_y = (src_h - crop_h) / 2;

    let mut bgra = Vec::with_capacity((dst_w * dst_h * 4) as usize);
    for dy in 0..dst_h {
        let y0 = crop_y + ((u64::from(dy) * u64::from(crop_h)) / u64::from(dst_h)) as u32;
        let y1 = (crop_y + ((u64::from(dy + 1) * u64::from(crop_h)) / u64::from(dst_h)) as u32)
            .max(y0 + 1)
            .min(crop_y + crop_h);
        let ny = (dy as f32 + 0.5) / dst_h as f32 - 0.5;
        for dx in 0..dst_w {
            let x0 = crop_x + ((u64::from(dx) * u64::from(crop_w)) / u64::from(dst_w)) as u32;
            let x1 = (crop_x + ((u64::from(dx + 1) * u64::from(crop_w)) / u64::from(dst_w)) as u32)
                .max(x0 + 1)
                .min(crop_x + crop_w);
            let (mut sb, mut sg, mut sr, mut count) = (0u64, 0u64, 0u64, 0u64);
            for sy in y0..y1 {
                let row = sy as usize * src_w as usize;
                for sx in x0..x1 {
                    let off = (row + sx as usize) * 4;
                    sb += u64::from(source.bgra[off]);
                    sg += u64::from(source.bgra[off + 1]);
                    sr += u64::from(source.bgra[off + 2]);
                    count += 1;
                }
            }
            let nx = (dx as f32 + 0.5) / dst_w as f32 - 0.5;
            // Subtle warm postcard corner vignette so the pixel mascot pops.
            let dist = (nx * nx + ny * ny).sqrt();
            let shade = (1.06 - dist * 0.24).clamp(0.84, 1.04);
            let quant = |sum: u64, warmth: f32| -> u8 {
                let raw = ((sum / count) as f32 * shade * warmth).clamp(0.0, 255.0);
                // Mild 32-level posterization gives a cozy pixel-art finish.
                ((raw / 8.0).round() * 8.0).clamp(0.0, 255.0) as u8
            };
            bgra.push(quant(sb, 0.96));
            bgra.push(quant(sg, 1.00));
            bgra.push(quant(sr, 1.03));
            bgra.push(255);
        }
    }

    draw_mini_dock(&mut bgra, dst_w, dst_h);
    Some(IconImage {
        width: dst_w,
        height: dst_h,
        bgra,
    })
}

/// Cozy 112x84 starry twilight desktop scene built from `desktop_rgb` when no
/// wallpaper image is available (for example, a solid-color desktop or before
/// the background snapshot finishes).
#[must_use]
pub fn starry_desktop_scene([dr, dg, db]: [u8; 3]) -> IconImage {
    let (w, h) = SCENE;
    let base_r = f32::from(dr).max(28.0);
    let base_g = f32::from(dg).max(36.0);
    let base_b = f32::from(db).max(58.0);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let t = y as f32 / (h - 1) as f32;
        let sky = 0.45 + 0.75 * t;
        let horizon = (1.0 - (t - 0.72).abs() * 3.5).max(0.0);
        for x in 0..w {
            let r = (base_r * sky + 48.0 * horizon).clamp(14.0, 255.0) as u8;
            let g = (base_g * sky + 34.0 * horizon).clamp(16.0, 255.0) as u8;
            let b = (base_b * sky + 26.0 * horizon).clamp(24.0, 255.0) as u8;
            // Deterministic pixel stars in the upper sky.
            let hash = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 257;
            if y < h * 2 / 3 && hash == 0 {
                bgra.extend_from_slice(&[230, 244, 255, 255]);
            } else if y < h / 2 && hash == 17 {
                bgra.extend_from_slice(&[180, 224, 255, 255]);
            } else {
                bgra.extend_from_slice(&[b, g, r, 255]);
            }
        }
    }
    draw_mini_dock(&mut bgra, w, h);
    IconImage {
        width: w,
        height: h,
        bgra,
    }
}

/// Draws a tiny pixel-art Muelle Dock bar along the bottom edge of the 112x84
/// desktop postcard so it unmistakably reads as "your own desktop".
fn draw_mini_dock(bgra: &mut [u8], w: u32, h: u32) {
    let left = 26;
    let right = w - 26;
    let top = h - 10;
    let bottom = h - 3;
    let blend = |bgra: &mut [u8], x: u32, y: u32, rgb: [u8; 3], alpha: f32| {
        if x >= w || y >= h {
            return;
        }
        let off = ((y * w + x) * 4) as usize;
        let inv = 1.0 - alpha;
        bgra[off] = (f32::from(bgra[off]) * inv + f32::from(rgb[2]) * alpha) as u8;
        bgra[off + 1] = (f32::from(bgra[off + 1]) * inv + f32::from(rgb[1]) * alpha) as u8;
        bgra[off + 2] = (f32::from(bgra[off + 2]) * inv + f32::from(rgb[0]) * alpha) as u8;
        bgra[off + 3] = 255;
    };

    for y in top..bottom {
        for x in left..right {
            let corner = (x == left || x + 1 == right) && (y == top || y + 1 == bottom);
            if corner {
                continue;
            }
            if y == top {
                // Top glass specular rim.
                blend(bgra, x, y, [255, 245, 215], 0.55);
            } else {
                blend(bgra, x, y, [22, 24, 34], 0.62);
            }
        }
    }
    // Tiny colorful app icons sitting inside the mini Dock.
    let icons: [[u8; 3]; 7] = [
        [96, 175, 255],
        [255, 196, 77],
        [244, 114, 182],
        [74, 222, 128],
        [167, 139, 250],
        [251, 146, 60],
        [226, 232, 240],
    ];
    for (i, color) in icons.iter().enumerate() {
        let ix = left + 7 + (i as u32) * 7;
        for dy in 0..4 {
            for dx in 0..4 {
                blend(bgra, ix + dx, top + 2 + dy, *color, 0.92);
            }
        }
    }
}

/// Handcrafted 11x7 pixel-art golden crown worn by the mascot on the secret
/// golden postcard, stamp, and album completion badge.
#[must_use]
pub fn crown_sprite() -> IconImage {
    const ART: &[&str] = &[
        ".o...o...o.",
        "oYo.oYo.oYo",
        "oGYoGYGoYGo",
        "oGYYYYYYGGo",
        "oGRYBYGYRGo",
        "oGGGGGGGGGo",
        ".ooooooooo.",
    ];
    let width = ART[0].len() as u32;
    let height = ART.len() as u32;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for row in ART {
        for ch in row.bytes() {
            let px: [u8; 4] = match ch {
                b'o' => [20, 70, 120, 255],   // dark antique bronze outline
                b'G' => [42, 168, 226, 255],  // rich gold
                b'Y' => [130, 232, 255, 255], // bright specular gold
                b'R' => [72, 64, 235, 255],   // ruby gem
                b'B' => [245, 195, 70, 255],  // sapphire gem
                _ => [0, 0, 0, 0],
            };
            bgra.extend_from_slice(&px);
        }
    }
    IconImage {
        width,
        height,
        bgra,
    }
}

/// Transforms a postcard or envelope sprite into a warm antique gold-foil
/// edition while preserving alpha transparency and pixel shading.
#[must_use]
pub fn gild_paper(image: &IconImage) -> IconImage {
    let mut bgra = Vec::with_capacity(image.bgra.len());
    for &[b, g, r, a] in image.bgra.as_chunks::<4>().0 {
        if a == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let af = f32::from(a) / 255.0;
        let ur = (f32::from(r) / af).min(255.0);
        let ug = (f32::from(g) / af).min(255.0);
        let ub = (f32::from(b) / af).min(255.0);
        let luma = 0.299 * ur + 0.587 * ug + 0.114 * ub;
        let (nr, ng, nb) = if luma > 215.0 {
            // Cream/paper highlights -> warm champagne gold.
            (
                (ur * 1.02).min(255.0),
                (ug * 0.96).min(255.0),
                (ub * 0.72).min(255.0),
            )
        } else if luma > 130.0 {
            // Mid kraft / borders -> rich antique gold.
            (
                (ur * 1.06 + 18.0).min(255.0),
                (ug * 0.92 + 6.0).min(255.0),
                (ub * 0.45).min(255.0),
            )
        } else {
            // Dark outlines -> warm bronze.
            (
                (ur * 1.08 + 10.0).min(255.0),
                (ug * 0.88).min(255.0),
                (ub * 0.42).min(255.0),
            )
        };
        bgra.push((nb * af).round().clamp(0.0, 255.0) as u8);
        bgra.push((ng * af).round().clamp(0.0, 255.0) as u8);
        bgra.push((nr * af).round().clamp(0.0, 255.0) as u8);
        bgra.push(a);
    }
    IconImage {
        width: image.width,
        height: image.height,
        bgra,
    }
}

/// Transforms the wax seal into a gleaming royal gold seal with bright
/// specular gold highlights and deep burnished bronze shadows.
#[must_use]
pub fn gild_seal(image: &IconImage) -> IconImage {
    let mut bgra = Vec::with_capacity(image.bgra.len());
    for &[b, g, r, a] in image.bgra.as_chunks::<4>().0 {
        if a == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let af = f32::from(a) / 255.0;
        let ur = (f32::from(r) / af).min(255.0);
        let ug = (f32::from(g) / af).min(255.0);
        let ub = (f32::from(b) / af).min(255.0);
        let luma = (0.299 * ur + 0.587 * ug + 0.114 * ub) / 255.0;
        let (nr, ng, nb) = if luma > 0.62 {
            (255.0, 236.0, 140.0)
        } else if luma > 0.34 {
            (242.0, 188.0, 52.0)
        } else {
            (142.0, 88.0, 22.0)
        };
        bgra.push((nb * af).round().clamp(0.0, 255.0) as u8);
        bgra.push((ng * af).round().clamp(0.0, 255.0) as u8);
        bgra.push((nr * af).round().clamp(0.0, 255.0) as u8);
        bgra.push(a);
    }
    IconImage {
        width: image.width,
        height: image.height,
        bgra,
    }
}

/// Applies a crisp double-beveled gold foil rim around the `120 x 92` card
/// frame so the secret card stands apart from every regular postcard.
#[must_use]
pub fn gild_card_frame(image: &IconImage) -> IconImage {
    let mut out = gild_paper(image);
    let (w, h) = (out.width, out.height);
    if w < 10 || h < 10 {
        return out;
    }
    for y in 0..h {
        for x in 0..w {
            let off = ((y * w + x) * 4) as usize;
            if out.bgra[off + 3] == 0 {
                continue;
            }
            let edge = x.min(w - 1 - x).min(y).min(h - 1 - y);
            let corner_cut = (x == 0 || x == w - 1) && (y == 0 || y == h - 1);
            if corner_cut {
                continue;
            }
            if edge == 0 {
                // Outer bronze-gold border.
                out.bgra[off..off + 4].copy_from_slice(&[28, 126, 184, 255]);
            } else if edge == 1 {
                // Bright inner gold bevel (brighter along top-left catchlight).
                let bright = x < w / 2 || y < h / 2;
                let px = if bright {
                    [138, 232, 255, 255]
                } else {
                    [62, 182, 234, 255]
                };
                out.bgra[off..off + 4].copy_from_slice(&px);
            } else if edge == 2 {
                // Soft champagne inner hairline.
                out.bgra[off..off + 4].copy_from_slice(&[178, 232, 250, 255]);
            }
        }
    }
    out
}

/// 36 deterministic pixel-art confetti flakes fanning upward and outward from
/// the golden envelope mouth (`CANVAS.0 / 2.0`) in two celebratory waves: an
/// initial burst as the card emerges and a second golden shower at the apex.
#[must_use]
pub fn confetti_burst() -> Vec<ConfettiFlake> {
    const PALETTE: [(u8, u8, u8); 7] = [
        (255, 214, 70),  // bright gold
        (255, 246, 186), // champagne sparkle
        (255, 118, 118), // festive coral
        (114, 214, 255), // sky blue
        (124, 232, 166), // mint green
        (244, 146, 214), // rose pink
        (255, 184, 52),  // warm amber gold
    ];
    let center = CANVAS.0 / 2.0;
    (0..36u32)
        .map(|i| {
            let second_wave = i >= 24;
            let wave_idx = if second_wave { i - 24 } else { i };
            let wave_len = if second_wave { 12.0 } else { 24.0 };
            let (r, g, b) = if second_wave && wave_idx.is_multiple_of(2) {
                PALETTE[0]
            } else {
                PALETTE[(i as usize) % PALETTE.len()]
            };
            // Spread symmetrically across left and right wings.
            let t = (wave_idx as f32 + 0.5) / wave_len;
            let fan = t * 2.0 - 1.0; // -0.96 .. +0.96
            let jitter = (((i.wrapping_mul(37) + 11) % 13) as f32 / 12.0) - 0.5;
            let start_x = (center + fan * 20.0).clamp(14.0, CANVAS.0 - 14.0);
            let dx = fan * if second_wave { 54.0 } else { 48.0 } + jitter * 12.0;
            let lift = if second_wave {
                58.0 + ((i.wrapping_mul(29) + 5) % 42) as f32
            } else {
                48.0 + ((i.wrapping_mul(29) + 5) % 46) as f32
            };
            let drop = 28.0 + ((i.wrapping_mul(19) + 7) % 42) as f32;
            let size = match i % 4 {
                0 => (4.0, 2.0),
                1 => (2.0, 2.0),
                2 => (2.0, 4.0),
                _ => (3.0, 2.0),
            };
            let spin_dir = if i.is_multiple_of(2) { 1.0 } else { -1.0 };
            let spin = spin_dir * (260.0 + ((i * 53) % 280) as f32);
            let delay = if second_wave {
                320 + u64::from((wave_idx * 23) % 200)
            } else {
                u64::from((wave_idx * 17) % 140)
            };
            let duration = 1040 + u64::from((i * 41) % 420);
            ConfettiFlake {
                color: Color {
                    A: 255,
                    R: r,
                    G: g,
                    B: b,
                },
                size,
                start_x,
                dx,
                lift,
                drop,
                spin,
                delay,
                duration,
            }
        })
        .collect()
}

/// Handcrafted 7x7 four-point pixel-art golden sparkle (`✦`) that twinkles
/// around the golden frame and bursts when the crown lands on the mascot.
#[must_use]
pub fn sparkle_sprite() -> IconImage {
    const ART: &[&str] = &[
        "...G...", "...Y...", "..YCY..", "GYCWCYG", "..YCY..", "...Y...", "...G...",
    ];
    let width = ART[0].len() as u32;
    let height = ART.len() as u32;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for row in ART {
        for ch in row.bytes() {
            let px: [u8; 4] = match ch {
                b'G' => [64, 194, 245, 220],  // warm gold tips
                b'Y' => [145, 234, 255, 255], // bright gold rays
                b'C' => [205, 248, 255, 255], // champagne core
                b'W' => [248, 253, 255, 255], // sparkling white center
                _ => [0, 0, 0, 0],
            };
            bgra.extend_from_slice(&px);
        }
    }
    IconImage {
        width,
        height,
        bgra,
    }
}

/// Handcrafted 15x15 golden seal-break starburst that expands and fades when
/// the golden wax seal pops open.
#[must_use]
pub fn starburst_sprite() -> IconImage {
    const ART: &[&str] = &[
        ".......G.......",
        ".......Y.......",
        "..G....Y....G..",
        "...Y..YCY..Y...",
        "....YYCWCYY....",
        ".....YCWCY.....",
        "...YYCWWWCYY...",
        "GYYYCWWNWWCYYYG",
        "...YYCWWWCYY...",
        ".....YCWCY.....",
        "....YYCWCYY....",
        "...Y..YCY..Y...",
        "..G....Y....G..",
        ".......Y.......",
        ".......G.......",
    ];
    let width = ART[0].len() as u32;
    let height = ART.len() as u32;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for row in ART {
        for ch in row.bytes() {
            let px: [u8; 4] = match ch {
                b'G' => [54, 184, 240, 190],
                b'Y' => [128, 224, 255, 235],
                b'C' => [196, 245, 255, 250],
                b'W' => [240, 252, 255, 255],
                b'N' => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            };
            bgra.extend_from_slice(&px);
        }
    }
    IconImage {
        width,
        height,
        bgra,
    }
}

/// Synthesizes a warm celesta/glockenspiel victory fanfare once in memory as a
/// standard 22.05 kHz 16-bit mono PCM WAV, timed to match the golden envelope
/// anticipation (`0.05s`), seal break (`0.64s`), confetti burst (`1.16s`), and
/// crown landing chime (`1.92s`).
#[must_use]
pub fn fanfare_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(build_fanfare_wav)
}

/// Plays the golden completion fanfare asynchronously via Windows system audio,
/// never blocking the UI thread and respecting the system sounds volume.
pub fn play_fanfare() {
    let wav = fanfare_wav();
    // SAFETY: `fanfare_wav()` is backed by a `'static` `OnceLock<Vec<u8>>`
    // containing a complete RIFF/WAVE buffer that outlives asynchronous playback.
    let played = unsafe {
        PlaySoundW(
            PCWSTR(wav.as_ptr().cast()),
            None,
            SND_ASYNC | SND_MEMORY | SND_NODEFAULT | SND_SYSTEM,
        )
    };
    if !played.as_bool() {
        muelle_shell::log::line("no se pudo reproducir la fanfarria de la postal dorada");
    }
}

fn build_fanfare_wav() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 22_050;
    const DURATION_MS: usize = 3_000;
    let total_samples = (SAMPLE_RATE as usize * DURATION_MS) / 1000;
    let mut mix = vec![0.0f32; total_samples];

    // (start_sec, duration_sec, freq_hz, amplitude, decay_rate, bell_brightness)
    const NOTES: &[(f32, f32, f32, f32, f32, f32)] = &[
        // 1. Soft anticipation pickup as the golden envelope rises.
        (0.06, 0.34, 523.25, 0.16, 7.0, 0.10), // C5
        (0.22, 0.36, 783.99, 0.18, 6.5, 0.12), // G5
        // 2. Wax seal pops open with a crisp golden sparkle.
        (0.64, 0.36, 987.77, 0.18, 8.0, 0.22),  // B5
        (0.70, 0.38, 1318.51, 0.16, 8.5, 0.25), // E6
        // 3. Confetti burst & card reveal: triumphant warm Cmaj9 arpeggio.
        (1.16, 1.45, 261.63, 0.22, 2.4, 0.04), // C4 warm bass bloom
        (1.16, 1.30, 523.25, 0.24, 3.0, 0.14), // C5
        (1.24, 1.25, 659.25, 0.23, 3.0, 0.15), // E5
        (1.32, 1.20, 783.99, 0.24, 2.9, 0.16), // G5
        (1.40, 1.15, 987.77, 0.20, 3.2, 0.18), // B5
        (1.49, 1.15, 1174.66, 0.20, 3.0, 0.20), // D6
        // Lush golden chord at the apex.
        (1.60, 1.30, 1046.50, 0.25, 2.2, 0.16), // C6
        (1.60, 1.30, 1318.51, 0.20, 2.4, 0.18), // E6
        (1.60, 1.30, 1567.98, 0.17, 2.6, 0.20), // G6
        // 4. Playful double chime right as the crown lands on the mascot.
        (1.92, 0.55, 1567.98, 0.16, 6.2, 0.26), // G6
        (2.03, 0.78, 2093.00, 0.17, 4.6, 0.24), // C7
    ];

    let tau = std::f32::consts::TAU;
    for &(start, dur, freq, amp, decay, bright) in NOTES {
        let i0 = ((start * SAMPLE_RATE as f32) as usize).min(total_samples);
        let len = (dur * SAMPLE_RATE as f32) as usize;
        let i1 = (i0 + len).min(total_samples);
        for (idx, sample) in mix[i0..i1].iter_mut().enumerate() {
            let t = idx as f32 / SAMPLE_RATE as f32;
            // Smooth 7ms attack eliminates clicks; exponential decay feels acoustic.
            let attack = (t / 0.007).min(1.0);
            let env = attack * (-decay * t).exp();
            let overtone_env = (-decay * 2.6 * t).exp();
            let w = tau * freq * t;
            let tone = w.sin()
                + 0.20 * (2.0 * w).sin() * (-decay * 1.4 * t).exp()
                + bright * (3.0 * w).sin() * overtone_env;
            *sample += tone * amp * env;
        }
    }

    // Gentle tail fade-out on the last 120ms and soft-clipping for warm headroom.
    let fade_samples = (SAMPLE_RATE as usize * 120) / 1000;
    let data_bytes = (total_samples * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for (i, &v) in mix.iter().enumerate() {
        let tail = if i + fade_samples > total_samples {
            (total_samples - i) as f32 / fade_samples as f32
        } else {
            1.0
        };
        // Soft-clip to a pleasant, non-harsh peak level.
        let shaped = (v * 0.72).tanh() * 0.62 * tail;
        let pcm = (shaped * i16::MAX as f32).round().clamp(-32767.0, 32767.0) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixelate_scene_crops_to_exact_postcard_grid_and_stays_opaque() {
        // 16:9 wallpaper (320x180) with distinct left/center/right stripes.
        let (w, h) = (320u32, 180u32);
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for _y in 0..h {
            for x in 0..w {
                if !(40..280).contains(&x) {
                    // Outer wings outside the 4:3 center crop: bright red.
                    bgra.extend_from_slice(&[0, 0, 255, 255]);
                } else {
                    // Center 240x180 (exact 4:3): ocean blue.
                    bgra.extend_from_slice(&[200, 120, 40, 255]);
                }
            }
        }
        let source = IconImage {
            width: w,
            height: h,
            bgra,
        };
        let Some(scene) = pixelate_scene(&source) else {
            panic!("pixelate_scene returned None");
        };
        assert_eq!((scene.width, scene.height), SCENE);
        assert_eq!(scene.bgra.len(), (SCENE.0 * SCENE.1 * 4) as usize);
        assert!(scene.bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        // Top-left pixel should reflect the centered blue crop, not the cropped red wing.
        assert!(scene.bgra[0] > scene.bgra[2]);
    }

    #[test]
    fn starry_desktop_scene_and_crown_have_valid_dimensions_and_alpha() {
        let scene = starry_desktop_scene([20, 40, 80]);
        assert_eq!((scene.width, scene.height), SCENE);
        assert!(scene.bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

        let crown = crown_sprite();
        assert_eq!((crown.width, crown.height), (11, 7));
        assert!(crown.bgra.as_chunks::<4>().0.iter().any(|px| px[3] == 255));
        assert!(crown.bgra.as_chunks::<4>().0.iter().any(|px| px[3] == 0));
    }

    #[test]
    fn gild_transforms_preserve_dimensions_and_transparency() {
        let mut bgra = vec![0u8; 20 * 16 * 4];
        for y in 1..15 {
            for x in 1..19 {
                let off = (y * 20 + x) * 4;
                bgra[off..off + 4].copy_from_slice(&[200, 230, 250, 255]);
            }
        }
        let src = IconImage {
            width: 20,
            height: 16,
            bgra,
        };
        for gilded in [gild_card_frame(&src), gild_seal(&src)] {
            assert_eq!((gilded.width, gilded.height), (20, 16));
            // Transparent corners remain transparent.
            assert_eq!(gilded.bgra[3], 0);
            // Opaque interior stays opaque and warm (red >= blue).
            let center = (8 * 20 + 10) * 4;
            assert_eq!(gilded.bgra[center + 3], 255);
            assert!(gilded.bgra[center + 2] >= gilded.bgra[center]);
        }
    }

    #[test]
    fn confetti_burst_fans_across_both_sides_with_valid_timing() {
        let flakes = confetti_burst();
        assert_eq!(flakes.len(), 36);
        let left_count = flakes.iter().filter(|f| f.dx < 0.0).count();
        let right_count = flakes.iter().filter(|f| f.dx > 0.0).count();
        assert!(left_count >= 15 && right_count >= 15);
        for flake in flakes {
            assert!(flake.size.0 > 0.0 && flake.size.1 > 0.0);
            assert!(flake.start_x > 0.0 && flake.start_x < CANVAS.0);
            assert!(flake.duration >= 900);
        }
    }

    #[test]
    fn sparkles_and_fanfare_wav_are_well_formed() {
        let star = sparkle_sprite();
        assert_eq!((star.width, star.height), (7, 7));
        assert!(star.bgra.as_chunks::<4>().0.iter().any(|px| px[3] > 200));

        let burst = starburst_sprite();
        assert_eq!((burst.width, burst.height), (15, 15));
        assert!(burst.bgra.as_chunks::<4>().0.iter().any(|px| px[3] > 200));

        let wav = fanfare_wav();
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        // Verify audio actually contains non-zero waveform energy.
        let samples = &wav[44..];
        let peak = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| i16::from_le_bytes(c).unsigned_abs())
            .max()
            .unwrap_or(0);
        assert!(peak > 4_000, "fanfare peak too quiet: {peak}");
    }
}
