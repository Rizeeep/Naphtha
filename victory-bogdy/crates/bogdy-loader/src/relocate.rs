//! Static data of the title's moved out of its image, with room behind it.
//!
//! A table the title's code indexes has the size its build gave it, and its
//! neighbours in `.data` begin where it ends. To give it more elements it
//! is moved: a block of ours near the image takes its bytes, zeroes follow
//! them, and every instruction that addresses the table is aimed at the
//! block. The elements the title knows keep their places relative to each
//! other, so code that names one of them by its own address (an unrolled
//! loop over all of them) is as right as it was.
//!
//! What addresses a table is found in the code itself, not listed by the
//! caller: x86-64 code reaches static data through a RIP-relative operand,
//! so every 32-bit field of the code that, read as such a displacement,
//! lands in a moved range is a candidate, and the instruction around it
//! (decoded from the start of its function, which the image's function
//! table gives) says whether it is one. The caller says how many
//! references each range has in the build it was written for; with another
//! count nothing is moved. The same holds if anything else could reach a
//! range: an absolute pointer the image's relocations name, or an operand
//! that carries the range's offset from the image base as a displacement.
//!
//! What this cannot see is a range reached from an address outside it (a
//! member of a larger object, addressed from the object's start), and
//! pointers the title computes at run time and keeps: the caller answers
//! for those ([`Moved::extra`] takes the first kind, site by site).

use std::ops::Range;

use iced_x86::{Decoder, DecoderOptions, Instruction, OpKind, Register};
#[cfg(windows)]
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// A range of the image's data to move.
#[derive(Debug, Clone, Copy)]
pub struct Moved {
    /// Where it is in the image, and its length there.
    pub rva: u32,
    pub len: u32,
    /// The bytes it gets in the block of ours, `len` or more: the rest is
    /// zeroes behind it.
    pub room: u32,
    /// How many instructions of the build address it.
    pub sites: u32,
    /// Instructions that reach it from an address outside it: the offset in
    /// the image of each one's RIP-relative operand's instruction. Each
    /// must use the address it forms for this range and nothing else.
    pub extra: &'static [u32],
    /// Displacements that reach it from a register holding an address
    /// outside it (`[object + index * n + disp]`, the object staying where
    /// it is): the offset in the image of each 32-bit field, and its value.
    pub fields: &'static [(u32, i32)],
}

#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    #[error("the image's headers cannot be read")]
    Headers,
    #[error("the image's headers are not those of a valid image: {0}")]
    Image(String),
    #[error("range {0} (title+{1:#x}) has {2} references in this image, not {3}")]
    Sites(usize, u32, u32, u32),
    #[error("an absolute pointer at title+{0:#x} points into range {1}")]
    Pointer(u32, usize),
    #[error("the operand at title+{0:#x} may address range {1} from the image base")]
    ImageRelative(u32, usize),
    #[error("the instruction at title+{0:#x} named for range {1} has no RIP-relative operand")]
    Extra(u32, usize),
    #[error("no room near the image for {0:#x} bytes")]
    NoRoom(usize),
    #[error("the block of ours is out of reach of the reference at title+{0:#x}")]
    Reach(u32),
    #[error("the code at title+{0:#x} cannot be made writable")]
    Protect(u32),
}

/// What the image's headers say that the search needs.
struct Layout {
    /// Executable sections, as offsets in the image.
    code: Vec<Range<u32>>,
    /// The function table: (begin, end), sorted.
    functions: Vec<(u32, u32)>,
    /// Offsets in the image of its absolute 64-bit pointers.
    pointers: Vec<u32>,
    /// The size of the image in memory: nothing above lies past it
    /// (`u32::MAX` when the headers were read unchecked).
    size: u32,
}

/// The mapped image, read only where it is known to reach.
struct Mapped {
    base: usize,
    limit: usize,
}

impl Mapped {
    fn read<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        let end = at.checked_add(N)?;
        // SAFETY: `[base, base + limit)` is mapped, by the contract of
        // `layout_checked`, and the bytes read lie inside it.
        (end <= self.limit).then(|| unsafe { ((self.base + at) as *const [u8; N]).read_unaligned() })
    }
    fn u16(&self, at: usize) -> Option<u16> {
        self.read(at).map(u16::from_le_bytes)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        self.read(at).map(u32::from_le_bytes)
    }
}

/// # Safety
/// `base` is a mapped PE32+ image.
unsafe fn layout(base: usize) -> Result<Layout, MoveError> {
    if crate::strict::enabled() {
        // SAFETY: by contract, with the mapping's length as the system gives it.
        unsafe { layout_checked(base, crate::strict::mapped_len(base)) }
    } else {
        // SAFETY: by contract.
        unsafe { layout_unchecked(base) }.ok_or(MoveError::Headers)
    }
}

/// [`layout`] with every offset and size the headers give checked against
/// the image's size in memory, in checked arithmetic. A directory or a code
/// section outside the image is an error (the Windows loader maps no such
/// image); a single function or relocation entry outside it is left out,
/// with a warning.
///
/// # Safety
/// `base` is a mapped PE32+ image, and `mapped` bytes from it on are
/// readable (`None`: as many as its `SizeOfImage` says).
unsafe fn layout_checked(base: usize, mapped: Option<usize>) -> Result<Layout, MoveError> {
    let bad = |what: String| MoveError::Image(what);
    // The headers, before the image's own size is known: inside the mapping.
    let head = Mapped { base, limit: mapped.unwrap_or(usize::MAX - base) };
    if head.u16(0) != Some(0x5A4D) {
        return Err(MoveError::Headers);
    }
    let pe = head.u32(0x3C).ok_or(MoveError::Headers)? as usize;
    let optional = pe.checked_add(24).ok_or(MoveError::Headers)?;
    if head.u32(pe) != Some(0x4550) || head.u16(optional) != Some(0x20B) {
        return Err(MoveError::Headers);
    }
    let size_of_image = optional.checked_add(56).and_then(|at| head.u32(at)).ok_or(MoveError::Headers)?;
    if size_of_image == 0 {
        return Err(bad("SizeOfImage is 0".into()));
    }
    let limit = match mapped {
        Some(mapped) if (mapped as u64) < u64::from(size_of_image) => {
            tracing::warn!("title data: SizeOfImage is {size_of_image:#x} but only {mapped:#x} bytes are mapped");
            mapped
        }
        _ => size_of_image as usize,
    };
    let size = limit as u32;
    let image = Mapped { base, limit };
    let header = |at: Option<usize>| at.and_then(|at| image.u32(at)).ok_or(MoveError::Headers);
    let within = |rva: u32, len: u32| bogdy_pe::bounds::end_within(rva, len, size);

    let sections = pe.checked_add(6).and_then(|at| image.u16(at)).ok_or(MoveError::Headers)? as usize;
    let first = pe
        .checked_add(20)
        .and_then(|at| image.u16(at))
        .and_then(|optional_size| optional.checked_add(optional_size as usize))
        .ok_or(MoveError::Headers)?;
    let mut code = Vec::new();
    for s in 0..sections {
        let at = s.checked_mul(40).and_then(|offset| first.checked_add(offset));
        let field = |offset: usize| header(at.and_then(|at| at.checked_add(offset)));
        if field(36).map_err(|_| bad(format!("section header {s} of {sections} is outside the image")))? & 0x2000_0000 == 0 {
            continue;
        }
        let (start, len) = (field(12)?, field(8)?);
        let end = within(start, len)
            .ok_or_else(|| bad(format!("code section {s} ({start:#x} + {len:#x} bytes) runs outside the image ({size:#x} bytes)")))?;
        code.push(start..end);
    }

    // A directory past `NumberOfRvaAndSizes` is not there.
    let directories = header(optional.checked_add(108))? as usize;
    let directory = |i: usize| -> Result<(u32, u32), MoveError> {
        if i >= directories {
            return Ok((0, 0));
        }
        let at = optional.checked_add(112 + 8 * i);
        Ok((header(at)?, header(at.and_then(|at| at.checked_add(4)))?))
    };
    let mut skipped = 0usize;

    let (table, table_size) = directory(3)?;
    let mut functions: Vec<(u32, u32)> = Vec::new();
    if table_size != 0 {
        within(table, table_size)
            .ok_or_else(|| bad(format!("the function table ({table:#x} + {table_size:#x} bytes) runs outside the image ({size:#x} bytes)")))?;
        functions.reserve(table_size as usize / 12);
        for i in 0..table_size as usize / 12 {
            // Inside the directory, which is inside the image.
            let at = table as usize + 12 * i;
            let (begin, end) = (header(Some(at))?, header(Some(at + 4))?);
            if begin >= end {
                continue;
            }
            if end > size {
                skipped += 1;
                continue;
            }
            functions.push((begin, end));
        }
    }
    functions.sort_unstable();

    let (relocations, relocations_size) = directory(5)?;
    let mut pointers = Vec::new();
    if relocations_size != 0 {
        let end = within(relocations, relocations_size).ok_or_else(|| {
            bad(format!("the relocation table ({relocations:#x} + {relocations_size:#x} bytes) runs outside the image ({size:#x} bytes)"))
        })? as usize;
        let mut at = relocations as usize;
        while at + 8 <= end {
            let (page, block) = (header(Some(at))?, header(Some(at + 4))? as usize);
            if block < 8 {
                break;
            }
            // A block that says it is longer than what is left of the
            // table ends with the table.
            let block_end = match at.checked_add(block) {
                Some(block_end) if block_end <= end => block_end,
                _ => {
                    skipped += 1;
                    end
                }
            };
            let mut e = at + 8;
            while e + 2 <= block_end {
                let entry = image.u16(e).ok_or(MoveError::Headers)?;
                e += 2;
                // IMAGE_REL_BASED_DIR64
                if entry >> 12 != 10 {
                    continue;
                }
                match page.checked_add(u32::from(entry & 0xFFF)) {
                    Some(pointer) if within(pointer, 8).is_some() => pointers.push(pointer),
                    _ => skipped += 1,
                }
            }
            at = block_end;
        }
    }
    if skipped != 0 {
        tracing::warn!("title data: {skipped} entries of the function and relocation tables lie outside the image and are left out");
    }
    Ok(Layout { code, functions, pointers, size })
}

/// [`layout`] as V2.6.0 read it, trusting the headers (`BOGDY_LOADER_STRICT=0`).
///
/// # Safety
/// `base` is a mapped PE32+ image whose headers say the truth.
unsafe fn layout_unchecked(base: usize) -> Option<Layout> {
    // SAFETY: the headers of a mapped image, each read inside its first
    // page or where the headers say a directory lies.
    unsafe {
        let u16_at = |at: usize| ((base + at) as *const u16).read_unaligned();
        let u32_at = |at: usize| ((base + at) as *const u32).read_unaligned();
        if u16_at(0) != 0x5A4D {
            return None;
        }
        let pe = u32_at(0x3C) as usize;
        if u32_at(pe) != 0x4550 || u16_at(pe + 24) != 0x20B {
            return None;
        }
        let sections = u16_at(pe + 6) as usize;
        let optional = pe + 24;
        let first = optional + u16_at(pe + 20) as usize;
        let directory = |i: usize| (u32_at(optional + 112 + 8 * i), u32_at(optional + 112 + 8 * i + 4));
        let mut code = Vec::new();
        for s in 0..sections {
            let at = first + 40 * s;
            if u32_at(at + 36) & 0x2000_0000 != 0 {
                code.push(u32_at(at + 12)..u32_at(at + 12) + u32_at(at + 8));
            }
        }
        let (table, size) = directory(3);
        let mut functions: Vec<(u32, u32)> = (0..size as usize / 12)
            .map(|i| (u32_at(table as usize + 12 * i), u32_at(table as usize + 12 * i + 4)))
            .filter(|&(b, e)| b < e)
            .collect();
        functions.sort_unstable();
        let (relocations, size) = directory(5);
        let mut pointers = Vec::new();
        let mut at = relocations as usize;
        let end = at + size as usize;
        while at + 8 <= end {
            let (page, block) = (u32_at(at), u32_at(at + 4) as usize);
            if block < 8 {
                break;
            }
            for e in (at + 8..at + block).step_by(2) {
                let entry = u16_at(e);
                // IMAGE_REL_BASED_DIR64
                if entry >> 12 == 10 {
                    pointers.push(page + (entry & 0xFFF) as u32);
                }
            }
            at += block;
        }
        Some(Layout { code, functions, pointers, size: u32::MAX })
    }
}

/// The range of `ranges` (sorted by offset) that holds `rva`.
fn holder(ranges: &[(u32, u32, usize)], rva: u32) -> Option<usize> {
    let i = ranges.partition_point(|&(begin, ..)| begin <= rva);
    let (begin, len, index) = *ranges.get(i.checked_sub(1)?)?;
    (rva - begin < len).then_some(index)
}

/// A reference found in the code: the displacement field (its offset in
/// the image), and the range it lands in.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub field: u32,
    pub range: usize,
}

/// Decodes `[begin, end)` of the image and calls `each` with every
/// instruction. Padding between functions is skipped, and after bytes that
/// are no instruction the decoding goes on one byte further (code outside
/// the function table lies between its functions with nothing to say where
/// it starts).
///
/// # Safety
/// The range is mapped code of the image at `base`.
unsafe fn decode(base: usize, begin: u32, end: u32, mut each: impl FnMut(&Instruction, &Decoder<'_>)) {
    // SAFETY: by contract.
    let bytes = unsafe { std::slice::from_raw_parts((base + begin as usize) as *const u8, end.saturating_sub(begin) as usize) };
    let mut at = 0;
    let mut ins = Instruction::default();
    while at < bytes.len() {
        if bytes[at] == 0xCC {
            at += 1;
            continue;
        }
        let mut decoder = Decoder::with_ip(64, &bytes[at..], (base + begin as usize + at) as u64, DecoderOptions::NONE);
        let mut good = 0;
        while decoder.can_decode() {
            decoder.decode_out(&mut ins);
            if ins.is_invalid() {
                break;
            }
            each(&ins, &decoder);
            good = decoder.position();
        }
        at += good.max(1);
    }
}

/// Every reference of the image's code to the ranges of `moved`, checked
/// against the counts `moved` gives, with the lowest and highest offset the
/// ranges span and the image's executable sections.
///
/// # Safety
/// `base` is a PE32+ image laid out as mapped.
pub unsafe fn search(base: usize, moved: &[Moved]) -> Result<(Vec<Site>, u32, u32, Vec<Range<u32>>), MoveError> {
    // SAFETY: a mapped image, by contract.
    let layout = unsafe { layout(base) }?;
    let mut ranges: Vec<(u32, u32, usize)> = moved.iter().enumerate().map(|(i, m)| (m.rva, m.len, i)).collect();
    ranges.sort_unstable();
    let (lowest, highest) = match (ranges.first(), ranges.last()) {
        (Some(first), Some(last)) => (first.0, last.0 + last.1),
        _ => return Ok((Vec::new(), 0, 0, layout.code)),
    };

    for &at in &layout.pointers {
        // SAFETY: a relocated pointer of the image.
        let to = unsafe { ((base + at as usize) as *const u64).read_unaligned() };
        if let Some(range) = to.checked_sub(base as u64).and_then(|rva| holder(&ranges, u32::try_from(rva).ok()?)) {
            return Err(MoveError::Pointer(at, range));
        }
    }

    // Candidates: fields that as a RIP-relative displacement (with the
    // 0, 1, 2 or 4 bytes of an immediate behind them) or as an offset from
    // the image base land in a range.
    let mut candidates: Vec<u32> = Vec::new();
    for section in &layout.code {
        // SAFETY: a section of the mapped image.
        let code = unsafe { std::slice::from_raw_parts((base + section.start as usize) as *const u8, section.len()) };
        for (i, w) in code.windows(4).enumerate() {
            let value = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
            let next = section.start.wrapping_add(i as u32 + 4).wrapping_add(value);
            // One compare for the common case: nowhere near.
            if next.wrapping_sub(lowest.wrapping_sub(4)) >= highest - lowest + 4 && value.wrapping_sub(lowest) >= highest - lowest {
                continue;
            }
            if [0u32, 1, 2, 4].iter().any(|&tail| holder(&ranges, next.wrapping_add(tail)).is_some())
                || holder(&ranges, value).is_some()
            {
                candidates.push(section.start + i as u32);
            }
        }
    }

    // The instructions around them, function by function.
    let mut sites: Vec<Site> = Vec::new();
    let mut counts = vec![0u32; moved.len()];
    let mut done_until = 0u32;
    let mut c = 0;
    while c < candidates.len() {
        let at = candidates[c];
        if at < done_until {
            c += 1;
            continue;
        }
        let Some(section) = layout.code.iter().find(|s| s.contains(&at)) else {
            c += 1;
            continue;
        };
        let i = layout.functions.partition_point(|&(begin, _)| begin <= at);
        let (begin, end) = match i.checked_sub(1).map(|i| layout.functions[i]) {
            Some((begin, end)) if at < end => (begin, end),
            before => (
                before.map_or(section.start, |(_, end)| end.max(section.start)),
                layout.functions.get(i).map_or(section.end, |&(begin, _)| begin.min(section.end)),
            ),
        };
        let mut image_relative = None;
        // SAFETY: code of the mapped image.
        unsafe {
            decode(base, begin, end, |ins, decoder| {
                let rva = (ins.ip() - base as u64) as u32;
                if (0..ins.op_count()).all(|op| ins.op_kind(op) != OpKind::Memory) {
                    return;
                }
                let offsets = decoder.get_constant_offsets(ins);
                if ins.is_ip_rel_memory_operand() {
                    let to = ins.ip_rel_memory_address().wrapping_sub(base as u64);
                    if let Some(range) = u32::try_from(to).ok().and_then(|to| holder(&ranges, to)) {
                        if offsets.displacement_size() == 4 {
                            sites.push(Site { field: rva + offsets.displacement_offset() as u32, range });
                            counts[range] += 1;
                        }
                    }
                } else if ins.memory_base() != Register::None || ins.memory_index() != Register::None {
                    let displacement = ins.memory_displacement64();
                    if offsets.displacement_size() == 4 {
                        if let Some(range) = holder(&ranges, displacement as u32) {
                            image_relative.get_or_insert((rva, range));
                        }
                    }
                }
            });
        }
        if let Some((rva, range)) = image_relative {
            return Err(MoveError::ImageRelative(rva, range));
        }
        done_until = end;
        c += 1;
    }

    for (i, m) in moved.iter().enumerate() {
        if counts[i] != m.sites {
            return Err(MoveError::Sites(i, m.rva, counts[i], m.sites));
        }
    }

    // The instructions that reach a range from outside it, as the caller
    // names them.
    let mut outside: Vec<Site> = Vec::new();
    for (range, m) in moved.iter().enumerate() {
        for &at in m.extra {
            let mut field = None;
            // No instruction is longer than 15 bytes, and none of the image
            // goes on past its end.
            let longest = layout.size.checked_sub(at).ok_or(MoveError::Extra(at, range))?.min(15) as usize;
            // SAFETY: an instruction of the mapped image, by the table.
            unsafe {
                let bytes = std::slice::from_raw_parts((base + at as usize) as *const u8, longest);
                let mut decoder = Decoder::with_ip(64, bytes, (base + at as usize) as u64, DecoderOptions::NONE);
                let ins = decoder.decode();
                let offsets = decoder.get_constant_offsets(&ins);
                if !ins.is_invalid() && ins.is_ip_rel_memory_operand() && offsets.displacement_size() == 4 {
                    field = Some(at + offsets.displacement_offset() as u32);
                }
            }
            outside.push(Site { field: field.ok_or(MoveError::Extra(at, range))?, range });
        }
        for &(field, value) in m.fields {
            if field.checked_add(4).is_none_or(|end| end > layout.size) {
                return Err(MoveError::Extra(field, range));
            }
            // SAFETY: four bytes of the mapped image, by the table.
            if unsafe { ((base + field as usize) as *const i32).read_unaligned() } != value {
                return Err(MoveError::Extra(field, range));
            }
            outside.push(Site { field, range });
        }
    }
    sites.append(&mut outside);
    Ok((sites, lowest, highest, layout.code))
}

/// Moves each range of `moved` to memory of ours near the image and aims
/// the code that addresses it there. Returns where each range now is. On an
/// error nothing was changed, but for `Protect`: a code section that cannot
/// be made writable after others were, which leaves those aimed.
///
/// # Safety
/// `base` is the title's image, mapped, of the build `moved` was written
/// for; no title code runs yet, and none has run that could have kept an
/// address inside a range.
#[cfg(windows)]
pub unsafe fn move_data(base: usize, moved: &[Moved]) -> Result<Vec<usize>, MoveError> {
    // SAFETY: by contract.
    let (sites, lowest, highest, code) = unsafe { search(base, moved) }?;
    if moved.is_empty() {
        return Ok(Vec::new());
    }

    // The block: each range's bytes, zeroes behind them.
    // A range keeps its address modulo 64: the code stores to some of them
    // with instructions that fault on an address not aligned.
    let span = |m: &Moved| ((m.rva & 63) as usize + m.room.max(m.len) as usize).next_multiple_of(64);
    let total: usize = moved.iter().map(span).sum();
    let block = crate::tls::near_block(base + lowest as usize, (highest - lowest) as usize, total).map_err(|_| MoveError::NoRoom(total))? as usize;
    let mut homes = Vec::with_capacity(moved.len());
    let mut next = block;
    for m in moved {
        homes.push(next + (m.rva & 63) as usize);
        next += span(m);
    }
    let aimed: Vec<(u32, i32)> = sites
        .iter()
        .map(|s| {
            let delta = homes[s.range] as i64 - (base + moved[s.range].rva as usize) as i64;
            // SAFETY: a displacement field of the image's code, found above.
            let old = unsafe { ((base + s.field as usize) as *const i32).read_unaligned() };
            i32::try_from(old as i64 + delta).map(|new| (s.field, new)).map_err(|_| MoveError::Reach(s.field))
        })
        .collect::<Result<_, _>>()?;

    // SAFETY: the image's code, made writable section by section for the
    // fields found in it and given its protection back; the ranges' bytes
    // copied before any instruction can address the block; no title code
    // runs, by contract.
    unsafe {
        for (m, &home) in moved.iter().zip(&homes) {
            std::ptr::copy_nonoverlapping((base + m.rva as usize) as *const u8, home as *mut u8, m.len as usize);
        }
        for section in &code {
            let start = base + section.start as usize;
            let mut old = 0u32;
            if VirtualProtect(start as *const _, section.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Err(MoveError::Protect(section.start));
            }
            for &(field, new) in aimed.iter().filter(|(field, _)| section.contains(field)) {
                ((base + field as usize) as *mut i32).write_unaligned(new);
            }
            VirtualProtect(start as *const _, section.len(), old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), start as *const _, section.len());
        }
    }
    tracing::debug!(ranges = moved.len(), references = aimed.len(), block = format_args!("{block:#x}"), bytes = total, "title data: moved");
    Ok(homes)
}

/// The end of each function of `starts` (offsets in the image), from the
/// image's function table, or for a leaf function (which the table does
/// not have) from its first `ret`; `None` where neither gives one.
///
/// # Safety
/// `base` is a mapped PE32+ image.
pub unsafe fn function_ends(base: usize, starts: &[u32]) -> Vec<Option<u32>> {
    // SAFETY: by contract.
    let layout = match unsafe { layout(base) } {
        Ok(layout) => layout,
        Err(e) => {
            tracing::debug!("function ends: {e}");
            return vec![None; starts.len()];
        }
    };
    starts
        .iter()
        .map(|&start| {
            let i = layout.functions.partition_point(|&(begin, _)| begin < start);
            layout.functions.get(i).filter(|&&(begin, _)| begin == start).map(|&(_, end)| end).or_else(|| {
                // A leaf function has no entry: it ends with its first
                // `ret`, if no function of the table lies in between.
                // Nor past the end of its code section, or of the image
                // where no section says it is code.
                let ceiling = match layout.size {
                    // Headers read unchecked: as V2.6.0.
                    u32::MAX => u32::MAX,
                    size => layout.code.iter().find(|s| s.contains(&start)).map_or(size, |s| s.end),
                };
                let limit = layout.functions.get(i).map_or(u32::MAX, |&(begin, _)| begin).min(start.saturating_add(256)).min(ceiling);
                layout.functions.get(i.wrapping_sub(1)).is_none_or(|&(_, end)| end <= start).then_some(())?;
                // SAFETY: mapped code of the image, by the caller's word
                // that a function starts here.
                let bytes = unsafe { std::slice::from_raw_parts((base + start as usize) as *const u8, limit.checked_sub(start)? as usize) };
                let mut decoder = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE);
                while decoder.can_decode() {
                    let ins = decoder.decode();
                    if ins.is_invalid() {
                        return None;
                    }
                    if ins.mnemonic() == iced_x86::Mnemonic::Ret {
                        return Some(ins.next_ip() as u32);
                    }
                }
                None
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 0x4000;
    const PE: usize = 0x40;
    const OPT: usize = PE + 24;
    const SECTIONS: usize = OPT + 0xF0;
    /// Where the synthetic image keeps its function table and relocations.
    const PDATA: u32 = 0x2000;
    const RELOC: u32 = 0x3000;

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }
    fn put32(b: &mut [u8], at: usize, v: u32) {
        put(b, at, &v.to_le_bytes());
    }
    fn directory(b: &mut [u8], index: usize, rva: u32, size: u32) {
        put32(b, OPT + 112 + 8 * index, rva);
        put32(b, OPT + 116 + 8 * index, size);
    }
    fn functions(b: &mut [u8], entries: &[(u32, u32)]) {
        for (i, &(begin, end)) in entries.iter().enumerate() {
            put32(b, PDATA as usize + 12 * i, begin);
            put32(b, PDATA as usize + 12 * i + 4, end);
        }
        directory(b, 3, PDATA, 12 * entries.len() as u32);
    }
    /// One relocation block for `page`, the directory `table` bytes long.
    fn relocations(b: &mut [u8], page: u32, block: u32, entries: &[u16], table: u32) {
        put32(b, RELOC as usize, page);
        put32(b, RELOC as usize + 4, block);
        for (i, e) in entries.iter().enumerate() {
            put(b, RELOC as usize + 8 + 2 * i, &e.to_le_bytes());
        }
        directory(b, 5, RELOC, table);
    }

    /// A PE32+ image as mapped: `.text` at 0x1000..0x2000, data from
    /// 0x2000 to the end, two functions and one absolute pointer.
    fn image() -> Vec<u8> {
        let mut b = vec![0u8; SIZE];
        put(&mut b, 0, b"MZ");
        put32(&mut b, 0x3C, PE as u32);
        put(&mut b, PE, b"PE\0\0");
        put(&mut b, PE + 4, &0x8664u16.to_le_bytes());
        put(&mut b, PE + 6, &2u16.to_le_bytes());
        put(&mut b, PE + 20, &0xF0u16.to_le_bytes());
        put(&mut b, OPT, &0x20Bu16.to_le_bytes());
        put32(&mut b, OPT + 56, SIZE as u32);
        put32(&mut b, OPT + 108, 16);
        for (i, rva, len, flags) in [(0, 0x1000u32, 0x1000u32, 0x6000_0020u32), (1, 0x2000, 0x2000, 0xC000_0040)] {
            put32(&mut b, SECTIONS + 40 * i + 8, len);
            put32(&mut b, SECTIONS + 40 * i + 12, rva);
            put32(&mut b, SECTIONS + 40 * i + 36, flags);
        }
        functions(&mut b, &[(0x1020, 0x1030), (0x1000, 0x1010)]);
        relocations(&mut b, 0x2000, 12, &[0xA100, 0], 12);
        b
    }

    fn checked(b: &[u8]) -> Result<Layout, MoveError> {
        // SAFETY: the buffer is readable for its length.
        unsafe { layout_checked(b.as_ptr() as usize, Some(b.len())) }
    }
    fn refused(b: &[u8]) -> String {
        match checked(b) {
            Err(MoveError::Image(what)) => what,
            Err(other) => panic!("refused for another reason: {other}"),
            Ok(_) => panic!("accepted"),
        }
    }

    #[test]
    fn should_read_a_valid_image_whole() {
        let layout = checked(&image()).unwrap();
        assert_eq!(layout.code, [0x1000..0x2000]);
        assert_eq!(layout.functions, [(0x1000, 0x1010), (0x1020, 0x1030)]);
        assert_eq!(layout.pointers, [0x2100]);
        assert_eq!(layout.size, SIZE as u32);
    }

    #[test]
    fn should_read_a_valid_image_the_way_v260_did() {
        let b = image();
        let checked = checked(&b).unwrap();
        // SAFETY: a well-formed image in a buffer of its size.
        let unchecked = unsafe { layout_unchecked(b.as_ptr() as usize) }.unwrap();
        assert_eq!(checked.code, unchecked.code);
        assert_eq!(checked.functions, unchecked.functions);
        assert_eq!(checked.pointers, unchecked.pointers);
        assert_eq!(unchecked.size, u32::MAX);
    }

    #[test]
    fn should_refuse_headers_that_are_not_an_image_without_reading_past_it() {
        let mut b = image();
        b[0] = 0;
        assert!(matches!(checked(&b), Err(MoveError::Headers)));
        for lfanew in [SIZE as u32 - 4, SIZE as u32, 0xFFFF_FFF0, u32::MAX] {
            let mut b = image();
            put32(&mut b, 0x3C, lfanew);
            assert!(matches!(checked(&b), Err(MoveError::Headers)), "{lfanew:#x}");
        }
        let mut b = image();
        put32(&mut b, OPT + 56, 0);
        assert_eq!(refused(&b), "SizeOfImage is 0");
    }

    #[test]
    fn should_refuse_a_code_section_outside_the_image() {
        // Up to the last byte of the image: accepted.
        let mut b = image();
        put32(&mut b, SECTIONS + 8, 0x3000);
        assert_eq!(checked(&b).unwrap().code, [0x1000..0x4000]);
        put32(&mut b, SECTIONS + 8, 0x3001);
        assert!(refused(&b).contains("code section 0 (0x1000 + 0x3001 bytes) runs outside the image"));
        // A size that wraps a 32-bit sum.
        put32(&mut b, SECTIONS + 8, 0xFFFF_F001);
        assert!(refused(&b).contains("code section 0"));
        // A data section is not this table's business.
        let mut b = image();
        put32(&mut b, SECTIONS + 40 + 8, 0xFFFF_FFFF);
        assert!(checked(&b).is_ok());
        // A code section of no bytes is an empty range.
        let mut b = image();
        put32(&mut b, SECTIONS + 8, 0);
        assert_eq!(checked(&b).unwrap().code, [0x1000..0x1000]);
    }

    #[test]
    fn should_refuse_a_section_table_that_runs_outside_the_image() {
        let mut b = image();
        put(&mut b, PE + 6, &u16::MAX.to_le_bytes());
        assert!(refused(&b).contains("section header"));
    }

    #[test]
    fn should_refuse_a_function_table_outside_the_image() {
        let mut b = image();
        directory(&mut b, 3, SIZE as u32 - 24, 24);
        assert!(checked(&b).is_ok());
        directory(&mut b, 3, SIZE as u32 - 23, 24);
        assert!(refused(&b).contains("the function table (0x3fe9 + 0x18 bytes) runs outside the image"));
        directory(&mut b, 3, 0xFFFF_FFF0, 0x20);
        assert!(refused(&b).contains("the function table"));
        // No size: no table, wherever it says it is.
        directory(&mut b, 3, 0xFFFF_FFF0, 0);
        assert!(checked(&b).unwrap().functions.is_empty());
    }

    #[test]
    fn should_leave_out_a_function_that_ends_outside_the_image() {
        let mut b = image();
        functions(&mut b, &[(0x1000, SIZE as u32), (0x1020, SIZE as u32 + 1), (0x1040, u32::MAX), (0x1050, 0x1050)]);
        assert_eq!(checked(&b).unwrap().functions, [(0x1000, SIZE as u32)]);
    }

    #[test]
    fn should_refuse_a_relocation_table_outside_the_image() {
        let mut b = image();
        directory(&mut b, 5, SIZE as u32 - 8, 9);
        assert!(refused(&b).contains("the relocation table (0x3ff8 + 0x9 bytes) runs outside the image"));
        directory(&mut b, 5, u32::MAX, 2);
        assert!(refused(&b).contains("the relocation table"));
        directory(&mut b, 5, u32::MAX, 0);
        assert!(checked(&b).unwrap().pointers.is_empty());
    }

    #[test]
    fn should_leave_out_a_pointer_that_does_not_fit_in_the_image() {
        // The last 8 bytes of the image fit; one byte further does not.
        let mut b = image();
        relocations(&mut b, 0x3000, 14, &[0xAFF8, 0xAFF9, 0xA000], 14);
        assert_eq!(checked(&b).unwrap().pointers, [0x3FF8, 0x3000]);
        // A page whose sum with the offset wraps, and one far outside.
        relocations(&mut b, 0xFFFF_FFF8, 12, &[0xA010, 0xA000], 12);
        assert!(checked(&b).unwrap().pointers.is_empty());
    }

    #[test]
    fn should_end_a_relocation_block_with_its_table() {
        // The block says it is far longer than the table: entries behind
        // the table (here a DIR64 one) are not read.
        let mut b = image();
        relocations(&mut b, 0x2000, 0x1_0000, &[0xA100, 0xA108, 0xA110], 12);
        assert_eq!(checked(&b).unwrap().pointers, [0x2100, 0x2108]);
        relocations(&mut b, 0x2000, u32::MAX, &[0xA100, 0xA108, 0xA110], 12);
        assert_eq!(checked(&b).unwrap().pointers, [0x2100, 0x2108]);
        // An odd length reads no half entry.
        relocations(&mut b, 0x2000, 11, &[0xA100, 0xA108], 11);
        assert_eq!(checked(&b).unwrap().pointers, [0x2100]);
        // A block shorter than its own header ends the walk.
        relocations(&mut b, 0x2000, 7, &[0xA100], 12);
        assert!(checked(&b).unwrap().pointers.is_empty());
    }

    #[test]
    fn should_not_read_a_directory_the_header_does_not_have() {
        let mut b = image();
        put32(&mut b, OPT + 108, 3);
        let layout = checked(&b).unwrap();
        assert!(layout.functions.is_empty() && layout.pointers.is_empty());
        put32(&mut b, OPT + 108, 4);
        let layout = checked(&b).unwrap();
        assert!(!layout.functions.is_empty() && layout.pointers.is_empty());
    }

    #[test]
    fn should_check_against_what_is_mapped_when_it_is_less_than_size_of_image() {
        let b = image();
        // SAFETY: the buffer is readable for its length, of which less is given.
        let short = unsafe { layout_checked(b.as_ptr() as usize, Some(RELOC as usize)) };
        assert!(matches!(short, Err(MoveError::Image(what)) if what.contains("the relocation table")));
        // SAFETY: as above; without a length SizeOfImage (the buffer's) is the limit.
        let unknown = unsafe { layout_checked(b.as_ptr() as usize, None) }.unwrap();
        assert_eq!(unknown.size, SIZE as u32);
    }

    #[test]
    fn should_search_and_find_function_ends_in_a_synthetic_image() {
        let mut b = image();
        // A leaf function (no table entry) at 0x1FF0: `ret` 3 bytes in.
        put(&mut b, 0x1FF0, &[0x90, 0x90, 0xC3]);
        // And one whose code section ends before any `ret`.
        put(&mut b, 0x1FFE, &[0x90, 0x90]);
        let base = b.as_ptr() as usize;
        // SAFETY: a well-formed image in a buffer of its size.
        unsafe {
            let (sites, _, _, code) = search(base, &[]).unwrap();
            assert!(sites.is_empty());
            assert_eq!(code, [0x1000..0x2000]);
            let ends = function_ends(base, &[0x1000, 0x1FF0, 0x1FFE, SIZE as u32 + 0x100, u32::MAX]);
            assert_eq!(ends, [Some(0x1010), Some(0x1FF3), None, None, None]);
        }
    }
}
