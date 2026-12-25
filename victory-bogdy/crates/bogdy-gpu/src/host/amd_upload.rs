//! Device-specific choices fixed when the D3D12 device is made.
//! A missing adapter description leaves the normal copy and geometry paths intact.

/// V2.7 `BOGDY_AMD_UPLOAD_HEAP` (AMD only, runtime only): where the lists' scratch memory, the layer's upload
/// arena (constants filled at submission, made rectangles, replay tables), is made.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum ScratchPlace {
    /// Unset, `auto` or any other value: as V2.6.0, in a GPU upload heap (the card's memory the CPU maps)
    /// where the device reports `GPUUploadHeapSupported` and `BOGDY_GPU_UPLOAD` is not `0`, else upload memory.
    #[default]
    Auto,
    /// `sys`: always an upload heap (the PC's memory, read by the card over the bus), as larp's #139 chose.
    Sys,
    /// `card`: a GPU upload heap, only where the device reports support; otherwise upload memory, as `auto`.
    Card,
}

impl ScratchPlace {
    fn parse(v: Option<&str>) -> Self {
        match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("sys" | "system" | "ram") => Self::Sys,
            Some("card" | "vram") => Self::Card,
            _ => Self::Auto,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Sys => "sys",
            Self::Card => "card",
        }
    }

    /// Whether the scratch memory may be made in a GPU upload heap (that the device supports one is checked
    /// by the caller, `Host::card_mapped_buffer`).
    pub(super) fn may_use_card(self) -> bool {
        self != Self::Sys
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct UploadOptions {
    pub(super) graphics: bool,
    pub(super) whole_geometry: bool,
    pub(super) disable_gpu_upload: bool,
    pub(super) scratch: ScratchPlace,
}

impl UploadOptions {
    pub(super) fn for_adapter(vendor: u32, dedicated: u64) -> Self {
        Self::choose(vendor, dedicated, |key| std::env::var(key).ok())
    }

    fn choose(vendor: u32, dedicated: u64, read: impl Fn(&str) -> Option<String>) -> Self {
        if vendor != crate::vendor::AMD {
            return Self::default();
        }
        Self {
            graphics: read("BOGDY_COPY_ON_GRAPHICS").as_deref() == Some("1"),
            whole_geometry: dedicated >= 14 << 30
                && read("BOGDY_WHOLE_GEOMETRY").as_deref() == Some("1"),
            disable_gpu_upload: read("BOGDY_GPU_UPLOAD").as_deref() == Some("0"),
            scratch: ScratchPlace::parse(read("BOGDY_AMD_UPLOAD_HEAP").as_deref()),
        }
    }

    pub(super) fn allocator(&self) -> usize {
        if self.graphics {
            crate::allocators::DIRECT
        } else {
            crate::allocators::COPY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_options_are_amd_only_and_opt_in() {
        for vendor in [0, crate::vendor::NVIDIA, crate::vendor::INTEL] {
            assert_eq!(
                UploadOptions::choose(vendor, 24 << 30, |_| panic!()),
                UploadOptions::default()
            );
        }
        let base = UploadOptions::choose(crate::vendor::AMD, 16 << 30, |_| None);
        assert_eq!(base, UploadOptions::default());
        assert_eq!(base.allocator(), crate::allocators::COPY);
        let options = |bytes| {
            UploadOptions::choose(crate::vendor::AMD, bytes, |key| {
                Some(if key == "BOGDY_GPU_UPLOAD" { "0" } else { "1" }.into())
            })
        };
        assert!(!options((14 << 30) - 1).whole_geometry);
        assert!(options(14 << 30).whole_geometry);
        assert!(options(8 << 30).disable_gpu_upload);
        assert_eq!(options(8 << 30).allocator(), crate::allocators::DIRECT);
    }

    /// V2.7 `BOGDY_AMD_UPLOAD_HEAP`: unset and unknown values keep V2.6.0's choice; other cards never read it.
    #[test]
    fn scratch_place_is_amd_only_and_unset_keeps_the_v26_choice() {
        let place = |v: Option<&str>| {
            UploadOptions::choose(crate::vendor::AMD, 16 << 30, |key| {
                if key == "BOGDY_AMD_UPLOAD_HEAP" {
                    v.map(str::to_owned)
                } else {
                    None
                }
            })
            .scratch
        };
        assert_eq!(place(None), ScratchPlace::Auto);
        assert_eq!(place(Some("auto")), ScratchPlace::Auto);
        assert_eq!(place(Some("whatever")), ScratchPlace::Auto);
        assert_eq!(place(Some(" SYS ")), ScratchPlace::Sys);
        assert_eq!(place(Some("card")), ScratchPlace::Card);
        assert!(ScratchPlace::Auto.may_use_card() && ScratchPlace::Card.may_use_card());
        assert!(!ScratchPlace::Sys.may_use_card());
        for vendor in [0, crate::vendor::NVIDIA, crate::vendor::INTEL] {
            let other = UploadOptions::choose(vendor, 16 << 30, |_| Some("sys".into()));
            assert_eq!(other.scratch, ScratchPlace::Auto);
        }
    }
}
