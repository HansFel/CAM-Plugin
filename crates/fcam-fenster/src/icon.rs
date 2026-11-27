//! FCam-Fenster's icon, drawn here at any size: a rounded square from the job blue to the setup
//! teal, a light workpiece with a pocket cut into it and an amber end mill going down into the
//! pocket, its flutes striped. The window uses it in the title bar and the taskbar;
//! `fcam-fenster --icon DATEI.ico` writes it as a Windows icon for a desktop shortcut
//! (`scripts/fenster-verknuepfung.ps1`).

use std::io::Write;

/// The icon as RGBA rows, `size` × `size`, edges smoothed by 4 × 4 samples a pixel.
pub fn rgba(size: u32) -> Vec<u8> {
    const N: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for sy in 0..N {
                for sx in 0..N {
                    let u = (x as f32 + (sx as f32 + 0.5) / N as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / N as f32) / size as f32;
                    let [r, g, b, a] = sample(u, v);
                    sum[0] += r * a;
                    sum[1] += g * a;
                    sum[2] += b * a;
                    sum[3] += a;
                }
            }
            let a = sum[3] / (N * N) as f32;
            let un = |c: f32| if sum[3] > 0.0 { (c / sum[3] * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
            out.extend_from_slice(&[un(sum[0]), un(sum[1]), un(sum[2]), (a * 255.0).round() as u8]);
        }
    }
    out
}

/// The colour at (`u`, `v`) in 0..1, `v` down, as linear-ish RGBA in 0..1.
fn sample(u: f32, v: f32) -> [f32; 4] {
    let rgb = |r: u8, g: u8, b: u8| [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0];
    // The background: a rounded square, blue at the top left to teal at the bottom right.
    if !rounded(u, v, 0.02, 0.02, 0.98, 0.98, 0.18) {
        return [0.0; 4];
    }
    // The end mill: a dark shank, then the amber flutes reaching into the pocket.
    let (tool_l, tool_r) = (0.42, 0.58);
    if (0.10..0.36).contains(&v) && (tool_l - 0.02..tool_r + 0.02).contains(&u) {
        return rgb(70, 75, 85);
    }
    if (0.36..0.70).contains(&v) && (tool_l..tool_r).contains(&u) {
        // Flutes: diagonal stripes.
        let stripe = ((u - v * 0.8) * 22.0).rem_euclid(2.0) < 1.0;
        return if stripe { rgb(240, 165, 45) } else { rgb(200, 120, 25) };
    }
    // The workpiece: light, with a pocket from 0.30 to 0.70 down to 0.70.
    let in_block = (0.12..0.88).contains(&u) && (0.56..0.86).contains(&v);
    let in_pocket = (0.30..0.70).contains(&u) && v < 0.70;
    if in_block && !in_pocket {
        // A darker top edge gives it depth.
        return if v < 0.59 || (in_pocket_wall(u) && v < 0.73) { rgb(200, 210, 220) } else { rgb(240, 244, 248) };
    }
    // The toolpath: a green line along the pocket's floor.
    if (0.30..0.70).contains(&u) && (0.685..0.70).contains(&v) {
        return rgb(80, 200, 110);
    }
    let t = (u + v) / 2.0;
    let mix = |a: f32, b: f32| (a + (b - a) * t) / 255.0;
    [mix(70.0, 30.0), mix(130.0, 160.0), mix(220.0, 150.0), 1.0]
}

/// Whether `u` lies just beside the pocket's walls (their shading).
fn in_pocket_wall(u: f32) -> bool {
    (0.27..0.30).contains(&u) || (0.70..0.73).contains(&u)
}

/// Whether (`u`, `v`) lies inside the rectangle from (`l`, `t`) to (`r`, `b`) with corners of
/// radius `radius`.
fn rounded(u: f32, v: f32, l: f32, t: f32, r: f32, b: f32, radius: f32) -> bool {
    if !(l..r).contains(&u) || !(t..b).contains(&v) {
        return false;
    }
    let cx = u.clamp(l + radius, r - radius);
    let cy = v.clamp(t + radius, b - radius);
    (u - cx).powi(2) + (v - cy).powi(2) <= radius * radius
}

/// The window's icon.
pub fn window() -> eframe::egui::IconData {
    eframe::egui::IconData { rgba: rgba(64), width: 64, height: 64 }
}

/// The sizes a Windows icon file carries.
const ICO_SIZES: [u32; 5] = [16, 24, 32, 48, 256];

/// The icon as a Windows `.ico`: each size a 32-bit bitmap with its transparency mask.
pub fn ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = ICO_SIZES.iter().map(|&s| (s, bitmap(s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    out
}

/// One icon image: header, BGRA rows bottom up, then the 1-bit mask (all shown; alpha decides).
fn bitmap(size: u32) -> Vec<u8> {
    let pixels = rgba(size);
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&(2 * size as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            out.extend_from_slice(&[pixels[i + 2], pixels[i + 1], pixels[i], pixels[i + 3]]);
        }
    }
    out.extend(std::iter::repeat_n(0u8, (mask_row * size) as usize));
    out
}

/// Writes [`ico`] to `path`.
pub fn write_ico(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::File::create(path)?.write_all(&ico())
}

#[cfg(test)]
mod tests {
    use super::{ICO_SIZES, ico, rgba};

    #[test]
    fn the_icon_is_opaque_inside_and_clear_in_its_corners() {
        let px = rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "the top left corner is outside the rounded square");
        assert_eq!(px[(16 * 32 + 16) * 4 + 3], 255, "the middle is drawn");
    }

    #[test]
    fn the_ico_file_lists_each_size_at_its_offset() {
        let data = ico();
        assert_eq!(&data[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([data[4], data[5]]) as usize, ICO_SIZES.len());
        for (k, size) in ICO_SIZES.iter().enumerate() {
            let entry = &data[6 + 16 * k..6 + 16 * (k + 1)];
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let at = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            assert_eq!(u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()), *size);
            assert!(at + len <= data.len());
        }
    }
}
