//! The start picture's two sprites (`scripts/art/splash_brand.py`): PNG files
//! in the program, read once when the picture is drawn and let go with it.

use super::super::Picture;

/// Straight RGBA.
pub(super) struct Art {
    pub(super) width: usize,
    pub(super) height: usize,
    rgba: Vec<u8>,
}

pub(super) fn emblem() -> Option<Art> {
    png(include_bytes!("../../../assets/splash-emblem.png"))
}

pub(super) fn wordmark() -> Option<Art> {
    png(include_bytes!("../../../assets/splash-wordmark.png"))
}

/// An eight-bit RGBA PNG without interlacing, the kind our scripts write;
/// `None` for any other.
fn png(file: &[u8]) -> Option<Art> {
    let mut at = file.strip_prefix(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])?;
    let (mut size, mut packed) = (None, Vec::new());
    loop {
        let length = u32::from_be_bytes(at.get(..4)?.try_into().ok()?) as usize;
        let body = at.get(8..8 + length)?;
        match &at[4..8] {
            b"IHDR" => {
                let side = |n: usize| Some(u32::from_be_bytes(body.get(n..n + 4)?.try_into().ok()?) as usize);
                (body.get(8..13)? == [8, 6, 0, 0, 0]).then_some(())?;
                size = Some((side(0)?, side(4)?));
            }
            b"IDAT" => packed.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at = at.get(12 + length..)?;
    }
    let (width, height) = size.filter(|&(w, h)| (1..=8192).contains(&w) && (1..=8192).contains(&h))?;
    let row = width * 4;
    let mut raw = vec![0; (row + 1) * height];
    let (out, code) = zlib_rs::decompress_slice(&mut raw, &packed, zlib_rs::InflateConfig::default());
    (code == zlib_rs::ReturnCode::Ok && out.len() == (row + 1) * height).then_some(())?;
    let mut rgba = vec![0u8; row * height];
    for y in 0..height {
        let (filter, line) = (raw[y * (row + 1)], &raw[y * (row + 1) + 1..(y + 1) * (row + 1)]);
        let (above, rest) = rgba.split_at_mut(y * row);
        let above = above.len().checked_sub(row).map(|from| &above[from..]);
        let now = &mut rest[..row];
        for x in 0..row {
            let a = if x >= 4 { now[x - 4] } else { 0 };
            let b = above.map_or(0, |r| r[x]);
            let c = if x >= 4 { above.map_or(0, |r| r[x - 4]) } else { 0 };
            now[x] = line[x].wrapping_add(match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                _ => return None,
            });
        }
    }
    Some(Art { width, height, rgba })
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i32::from(a) + i32::from(b) - i32::from(c);
    let off = |v: u8| (p - i32::from(v)).abs();
    if off(a) <= off(b) && off(a) <= off(c) {
        a
    } else if off(b) <= off(c) {
        b
    } else {
        c
    }
}

/// The source pixels one pixel of the drawn picture covers, and how much of
/// each, along one side.
fn covers(pixel: f32, step: f32, size: usize) -> impl Iterator<Item = (usize, f32)> + Clone {
    // Enlarged, a pixel still mixes its two nearest.
    let wide = step.max(1.0);
    let from = (pixel + 0.5) * step - wide / 2.0;
    let to = from + wide;
    (from.floor() as i64..to.ceil() as i64).filter_map(move |s| {
        let part = to.min(s as f32 + 1.0) - from.max(s as f32);
        (part > 0.0 && (0..size as i64).contains(&s)).then_some((s as usize, part / wide))
    })
}

impl Art {
    /// Lays the art over `picture` with its corner at (`x`, `y`), rounded to
    /// a pixel, `w` x `h` large. The faint light around the emblem is spread
    /// by a pixel's noise under one step of eight bits, so it shows no rings.
    pub(super) fn lay(&self, picture: &mut Picture, x: f32, y: f32, w: f32, h: f32) {
        let (left, top) = (x.round() as i64, y.round() as i64);
        let (dw, dh) = (w.round().max(1.0) as i64, h.round().max(1.0) as i64);
        let (step_x, step_y) = (self.width as f32 / dw as f32, self.height as f32 / dh as f32);
        for dy in 0..dh {
            let py = top + dy;
            if !(0..i64::from(picture.height)).contains(&py) {
                continue;
            }
            let rows = covers(dy as f32, step_y, self.height);
            for dx in 0..dw {
                let px = left + dx;
                if !(0..i64::from(picture.width)).contains(&px) {
                    continue;
                }
                let (mut sum, mut cover) = ([0.0f32; 3], 0.0f32);
                for (sy, tall) in rows.clone() {
                    for (sx, wide) in covers(dx as f32, step_x, self.width) {
                        let p = &self.rgba[(sy * self.width + sx) * 4..][..4];
                        let a = f32::from(p[3]) / 255.0 * tall * wide;
                        for (s, &c) in sum.iter_mut().zip(p) {
                            *s += f32::from(c) * a;
                        }
                        cover += a;
                    }
                }
                if cover <= 0.0 {
                    continue;
                }
                let at = (py * i64::from(picture.width) + px) as usize;
                let under = picture.pixels[at];
                // Only where the art is see-through: its metal stays clean.
                let grain = if cover < 0.6 { noise(px as u32, py as u32) - 0.5 } else { 0.0 };
                picture.pixels[at] = std::array::from_fn(|c| {
                    (sum[c] + f32::from(under[c]) * (1.0 - cover) + grain).round().clamp(0.0, 255.0) as u8
                });
            }
        }
    }
}

/// 0 to 1, evenly spread over neighbouring pixels (interleaved gradient noise).
fn noise(x: u32, y: u32) -> f32 {
    (52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract()).fract()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sprites_can_be_read_and_other_files_are_refused() {
        let (emblem, name) = (emblem().unwrap(), wordmark().unwrap());
        assert_eq!((emblem.width, emblem.height), (1914, 1190));
        assert!(name.height >= 124, "never enlarged at 4K");
        for art in [&emblem, &name] {
            assert_eq!(art.rgba[3], 0, "the corner is clear");
            assert!(art.rgba.chunks_exact(4).filter(|p| p[3] == 255).count() > art.width * art.height / 10);
        }
        let file = include_bytes!("../../../assets/splash-wordmark.png");
        assert!(png(b"").is_none() && png(&file[..9]).is_none() && png(&file[..file.len() / 2]).is_none());
        let mut broken = file.to_vec();
        broken[200] ^= 0xFF;
        // Damaged: refused, or read as something of the right size; no panic.
        assert!(png(&broken).is_none_or(|a| a.rgba.len() == a.width * a.height * 4));
    }
}
