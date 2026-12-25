//! Header values checked against the size of the image in memory.
//!
//! The parser checks what it reads against the file. A loader goes on to
//! use some of those values as addresses in the mapped image: it calls the
//! entry point and the TLS callbacks, writes the IAT slots and patches the
//! executable sections. [`ImageInfo::check_for_load`] says whether each of
//! them lies inside the image, with checked arithmetic throughout.
//!
//! Only what every image the Windows loader accepts satisfies is an error.
//! Anything unusual but possible (code outside an executable section, an
//! IAT that is not 8-byte aligned) is returned as a warning for the caller
//! to log.

use crate::{ImageInfo, PeError};

/// `IMAGE_SCN_MEM_EXECUTE`.
const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
/// Size of `IMAGE_TLS_DIRECTORY64`.
const TLS_DIRECTORY64_SIZE: u32 = 40;
/// Size of an IAT slot of a PE32+ image.
const IAT_SLOT_SIZE: u32 = 8;

/// The end of `[rva, rva + len)` if it lies inside an image of `limit`
/// bytes, `None` if it does not or the sum overflows.
pub fn end_within(rva: u32, len: u32, limit: u32) -> Option<u32> {
    rva.checked_add(len).filter(|&end| end <= limit)
}

impl ImageInfo {
    /// Whether the section that holds `rva` is executable; `None` if no
    /// section holds it. A section with a virtual size of 0 has the size of
    /// its raw data, as the Windows loader reads it.
    pub fn executable_at(&self, rva: u32) -> Option<bool> {
        self.sections
            .iter()
            .find(|s| {
                let size = match s.virtual_size {
                    0 => s.file_size,
                    size => size,
                };
                rva.checked_sub(s.rva).is_some_and(|delta| delta < size)
            })
            .map(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
    }

    /// Checks everything a loader uses as an address against `limit`, the
    /// size of the image in memory (`SizeOfImage`, or less if less is
    /// mapped). Returns the warnings; an error names the first value that
    /// no valid image can have.
    pub fn check_for_load(&self, limit: u32) -> Result<Vec<String>, PeError> {
        let mut warnings = Vec::new();
        let bad = |what: String| Err(PeError::Malformed(what));
        if limit == 0 {
            return bad("the image has a size of 0 in memory".into());
        }

        for s in &self.sections {
            if end_within(s.rva, s.virtual_size, limit).is_some() {
                continue;
            }
            let what = format!(
                "section {:?} ({:#x} + {:#x} bytes) runs outside the image ({limit:#x} bytes)",
                s.name.trim_end_matches('\0'),
                s.rva,
                s.virtual_size
            );
            // Code sections are patched in place; the others are not
            // touched through this table.
            if s.characteristics & SCN_MEM_EXECUTE != 0 {
                return bad(what);
            }
            warnings.push(what);
        }

        if self.entry_rva != 0 {
            if self.entry_rva >= limit {
                return bad(format!(
                    "the entry point {:#x} is outside the image ({limit:#x} bytes)",
                    self.entry_rva
                ));
            }
            if self.executable_at(self.entry_rva) != Some(true) {
                warnings.push(format!(
                    "the entry point {:#x} is not in an executable section",
                    self.entry_rva
                ));
            }
        }

        if let Some(tls) = &self.tls {
            if end_within(tls.directory_rva, TLS_DIRECTORY64_SIZE, limit).is_none() {
                return bad(format!(
                    "the TLS directory at {:#x} runs outside the image ({limit:#x} bytes)",
                    tls.directory_rva
                ));
            }
            for (i, &rva) in tls.callback_rvas.iter().enumerate() {
                if rva >= limit {
                    return bad(format!(
                        "TLS callback {i} at {rva:#x} is outside the image ({limit:#x} bytes)"
                    ));
                }
                if self.executable_at(rva) != Some(true) {
                    warnings.push(format!(
                        "TLS callback {i} at {rva:#x} is not in an executable section"
                    ));
                }
            }
        }

        for module in self.imports.iter().chain(&self.delay_imports) {
            let mut unaligned = 0usize;
            for entry in &module.entries {
                let rva = entry.iat_slot_rva;
                if end_within(rva, IAT_SLOT_SIZE, limit).is_none() {
                    return bad(format!(
                        "the IAT slot of {}!{} at {rva:#x} runs outside the image ({limit:#x} bytes)",
                        module.dll, entry.symbol
                    ));
                }
                if rva % IAT_SLOT_SIZE != 0 {
                    unaligned += 1;
                }
            }
            if unaligned != 0 {
                warnings.push(format!(
                    "{unaligned} IAT slots of {} are not 8-byte aligned",
                    module.dll
                ));
            }
        }
        Ok(warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImportEntry, ImportModule, ImportSymbol, SectionInfo, TlsInfo};

    const SIZE: u32 = 0x5000;
    const CODE: u32 = 0x6000_0020;
    const DATA: u32 = 0xC000_0040;

    fn section(name: &str, rva: u32, virtual_size: u32, characteristics: u32) -> SectionInfo {
        SectionInfo {
            name: name.into(),
            rva,
            virtual_size,
            file_offset: 0x400,
            file_size: virtual_size,
            characteristics,
        }
    }

    /// `.text` at 0x1000..0x3000 and `.data` at 0x3000..0x5000, the image
    /// ending with the last section.
    fn image() -> ImageInfo {
        ImageInfo {
            machine: crate::MACHINE_AMD64,
            characteristics: 0x22,
            timestamp: 0,
            subsystem: 2,
            dll_characteristics: 0,
            image_base: 0x1_4000_0000,
            size_of_image: SIZE,
            entry_rva: 0x1000,
            stack_reserve: 1 << 20,
            stack_commit: 0x1000,
            sections: vec![
                section(".text", 0x1000, 0x2000, CODE),
                section(".data", 0x3000, 0x2000, DATA),
            ],
            imports: Vec::new(),
            delay_imports: Vec::new(),
            exports: Vec::new(),
            tls: None,
            has_relocations: true,
            has_exception_table: true,
            has_load_config: false,
            codeview: None,
        }
    }

    fn tls(directory_rva: u32, callbacks: &[u32]) -> Option<TlsInfo> {
        Some(TlsInfo {
            directory_rva,
            callbacks_va: 0x1_4000_3100,
            callback_rvas: callbacks.to_vec(),
        })
    }

    fn import(slots: &[u32]) -> Vec<ImportModule> {
        vec![ImportModule {
            dll: "host.dll".into(),
            entries: slots
                .iter()
                .map(|&iat_slot_rva| ImportEntry {
                    symbol: ImportSymbol::Ordinal(1),
                    iat_slot_rva,
                })
                .collect(),
        }]
    }

    fn error(info: &ImageInfo, limit: u32) -> String {
        info.check_for_load(limit).unwrap_err().to_string()
    }

    #[test]
    fn should_tell_the_end_of_a_span_only_when_it_fits() {
        assert_eq!(end_within(0x1000, 0x1000, 0x2000), Some(0x2000));
        assert_eq!(end_within(0x1000, 0x1001, 0x2000), None);
        assert_eq!(end_within(0x2000, 0, 0x2000), Some(0x2000));
        assert_eq!(end_within(0xFFFF_FFF8, 8, u32::MAX), None);
        assert_eq!(end_within(0xFFFF_FFF8, 7, u32::MAX), Some(u32::MAX));
        assert_eq!(end_within(u32::MAX, u32::MAX, u32::MAX), None);
    }

    #[test]
    fn should_accept_a_well_formed_image_without_warnings() {
        let mut info = image();
        info.tls = tls(0x3000, &[0x1010, 0x2FFF]);
        info.imports = import(&[0x3100, 0x3108]);
        // The last slot and the last byte of code are exactly at the limit.
        info.delay_imports = import(&[SIZE - 8]);
        assert_eq!(info.check_for_load(SIZE).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn should_accept_an_image_without_an_entry_point() {
        let mut info = image();
        info.entry_rva = 0;
        assert!(info.check_for_load(SIZE).unwrap().is_empty());
    }

    #[test]
    fn should_reject_a_size_of_zero() {
        assert!(error(&image(), 0).contains("size of 0"));
    }

    #[test]
    fn should_reject_an_entry_point_outside_the_image() {
        let mut info = image();
        info.entry_rva = SIZE;
        assert!(error(&info, SIZE).contains("entry point 0x5000 is outside the image"));
        info.entry_rva = u32::MAX;
        assert!(error(&info, SIZE).contains("entry point"));
        // One byte inside is in range (and in `.data`: only a warning).
        info.entry_rva = SIZE - 1;
        let warnings = info.check_for_load(SIZE).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("not in an executable section"));
    }

    #[test]
    fn should_reject_what_is_inside_size_of_image_but_not_mapped() {
        let mut info = image();
        info.entry_rva = 0x2800;
        info.sections.truncate(1);
        assert!(info.check_for_load(SIZE).is_ok());
        // Less mapped than the header says: the entry point is past it.
        assert!(error(&info, 0x2800).contains("runs outside the image"));
        info.sections[0].virtual_size = 0x1800;
        assert!(error(&info, 0x2800).contains("entry point 0x2800 is outside"));
    }

    #[test]
    fn should_reject_a_tls_callback_outside_the_image() {
        let mut info = image();
        info.tls = tls(0x3000, &[0x1010, SIZE]);
        assert!(error(&info, SIZE).contains("TLS callback 1 at 0x5000 is outside the image"));
        info.tls = tls(0x3000, &[0x1010, 0x3010]);
        let warnings = info.check_for_load(SIZE).unwrap();
        assert_eq!(
            warnings,
            ["TLS callback 1 at 0x3010 is not in an executable section"]
        );
    }

    #[test]
    fn should_reject_a_tls_directory_that_runs_outside_the_image() {
        let mut info = image();
        info.tls = tls(SIZE - 40, &[]);
        assert!(info.check_for_load(SIZE).is_ok());
        info.tls = tls(SIZE - 39, &[]);
        assert!(error(&info, SIZE).contains("TLS directory"));
        info.tls = tls(0xFFFF_FFF0, &[]);
        assert!(error(&info, u32::MAX).contains("TLS directory"));
    }

    #[test]
    fn should_reject_an_iat_slot_outside_the_image_and_warn_of_an_unaligned_one() {
        let mut info = image();
        info.imports = import(&[SIZE - 7]);
        assert!(error(&info, SIZE).contains("IAT slot of host.dll!#1 at 0x4ff9"));
        info.imports = import(&[0xFFFF_FFFC]);
        assert!(error(&info, u32::MAX).contains("IAT slot"));
        info.imports = import(&[0x3100, 0x3104, 0x310C]);
        let warnings = info.check_for_load(SIZE).unwrap();
        assert_eq!(warnings, ["2 IAT slots of host.dll are not 8-byte aligned"]);
    }

    #[test]
    fn should_reject_a_code_section_outside_the_image_and_warn_of_a_data_one() {
        let mut info = image();
        info.sections[1].virtual_size = 0x2001;
        let warnings = info.check_for_load(SIZE).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("section \".data\""));
        info.sections[0].virtual_size = 0xFFFF_F001;
        assert!(error(&info, SIZE).contains("section \".text\""));
        info.sections[0].virtual_size = 0x4001;
        assert!(error(&info, SIZE).contains("section \".text\""));
    }

    #[test]
    fn should_read_a_section_without_a_virtual_size_by_its_raw_size() {
        let mut info = image();
        info.sections[0].virtual_size = 0;
        info.sections[0].file_size = 0x200;
        assert_eq!(info.executable_at(0x11FF), Some(true));
        assert_eq!(info.executable_at(0x1200), None);
        assert_eq!(info.executable_at(0x3000), Some(false));
        assert_eq!(info.executable_at(0), None);
    }
}
