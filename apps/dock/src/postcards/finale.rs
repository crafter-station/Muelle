//! The completion reward when every everyday postcard (`COMMON` + `RARE`) has
//! been collected: a golden secret postcard showing a 112x84 pixel-art snapshot
//! of the user's own desktop wallpaper, a pixel-art golden crown for the
//! mascot, gilded envelope/card/seal transforms, and deterministic pixel-art
//! confetti trajectories driven purely by the GPU compositor.

use muelle_shell::icons::IconImage;
use windows::UI::Color;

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

/// 24 deterministic pixel-art confetti flakes fanning upward and outward from
/// the golden envelope mouth (`CANVAS.0 / 2.0`).
#[must_use]
pub fn confetti_burst() -> Vec<ConfettiFlake> {
    const PALETTE: [(u8, u8, u8); 6] = [
        (255, 214, 70),  // bright gold
        (255, 244, 178), // champagne sparkle
        (255, 118, 118), // festive coral
        (114, 214, 255), // sky blue
        (124, 232, 166), // mint green
        (244, 146, 214), // rose pink
    ];
    let center = CANVAS.0 / 2.0;
    (0..24u32)
        .map(|i| {
            let (r, g, b) = PALETTE[(i as usize) % PALETTE.len()];
            // Spread symmetrically across left and right wings.
            let t = (i as f32 + 0.5) / 24.0;
            let fan = t * 2.0 - 1.0; // -0.96 .. +0.96
            let jitter = (((i.wrapping_mul(37) + 11) % 13) as f32 / 12.0) - 0.5;
            let start_x = (center + fan * 18.0).clamp(16.0, CANVAS.0 - 16.0);
            let dx = fan * 48.0 + jitter * 12.0;
            let lift = 46.0 + ((i.wrapping_mul(29) + 5) % 44) as f32;
            let drop = 26.0 + ((i.wrapping_mul(19) + 7) % 38) as f32;
            let size = match i % 3 {
                0 => (3.0, 2.0),
                1 => (2.0, 2.0),
                _ => (2.0, 3.0),
            };
            let spin_dir = if i.is_multiple_of(2) { 1.0 } else { -1.0 };
            let spin = spin_dir * (240.0 + ((i * 53) % 240) as f32);
            let delay = u64::from((i * 17) % 140);
            let duration = 980 + u64::from((i * 41) % 360);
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
                if x < 40 || x >= 280 {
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
        assert_eq!(flakes.len(), 24);
        let left_count = flakes.iter().filter(|f| f.dx < 0.0).count();
        let right_count = flakes.iter().filter(|f| f.dx > 0.0).count();
        assert!(left_count >= 10 && right_count >= 10);
        for flake in flakes {
            assert!(flake.size.0 > 0.0 && flake.size.1 > 0.0);
            assert!(flake.start_x > 0.0 && flake.start_x < CANVAS.0);
            assert!(flake.duration >= 900);
        }
    }
}
