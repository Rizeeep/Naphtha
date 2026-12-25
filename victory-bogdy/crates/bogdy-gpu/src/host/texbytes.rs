//! V3.0 (T1): a texture's card memory from its description alone, without
//! asking the driver: for the retire hold's bound and the list fence's bytes
//! waiting (`super::resource_bytes`), reckoned on the retiring thread for
//! every object retired, so no device call.
//!
//! The rule until V3.0 counted every texel at four bytes and a third more
//! for any mip chain: the title's textures are nearly all block-compressed
//! (BC1/BC4 half a byte a texel, the others one byte), so the hold's line
//! said "1240 waiting (44527 MB)" with the whole card at 12,626 MB in use
//! (run of 19-12, R1-1). Here each level of each layer (or depth slice) is
//! counted in its format's blocks, times the samples, and the whole rounded
//! up to the 64 KiB a placed or committed texture takes at least. Formats it
//! does not know count four bytes a texel, as before.

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
};
use windows::Win32::Graphics::Dxgi::Common::*;

/// The least a placed or committed texture takes (D3D12's default resource
/// placement alignment).
const PLACEMENT: u64 = 64 << 10;

/// The block size (texels on a side) and bytes per block of `format`; four
/// bytes a texel for a format not listed.
pub(super) fn block_of(format: DXGI_FORMAT) -> (u64, u64) {
    match format {
        DXGI_FORMAT_BC1_TYPELESS
        | DXGI_FORMAT_BC1_UNORM
        | DXGI_FORMAT_BC1_UNORM_SRGB
        | DXGI_FORMAT_BC4_TYPELESS
        | DXGI_FORMAT_BC4_UNORM
        | DXGI_FORMAT_BC4_SNORM => (4, 8),
        DXGI_FORMAT_BC2_TYPELESS
        | DXGI_FORMAT_BC2_UNORM
        | DXGI_FORMAT_BC2_UNORM_SRGB
        | DXGI_FORMAT_BC3_TYPELESS
        | DXGI_FORMAT_BC3_UNORM
        | DXGI_FORMAT_BC3_UNORM_SRGB
        | DXGI_FORMAT_BC5_TYPELESS
        | DXGI_FORMAT_BC5_UNORM
        | DXGI_FORMAT_BC5_SNORM
        | DXGI_FORMAT_BC6H_TYPELESS
        | DXGI_FORMAT_BC6H_UF16
        | DXGI_FORMAT_BC6H_SF16
        | DXGI_FORMAT_BC7_TYPELESS
        | DXGI_FORMAT_BC7_UNORM
        | DXGI_FORMAT_BC7_UNORM_SRGB => (4, 16),
        DXGI_FORMAT_R32G32B32A32_TYPELESS
        | DXGI_FORMAT_R32G32B32A32_FLOAT
        | DXGI_FORMAT_R32G32B32A32_UINT
        | DXGI_FORMAT_R32G32B32A32_SINT => (1, 16),
        DXGI_FORMAT_R32G32B32_TYPELESS
        | DXGI_FORMAT_R32G32B32_FLOAT
        | DXGI_FORMAT_R32G32B32_UINT
        | DXGI_FORMAT_R32G32B32_SINT => (1, 12),
        DXGI_FORMAT_R16G16B16A16_TYPELESS
        | DXGI_FORMAT_R16G16B16A16_FLOAT
        | DXGI_FORMAT_R16G16B16A16_UNORM
        | DXGI_FORMAT_R16G16B16A16_UINT
        | DXGI_FORMAT_R16G16B16A16_SNORM
        | DXGI_FORMAT_R16G16B16A16_SINT
        | DXGI_FORMAT_R32G32_TYPELESS
        | DXGI_FORMAT_R32G32_FLOAT
        | DXGI_FORMAT_R32G32_UINT
        | DXGI_FORMAT_R32G32_SINT
        | DXGI_FORMAT_R32G8X24_TYPELESS
        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        | DXGI_FORMAT_X32_TYPELESS_G8X24_UINT => (1, 8),
        DXGI_FORMAT_R8G8_TYPELESS
        | DXGI_FORMAT_R8G8_UNORM
        | DXGI_FORMAT_R8G8_UINT
        | DXGI_FORMAT_R8G8_SNORM
        | DXGI_FORMAT_R8G8_SINT
        | DXGI_FORMAT_R16_TYPELESS
        | DXGI_FORMAT_R16_FLOAT
        | DXGI_FORMAT_D16_UNORM
        | DXGI_FORMAT_R16_UNORM
        | DXGI_FORMAT_R16_UINT
        | DXGI_FORMAT_R16_SNORM
        | DXGI_FORMAT_R16_SINT
        | DXGI_FORMAT_B5G6R5_UNORM
        | DXGI_FORMAT_B5G5R5A1_UNORM
        | DXGI_FORMAT_B4G4R4A4_UNORM => (1, 2),
        DXGI_FORMAT_R8_TYPELESS
        | DXGI_FORMAT_R8_UNORM
        | DXGI_FORMAT_R8_UINT
        | DXGI_FORMAT_R8_SNORM
        | DXGI_FORMAT_R8_SINT
        | DXGI_FORMAT_A8_UNORM => (1, 1),
        _ => (1, 4),
    }
}

/// The levels of a chain from `width` x `height` x `depth` down to 1x1x1.
fn full_chain(width: u64, height: u64, depth: u64) -> u32 {
    64 - width.max(height).max(depth).max(1).leading_zeros()
}

/// The card memory of a texture of `desc` (not reserved), estimated: each
/// level of each layer in its format's blocks (a 3D texture's depth halving
/// with its levels), times its samples, rounded up to [`PLACEMENT`].
pub(super) fn texture_bytes(desc: &D3D12_RESOURCE_DESC) -> u64 {
    let (block, per_block) = block_of(desc.Format);
    let three_d = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let (width, height) = (desc.Width.max(1), u64::from(desc.Height.max(1)));
    let (depth, layers) = if three_d {
        (u64::from(desc.DepthOrArraySize.max(1)), 1)
    } else {
        (1, u64::from(desc.DepthOrArraySize.max(1)))
    };
    // 0 levels: the whole chain (D3D12's meaning).
    let levels = match desc.MipLevels {
        0 => full_chain(width, height, depth),
        n => u32::from(n).min(full_chain(width, height, depth)),
    };
    let mut bytes = 0u64;
    for level in 0..levels {
        let w = (width >> level).max(1).div_ceil(block);
        let h = (height >> level).max(1).div_ceil(block);
        let d = (depth >> level).max(1);
        bytes = bytes.saturating_add(
            w.saturating_mul(h)
                .saturating_mul(d)
                .saturating_mul(per_block),
        );
    }
    let samples = u64::from(desc.SampleDesc.Count.max(1));
    bytes
        .saturating_mul(layers)
        .saturating_mul(samples)
        .max(1)
        .next_multiple_of(PLACEMENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
    };

    fn tex(
        width: u64,
        height: u32,
        layers: u16,
        levels: u16,
        format: DXGI_FORMAT,
    ) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width,
            Height: height,
            DepthOrArraySize: layers,
            MipLevels: levels,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        }
    }

    /// The case of #H6: a BC1 2048x2048 with its full chain is ~2.67 MB, not the 22.4 MB the
    /// rule until V3.0 said (4 bytes a texel and a third more): about eight times less.
    #[test]
    fn should_count_block_compressed_textures_by_their_blocks() {
        let bc1 = tex(2048, 2048, 1, 12, DXGI_FORMAT_BC1_UNORM);
        let level0 = 512 * 512 * 8;
        let bytes = texture_bytes(&bc1);
        assert!(
            bytes >= level0 * 4 / 3 && bytes < level0 * 4 / 3 + (128 << 10),
            "{bytes}"
        );
        let old = 2048u64 * 2048 * 4;
        assert!(
            old + old / 3 > 7 * bytes,
            "the old rule said {} for {bytes}",
            old + old / 3
        );
        // BC7: one byte a texel.
        let bc7 = tex(1024, 1024, 1, 1, DXGI_FORMAT_BC7_UNORM_SRGB);
        assert_eq!(texture_bytes(&bc7), 1 << 20);
    }

    #[test]
    fn should_round_small_textures_up_to_their_placement() {
        assert_eq!(
            texture_bytes(&tex(16, 16, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM)),
            64 << 10
        );
        assert_eq!(
            texture_bytes(&tex(4, 4, 1, 1, DXGI_FORMAT_BC1_UNORM)),
            64 << 10
        );
    }

    #[test]
    fn should_count_layers_samples_and_a_3d_chain() {
        let mut target = tex(1968, 1104, 1, 1, DXGI_FORMAT_R16G16B16A16_FLOAT);
        let one = 1968u64 * 1104 * 8;
        assert_eq!(texture_bytes(&target), one.next_multiple_of(64 << 10));
        target.SampleDesc.Count = 4;
        assert_eq!(texture_bytes(&target), (one * 4).next_multiple_of(64 << 10));
        let cube = tex(512, 512, 6, 1, DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(texture_bytes(&cube), 6 * 512 * 512 * 4);
        let volume = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            ..tex(64, 64, 64, 2, DXGI_FORMAT_R8_UNORM)
        };
        assert_eq!(
            texture_bytes(&volume),
            (64 * 64 * 64 + 32 * 32 * 32u64).next_multiple_of(64 << 10)
        );
        // 0 levels: the full chain; more levels than the chain: the chain.
        let full = tex(256, 256, 1, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(
            texture_bytes(&full),
            texture_bytes(&tex(256, 256, 1, 20, DXGI_FORMAT_R8G8B8A8_UNORM))
        );
        assert_eq!(
            texture_bytes(&full),
            (87381u64 * 4).next_multiple_of(64 << 10)
        );
    }
}
