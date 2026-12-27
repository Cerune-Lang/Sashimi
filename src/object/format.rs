use super::{FixupKind, Object, Target};

fn put(bytes: &mut [u8], offset: usize, value: u64, width: usize) {
    bytes[offset..offset + width].copy_from_slice(&value.to_le_bytes()[..width]);
}
fn append(bytes: &mut Vec<u8>, value: u64, width: usize) {
    bytes.extend_from_slice(&value.to_le_bytes()[..width]);
}
fn string(table: &mut Vec<u8>, name: &str) -> u64 {
    let offset = table.len() as u64;
    table.extend_from_slice(name.as_bytes());
    table.push(0);
    offset
}

fn check_sections(section_sizes: [usize; 3]) -> Result<(), String> {
    for (index, size) in section_sizes.into_iter().enumerate() {
        if size > i32::MAX as usize {
            return Err(format!(
                "object section {index} has {size} bytes (encoder limit {})",
                i32::MAX
            ));
        }
    }
    Ok(())
}

// Both input paths sort by (global, name). A relocation carries only a name,
// so look in each sorted group without changing the order written to disk.
fn symbol_index(object: &Object, name: &str) -> Result<usize, String> {
    let find = |global| {
        object
            .symbols
            .binary_search_by(|s| (s.global, s.name.as_ref()).cmp(&(global, name)))
    };
    find(false)
        .or_else(|_| find(true))
        .map_err(|_| format!("unknown relocation symbol {name}"))
}

pub(super) fn write(object: &Object, target: Target) -> Result<Vec<u8>, String> {
    check_sections(object.sections.each_ref().map(Vec::len))?;
    match target {
        Target::X86_64UnknownLinuxGnu => elf(object),
        Target::X86_64PcWindowsMsvc => coff(object),
    }
}

fn output_buffer(length: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let capacity = usize::try_from(length).map_err(|_| "object exceeds host address space")?;
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| format!("cannot allocate {length} bytes for object"))?;
    Ok(bytes)
}

// The first byte of .strtab is NUL. ELF64 stores the start of each name
// in a 32-bit field, even when the section size itself needs more bits.
fn elf_name_bytes(lengths: impl Iterator<Item = usize>) -> Result<u64, String> {
    let mut next = 1u64;
    for length in lengths {
        if next > u32::MAX as u64 {
            return Err("ELF symbol name offset exceeds 32 bits".into());
        }
        next += length as u64 + 1;
    }
    Ok(next)
}

// ELF reserves row zero. The last real row has index "symbols" in
// r_info. sh_info is one past the last local, even with no globals.
fn elf_first_global(symbols: u64, locals: u64) -> Result<u32, String> {
    if symbols > u32::MAX as u64 {
        return Err(format!("ELF symbol index {symbols} exceeds 32 bits"));
    }
    if locals >= u32::MAX as u64 {
        return Err(format!(
            "ELF first global index after {locals} locals exceeds 32 bits"
        ));
    }
    Ok(locals as u32 + 1)
}

fn elf(object: &Object) -> Result<Vec<u8>, String> {
    let first_global = elf_first_global(
        object.symbols.len() as u64,
        object.symbols.partition_point(|s| !s.global) as u64,
    )?;
    let name_bytes = elf_name_bytes(object.symbols.iter().map(|s| s.name.len()))?;
    let mut section_names = vec![0];
    let mut section_offsets: Vec<_> = [
        ".text",
        ".rodata",
        ".rela.text",
        ".symtab",
        ".strtab",
        ".shstrtab",
        ".note.GNU-stack",
    ]
    .iter()
    .map(|s| string(&mut section_names, s))
    .collect();
    let has_data = object.include_data || !object.sections[2].is_empty();
    if has_data {
        section_offsets.push(string(&mut section_names, ".data"));
    }
    let mut sizes = vec![
        object.sections[0].len() as u64,
        object.sections[1].len() as u64,
        24 * object.relocations.len() as u64,
        24 * (object.symbols.len() as u64 + 1),
        name_bytes,
        section_names.len() as u64,
        0,
    ];
    let mut alignments = vec![object.alignments[0], object.alignments[1], 8, 8, 1, 1, 1];
    if has_data {
        sizes.push(object.sections[2].len() as u64);
        alignments.push(object.alignments[2]);
    }
    let section_count = sizes.len() + 1;
    let mut end = 64u64;
    let mut offsets = Vec::with_capacity(sizes.len());
    for (&size, &alignment) in sizes.iter().zip(&alignments) {
        let offset = end.next_multiple_of(alignment as u64);
        offsets.push(offset);
        end = offset + size;
    }
    let shoff = end.next_multiple_of(8);
    let mut bytes = output_buffer(shoff + section_count as u64 * 64)?;
    bytes.resize(offsets[0] as usize, 0);
    bytes.extend_from_slice(&object.sections[0]);
    bytes.resize(offsets[1] as usize, 0);
    bytes.extend_from_slice(&object.sections[1]);
    bytes.resize(offsets[2] as usize, 0);
    for relocation in &object.relocations {
        // ELF reserves symbol zero for the null entry.
        let index = symbol_index(object, &relocation.symbol)? + 1;
        append(&mut bytes, relocation.offset as u64, 8);
        let kind = match relocation.kind {
            FixupKind::Direct => 2,   // R_X86_64_PC32
            FixupKind::Branch => 4,   // R_X86_64_PLT32
            FixupKind::GotEntry => 9, // R_X86_64_GOTPCREL
        };
        append(&mut bytes, ((index as u64) << 32) | kind, 8);
        append(&mut bytes, relocation.addend as u64, 8);
    }
    // Leave row zero empty. Each following row points into the string
    // table that immediately follows all of the rows.
    let names = offsets[4] as usize;
    bytes.resize(names + 1, 0);
    for (index, symbol) in object.symbols.iter().enumerate() {
        let row = offsets[3] as usize + (index + 1) * 24;
        let name = string(&mut bytes, &symbol.name) - names as u64;
        put(&mut bytes, row, name, 4);
        bytes[row + 4] = if symbol.global { 0x10 } else { 0 };
        let section = symbol.section.map_or(0, |s| if s == 2 { 8 } else { s + 1 });
        put(&mut bytes, row + 6, section as u64, 2);
        put(&mut bytes, row + 8, symbol.offset as u64, 8);
    }
    debug_assert_eq!(bytes.len() as u64, offsets[5]);
    bytes.extend_from_slice(&section_names);
    if has_data {
        bytes.resize(offsets[7] as usize, 0);
        bytes.extend_from_slice(&object.sections[2]);
    }
    bytes.resize(shoff as usize + section_count * 64, 0);
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    put(&mut bytes, 16, 1, 2);
    put(&mut bytes, 18, 62, 2);
    put(&mut bytes, 20, 1, 4);
    put(&mut bytes, 40, shoff, 8);
    put(&mut bytes, 52, 64, 2);
    put(&mut bytes, 58, 64, 2);
    put(&mut bytes, 60, section_count as u64, 2);
    put(&mut bytes, 62, 6, 2);
    for index in 0..sizes.len() {
        let header = shoff as usize + (index + 1) * 64;
        put(&mut bytes, header, section_offsets[index], 4);
        put(
            &mut bytes,
            header + 4,
            match index {
                2 => 4,
                3 => 2,
                4 | 5 => 3,
                _ => 1,
            },
            4,
        );
        put(
            &mut bytes,
            header + 8,
            match index {
                0 => 6,
                1 => 2,
                7 => 3,
                _ => 0,
            },
            8,
        );
        put(&mut bytes, header + 24, offsets[index], 8);
        put(&mut bytes, header + 32, sizes[index], 8);
        put(
            &mut bytes,
            header + 40,
            match index {
                2 => 4,
                3 => 5,
                _ => 0,
            },
            4,
        );
        put(
            &mut bytes,
            header + 44,
            match index {
                2 => 1,
                3 => first_global as u64,
                _ => 0,
            },
            4,
        );
        put(&mut bytes, header + 48, alignments[index] as u64, 8);
        put(
            &mut bytes,
            header + 56,
            if index == 2 || index == 3 { 24 } else { 0 },
            8,
        );
    }
    Ok(bytes)
}

// The file includes a four-byte string-table length. A name that
// fits in the row contributes no extra bytes. A file fitting in u32
// necessarily has fewer than 2^32 rows, each occupying 18 bytes.
fn coff_size(
    fixed: u64,
    symbols: usize,
    lengths: impl Iterator<Item = usize>,
) -> Result<u64, String> {
    let rows = (symbols as u64)
        .checked_mul(18)
        .and_then(|size| fixed.checked_add(size))
        .ok_or("COFF symbol table size overflow")?;
    let size = lengths
        .filter(|&len| len > 8)
        .try_fold(rows, |size, len| {
            size.checked_add(len as u64)?.checked_add(1)
        })
        .ok_or("COFF string table size overflow")?;
    if size > u32::MAX as u64 {
        return Err(format!(
            "COFF object needs {size} bytes (32-bit limit {})",
            u32::MAX
        ));
    }
    Ok(size)
}

fn coff(object: &Object) -> Result<Vec<u8>, String> {
    if object.relocations.len() > u16::MAX as usize {
        return Err("COFF relocation count exceeds 65535".into());
    }
    let section_count = if object.sections[2].is_empty() && !object.include_data {
        2
    } else {
        3
    };
    let fixed = 20
        + section_count as u64 * 40
        + object
            .sections
            .iter()
            .map(|section| section.len() as u64)
            .sum::<u64>()
        + object.relocations.len() as u64 * 10
        + 4;
    let length = coff_size(
        fixed,
        object.symbols.len(),
        object.symbols.iter().map(|s| s.name.len()),
    )?;
    let mut bytes = output_buffer(length)?;
    bytes.resize(20 + section_count * 40, 0);
    let mut offsets = Vec::new();
    for section in &object.sections[..section_count] {
        offsets.push(bytes.len());
        bytes.extend_from_slice(section);
    }
    let relocations_offset = bytes.len();
    for relocation in &object.relocations {
        let index = symbol_index(object, &relocation.symbol)?;
        // COFF REL32の暗黙addendは変位フィールド末尾から数えます。
        let addend =
            i32::try_from(relocation.addend + 4).map_err(|_| "COFF addend exceeds 32 bits")?;
        put(
            &mut bytes,
            offsets[0] + relocation.offset,
            addend as u32 as u64,
            4,
        );
        append(&mut bytes, relocation.offset as u64, 4);
        append(&mut bytes, index as u64, 4);
        append(&mut bytes, 4, 2);
    }
    let symbol_offset = bytes.len();
    let names = symbol_offset + object.symbols.len() * 18;
    bytes.resize(names + 4, 0);
    for (index, symbol) in object.symbols.iter().enumerate() {
        let row = symbol_offset + index * 18;
        if symbol.name.len() <= 8 {
            bytes[row..row + symbol.name.len()].copy_from_slice(symbol.name.as_bytes());
        } else {
            let name = string(&mut bytes, &symbol.name) - names as u64;
            put(&mut bytes, row + 4, name, 4);
        }
        put(&mut bytes, row + 8, symbol.offset as u64, 4);
        let section = symbol.section.map_or(0, |s| s + 1);
        put(&mut bytes, row + 12, section as u64, 2);
        bytes[row + 16] = if symbol.global { 2 } else { 3 };
    }
    let name_bytes = bytes.len() - names;
    put(&mut bytes, names, name_bytes as u64, 4);
    debug_assert_eq!(bytes.len() as u64, length);
    put(&mut bytes, 0, 0x8664, 2);
    put(&mut bytes, 2, section_count as u64, 2);
    // TimeDateStampは0固定。入力とターゲットだけで成果物を再現できます。
    put(&mut bytes, 8, symbol_offset as u64, 4);
    put(&mut bytes, 12, object.symbols.len() as u64, 4);
    for (index, offset) in offsets.iter().enumerate() {
        let start = 20 + index * 40;
        let name = match index {
            0 => b".text".as_slice(),
            1 => b".rdata".as_slice(),
            _ => b".data".as_slice(),
        };
        bytes[start..start + name.len()].copy_from_slice(name);
        put(
            &mut bytes,
            start + 16,
            object.sections[index].len() as u64,
            4,
        );
        put(&mut bytes, start + 20, *offset as u64, 4);
        if index == 0 && !object.relocations.is_empty() {
            put(&mut bytes, start + 24, relocations_offset as u64, 4);
            put(&mut bytes, start + 32, object.relocations.len() as u64, 2);
        }
        put(
            &mut bytes,
            start + 36,
            (match index {
                0 => 0x60000020,
                1 => 0x40000040,
                _ => 0xc0000040,
            }) | ((object.alignments[index].trailing_zeros() as u64 + 1) << 20),
            4,
        );
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{check_sections, coff_size, elf_first_global, elf_name_bytes};

    #[test]
    fn elf_checks_each_start_including_the_initial_and_trailing_nuls() {
        let max = u32::MAX as usize;
        assert_eq!(elf_name_bytes([max - 2, 1].into_iter()), Ok(max as u64 + 2));
        assert_eq!(
            elf_name_bytes([max - 1, 1].into_iter()).unwrap_err(),
            "ELF symbol name offset exceeds 32 bits"
        );
    }

    #[test]
    fn elf_checks_the_last_index_and_the_first_global_independently() {
        let max = u32::MAX as u64;
        assert_eq!(elf_first_global(0, 0), Ok(1));
        assert_eq!(elf_first_global(max, max - 1), Ok(u32::MAX));
        assert_eq!(
            elf_first_global(max + 1, 0).unwrap_err(),
            "ELF symbol index 4294967296 exceeds 32 bits"
        );
        assert_eq!(
            elf_first_global(max, max).unwrap_err(),
            "ELF first global index after 4294967295 locals exceeds 32 bits"
        );
    }

    #[test]
    fn coff_checks_rows_and_long_names_before_allocating() {
        let max = u32::MAX as u64;
        // Two rows and a nine-byte name with its NUL. The eight-byte name is inline.
        let fixed = max - 2 * 18 - 10;
        assert_eq!(coff_size(fixed, 2, [8, 9].into_iter()), Ok(max));
        assert_eq!(
            coff_size(fixed, 2, [8, 10].into_iter()).unwrap_err(),
            "COFF object needs 4294967296 bytes (32-bit limit 4294967295)"
        );
        assert!(coff_size(104, u32::MAX as usize, std::iter::empty()).is_err());
    }

    #[test]
    fn section_limits_include_the_last_byte_and_report_the_section() {
        let max_size = i32::MAX as usize;
        assert_eq!(check_sections([max_size; 3]), Ok(()));
        for slot in 0..3 {
            let mut sections = [0; 3];
            sections[slot] = max_size + 1;
            assert_eq!(
                check_sections(sections).unwrap_err(),
                format!("object section {slot} has 2147483648 bytes (encoder limit 2147483647)")
            );
        }
    }
}
