//! Immediate samplers: the console's four sampler words (the GPU's public
//! `SQ_IMG_SAMP_WORD0-3` layout) as a D3D12 static sampler.
//!
//! Word 0: address modes x, y, z (bits 0-8, 3 each), log2 of the maximum
//! anisotropy (9-11), comparison function (12-14), reduction (29-30: 0
//! filtering, 1 minimum, 2 maximum). Word 1: minimum and maximum LOD
//! (0-11, 12-23, unsigned 4.8). Word 2: LOD bias (0-13, signed 5.8),
//! magnification and minification filters (20-21, 22-23: point, linear,
//! anisotropic point, anisotropic linear), mip filter (26-27: none, point,
//! linear). Word 3: border colour (30-31: transparent black, opaque black,
//! opaque white, custom).
//!
//! Comparison is the sampling instruction's, not the sampler's: the console
//! encodes a comparison function in every sampler (D3D's default, less or
//! equal, when unused).

/// A static sampler in D3D12 terms; the integers are the `D3D12_FILTER`,
/// `D3D12_TEXTURE_ADDRESS_MODE`, `D3D12_COMPARISON_FUNC` and
/// `D3D12_STATIC_BORDER_COLOR` values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticSampler {
    pub filter: u32,
    /// U, V, W.
    pub address: [u32; 3],
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub border: u32,
    pub min_lod: f32,
    pub max_lod: f32,
}

// The floats come from fixed-point fields: never NaN.
impl Eq for StaticSampler {}

impl StaticSampler {
    /// Decodes the four sampler words.
    pub fn from_words(w: [u32; 4]) -> Self {
        let bits = |word: u32, at: u32, n: u32| word >> at & ((1 << n) - 1);
        // wrap, mirror, clamp, mirror once; the half-border modes have no
        // D3D form and become their nearest.
        let address = |m: u32| [1, 2, 3, 5, 3, 5, 4, 5][m as usize];
        let (mag, min, mip) = (bits(w[2], 20, 2), bits(w[2], 22, 2), bits(w[2], 26, 2));
        let reduction = match bits(w[0], 29, 2) {
            1 => 2,
            2 => 3,
            _ => 0,
        };
        let filter = if mag >= 2 || min >= 2 {
            0x55 | reduction << 7
        } else {
            (min & 1) << 4 | (mag & 1) << 2 | u32::from(mip == 2) | reduction << 7
        };
        let lod = |v: u32| v as f32 / 256.0;
        // Without a mip filter the base level is sampled (GCN/RDNA ignores
        // MIN_LOD when MIP_FILTER=NONE).
        let (min_lod, max_lod) = if mip == 0 {
            (0.0, 0.0)
        } else {
            (lod(bits(w[1], 0, 12)), lod(bits(w[1], 12, 12)))
        };
        StaticSampler {
            filter,
            address: [0, 3, 6].map(|at| address(bits(w[0], at, 3))),
            mip_lod_bias: ((bits(w[2], 0, 14) << 18) as i32 >> 18) as f32 / 256.0,
            max_anisotropy: 1 << bits(w[0], 9, 3).min(4),
            comparison: bits(w[0], 12, 3) + 1,
            // shortcut: a custom border colour (type 3, a table entry) becomes
            // transparent black; upgrade when a title uses one.
            border: bits(w[3], 30, 2) % 3,
            min_lod,
            max_lod,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Word 2 with the given magnification, minification and mip filters.
    fn filters(mag: u32, min: u32, mip: u32) -> u32 {
        mag << 20 | min << 22 | mip << 26
    }

    fn sampler(w0: u32, w1: u32, w2: u32, w3: u32) -> StaticSampler {
        StaticSampler::from_words([w0, w1, w2, w3])
    }

    #[test]
    fn filters_map_to_d3d12_filters() {
        // Point everywhere, no mip filter.
        assert_eq!(sampler(0, 0, filters(0, 0, 0), 0).filter, 0x00);
        // Linear magnification only, point mip.
        assert_eq!(sampler(0, 0, filters(1, 0, 1), 0).filter, 0x04);
        // Linear minification only, no mip filter.
        assert_eq!(sampler(0, 0, filters(0, 1, 0), 0).filter, 0x10);
        // Trilinear.
        assert_eq!(sampler(0, 0, filters(1, 1, 2), 0).filter, 0x15);
        // Either filter anisotropic makes the whole sampler anisotropic.
        assert_eq!(sampler(0, 0, filters(2, 0, 0), 0).filter, 0x55);
        assert_eq!(sampler(0, 0, filters(0, 3, 1), 0).filter, 0x55);
    }

    #[test]
    fn reduction_sets_the_filter_reduction_type() {
        let trilinear = filters(1, 1, 2);
        assert_eq!(sampler(1 << 29, 0, trilinear, 0).filter, 0x115);
        assert_eq!(sampler(2 << 29, 0, trilinear, 0).filter, 0x195);
        assert_eq!(sampler(3 << 29, 0, trilinear, 0).filter, 0x15);
        assert_eq!(sampler(1 << 29, 0, filters(2, 2, 2), 0).filter, 0x155);
        assert_eq!(sampler(2 << 29, 0, filters(2, 2, 2), 0).filter, 0x1d5);
    }

    #[test]
    fn anisotropy_is_two_to_the_field_capped_at_sixteen() {
        let aniso = |log2: u32| sampler(log2 << 9, 0, 0, 0).max_anisotropy;
        assert_eq!(aniso(0), 1);
        assert_eq!(aniso(1), 2);
        assert_eq!(aniso(3), 8);
        assert_eq!(aniso(4), 16);
        assert_eq!(aniso(5), 16);
        assert_eq!(aniso(7), 16);
    }

    #[test]
    fn address_modes_map_with_half_border_to_nearest() {
        // wrap, mirror, clamp, mirror once, clamp half border, mirror once
        // half border, border, mirror once border.
        let expected = [1, 2, 3, 5, 3, 5, 4, 5];
        for (m, want) in expected.into_iter().enumerate() {
            let m = m as u32;
            let s = sampler(m | m << 3 | m << 6, 0, 0, 0);
            assert_eq!(s.address, [want; 3], "mode {m}");
        }
        // Each axis reads its own field.
        assert_eq!(sampler(1 | 2 << 3 | 6 << 6, 0, 0, 0).address, [2, 3, 4]);
    }

    #[test]
    fn comparison_is_the_field_plus_one() {
        for f in 0..8 {
            assert_eq!(sampler(f << 12, 0, 0, 0).comparison, f + 1);
        }
    }

    #[test]
    fn lod_range_only_with_a_mip_filter() {
        // Minimum 1.0, maximum 12.5 (unsigned 4.8).
        let w1 = 0x100 | 0xc80 << 12;
        let none = sampler(0, w1, filters(1, 1, 0), 0);
        assert_eq!((none.min_lod, none.max_lod), (0.0, 0.0));
        for mip in [1, 2] {
            let s = sampler(0, w1, filters(1, 1, mip), 0);
            assert_eq!((s.min_lod, s.max_lod), (1.0, 12.5), "mip filter {mip}");
        }
        let full = sampler(0, 0xfff | 0xfff << 12, filters(0, 0, 1), 0);
        let top = 4095.0 / 256.0;
        assert_eq!((full.min_lod, full.max_lod), (top, top));
    }

    #[test]
    fn lod_bias_is_sign_extended_from_fourteen_bits() {
        // The filter bits above the field do not leak into it.
        let w2 = |bias: u32| bias | filters(3, 3, 3);
        assert_eq!(sampler(0, 0, w2(0), 0).mip_lod_bias, 0.0);
        assert_eq!(sampler(0, 0, w2(0x080), 0).mip_lod_bias, 0.5);
        assert_eq!(sampler(0, 0, w2(0x1fff), 0).mip_lod_bias, 8191.0 / 256.0);
        assert_eq!(sampler(0, 0, w2(0x2000), 0).mip_lod_bias, -32.0);
        assert_eq!(sampler(0, 0, w2(0x3f00), 0).mip_lod_bias, -1.0);
        assert_eq!(sampler(0, 0, w2(0x3fff), 0).mip_lod_bias, -1.0 / 256.0);
    }

    #[test]
    fn border_types_map_with_custom_as_transparent_black() {
        let border = |t: u32| sampler(0, 0, 0, t << 30).border;
        assert_eq!(border(0), 0);
        assert_eq!(border(1), 1);
        assert_eq!(border(2), 2);
        // Custom (a table entry) is not supported yet: 3 % 3.
        assert_eq!(border(3), 0);
        // The rest of word 3 is ignored.
        assert_eq!(sampler(0, 0, 0, 2 << 30 | 0x3fff_ffff).border, 2);
    }
}
