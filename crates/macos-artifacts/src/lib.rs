//! Inspect native macOS Mach-O artifacts without loading their executable code.

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    io::{self, Read, Seek, SeekFrom},
};

/// Source compiled into the inspector, for consumers recording build inputs.
#[cfg(feature = "source-bytes")]
pub const INSPECTOR_SOURCE: &[u8] = include_bytes!("lib.rs");

const ARM64: u32 = 0x0100_000c;
const X86_64: u32 = 0x0100_0007;
const FAT32: u32 = 0xcafe_babe;
const FAT64: u32 = 0xcafe_babf;
const MH32: u32 = 0xfeed_face;
const MH64: u32 = 0xfeed_facf;
const MH_EXECUTE: u32 = 2;
const MH_DYLIB: u32 = 6;
const MH_NLIST_OUTOFSYNC_WITH_DYLDINFO: u32 = 0x0400_0000;
const PLATFORM_MACOS: u32 = 1;
const LC_SYMTAB: u32 = 0x2;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_ID_DYLIB: u32 = 0xd;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001f;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x8000_0023;
const LC_VERSION_MIN_MACOSX: u32 = 0x24;
const LC_VERSION_MIN_IPHONEOS: u32 = 0x25;
const LC_VERSION_MIN_TVOS: u32 = 0x2f;
const LC_VERSION_MIN_WATCHOS: u32 = 0x30;
const LC_BUILD_VERSION: u32 = 0x32;
const N_STAB: u8 = 0xe0;
const N_TYPE: u8 = 0x0e;
const N_EXT: u8 = 1;

fn block(data: &[u8], start: usize, size: usize) -> Result<&[u8], &'static str> {
    let end = start.checked_add(size).ok_or("Mach-O range overflow")?;
    data.get(start..end).ok_or("Truncated Mach-O range")
}

fn word(data: &[u8], offset: usize) -> Result<u32, &'static str> {
    Order::Little.word(data, offset)
}

fn terminated(data: &[u8], start: usize) -> Result<&[u8], &'static str> {
    let bytes = data
        .get(start..)
        .ok_or("Mach-O string offset outside its table")?;
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .ok_or("Unterminated Mach-O string")?;
    Ok(&bytes[..end])
}

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Big,
    Little,
}

impl Order {
    fn word(self, data: &[u8], offset: usize) -> Result<u32, &'static str> {
        let bytes = block(data, offset, 4)?.try_into().unwrap();
        Ok(match self {
            Self::Big => u32::from_be_bytes(bytes),
            Self::Little => u32::from_le_bytes(bytes),
        })
    }
}

type ReadResult<T> = Result<T, Box<dyn std::error::Error>>;

struct Slice {
    cpu: u32,
    subtype: u32,
    offset: u64,
    size: u64,
    reserved: u32,
}

impl Slice {
    fn matches_cpu(&self, header: &Header) -> bool {
        // The high subtype byte contains capability bits, not the CPU subtype.
        self.cpu == header.cpu && (self.subtype ^ header.subtype) & 0x00ff_ffff == 0
    }

    fn architecture(&self) -> Result<&'static str, &'static str> {
        let name = match (self.cpu, self.subtype & 0x00ff_ffff) {
            (ARM64, 0) => "arm64",
            (X86_64, 3) => "x86_64",
            _ => return Err("Expected exactly arm64 and x86_64 Mach-O slices"),
        };
        if self.reserved != 0 {
            return Err("Unexpected reserved field in universal Mach-O slice");
        }
        Ok(name)
    }
}

fn universal(
    reader: &mut (impl Read + Seek),
    magic: u32,
    required_count: Option<u32>,
) -> ReadResult<Option<Vec<Slice>>> {
    let entry_size = match magic {
        FAT32 => 20,
        FAT64 => 32,
        _ if matches!(magic.swap_bytes(), FAT32 | FAT64) => {
            return Err("Invalid byte order for a universal Mach-O header".into());
        }
        _ => return Ok(None),
    };
    let mut count = [0; 4];
    reader.read_exact(&mut count)?;
    let count = u32::from_be_bytes(count);
    if required_count.is_some_and(|required| required != count) {
        return Err("Expected exactly arm64 and x86_64 Mach-O slices".into());
    }
    let table_end = 8 + u64::from(count) * entry_size as u64;
    let length = reader.seek(SeekFrom::End(0))?;
    if count == 0 || table_end > length {
        return Err("Invalid universal Mach-O slice table".into());
    }
    reader.seek(SeekFrom::Start(8))?;
    let mut architectures = BTreeSet::new();
    let mut slices = Vec::new();
    for _ in 0..count {
        let mut entry = [0; 32];
        reader.read_exact(&mut entry[..entry_size])?;
        let word = |offset| Order::Big.word(&entry, offset);
        let cpu = word(0)?;
        let subtype = word(4)?;
        let (offset, size, alignment, reserved) = if magic == FAT64 {
            (
                u64::from_be_bytes(entry[8..16].try_into().unwrap()),
                u64::from_be_bytes(entry[16..24].try_into().unwrap()),
                word(24)?,
                word(28)?,
            )
        } else {
            (u64::from(word(8)?), u64::from(word(12)?), word(16)?, 0)
        };
        if offset < table_end
            || size < 4
            || offset.checked_add(size).is_none_or(|end| end > length)
            || alignment > offset.trailing_zeros()
        {
            return Err("Invalid universal Mach-O slice range or alignment".into());
        }
        if !architectures.insert((cpu, subtype & 0x00ff_ffff)) {
            return Err("Duplicate universal Mach-O architecture".into());
        }
        slices.push(Slice {
            cpu,
            subtype,
            offset,
            size,
            reserved,
        });
    }
    slices.sort_unstable_by_key(|slice| slice.offset);
    if slices
        .windows(2)
        .any(|pair| pair[0].offset + pair[0].size > pair[1].offset)
    {
        return Err("Overlapping universal Mach-O slices".into());
    }
    Ok(Some(slices))
}

fn universal_pair(
    reader: &mut (impl Read + Seek),
    expected_image: &'static str,
) -> ReadResult<Vec<Slice>> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    universal(reader, u32::from_be_bytes(magic), Some(2))?.ok_or_else(|| expected_image.into())
}

fn verify_slice_extent(reader: &mut impl Seek, slices: &[Slice]) -> ReadResult<()> {
    // Only metadata was read. Check that the file still covers every slice.
    let required = slices.last().map_or(0, |slice| slice.offset + slice.size);
    if reader.seek(SeekFrom::End(0))? < required {
        return Err("Truncated Mach-O range".into());
    }
    Ok(())
}

struct Header {
    order: Order,
    width: usize,
    cpu: u32,
    subtype: u32,
    kind: u32,
    count: u32,
    commands_size: usize,
    flags: u32,
}

fn thin_encoding(magic: u32) -> Option<(Order, usize)> {
    match magic {
        MH32 => Some((Order::Big, 4)),
        MH64 => Some((Order::Big, 8)),
        magic if magic == MH32.swap_bytes() => Some((Order::Little, 4)),
        magic if magic == MH64.swap_bytes() => Some((Order::Little, 8)),
        _ => None,
    }
}

impl Header {
    fn parse(data: &[u8]) -> Result<Self, &'static str> {
        let (order, width) = thin_encoding(Order::Big.word(data, 0)?)
            .ok_or("Expected a Mach-O image in every slice")?;
        block(data, 0, 24 + width)?;
        let word = |offset| order.word(data, offset);
        Ok(Self {
            order,
            width,
            cpu: word(4)?,
            subtype: word(8)?,
            kind: word(12)?,
            count: word(16)?,
            commands_size: word(20)? as usize,
            flags: word(24)?,
        })
    }

    fn size(&self) -> usize {
        24 + self.width
    }

    fn commands<'a>(
        &self,
        mut data: &'a [u8],
        mut visit: impl FnMut(u32, &'a [u8]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        for _ in 0..self.count {
            let kind = self.order.word(data, 0)?;
            let size = self.order.word(data, 4)? as usize;
            if size < 8 || !size.is_multiple_of(self.width) {
                return Err("Invalid Mach-O load command size");
            }
            let (command, rest) = data
                .split_at_checked(size)
                .ok_or("Truncated Mach-O load command")?;
            visit(kind, command)?;
            data = rest;
        }
        if !data.is_empty() {
            return Err("Mach-O load command count differs from its size");
        }
        Ok(())
    }

    fn dylib_name<'a>(&self, command: &'a [u8]) -> Result<&'a [u8], &'static str> {
        let offset = self.order.word(command, 8)? as usize;
        if offset < 24 {
            return Err("Invalid Mach-O library name offset");
        }
        terminated(command, offset)
    }
}

fn dylib_loads(
    header: &Header,
    commands: &[u8],
    dependencies: &mut BTreeSet<Vec<u8>>,
) -> Result<(), &'static str> {
    header.commands(commands, |kind, command| {
        if matches!(
            kind,
            LC_ID_DYLIB
                | LC_LOAD_DYLIB
                | LC_LOAD_WEAK_DYLIB
                | LC_REEXPORT_DYLIB
                | LC_LAZY_LOAD_DYLIB
                | LC_LOAD_UPWARD_DYLIB
        ) {
            let name = header.dylib_name(command)?;
            if name.is_empty() {
                return Err("Invalid Mach-O library name");
            }
            if kind != LC_ID_DYLIB {
                dependencies.insert(name.to_vec());
            }
        }
        Ok(())
    })
}

fn read_thin(
    reader: &mut (impl Read + Seek),
    offset: u64,
    length: u64,
) -> ReadResult<(Header, Vec<u8>)> {
    let mut bytes = [0; 32];
    let size = length.min(bytes.len() as u64) as usize;
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(&mut bytes[..size])?;
    let header = Header::parse(&bytes[..size])?;
    if header.size() as u64 + header.commands_size as u64 > length {
        return Err("Truncated Mach-O load commands".into());
    }
    let commands = read_range(
        reader,
        offset + header.size() as u64,
        header.commands_size as u64,
        "Truncated Mach-O load commands",
    )?;
    Ok((header, commands))
}

fn read_range(
    reader: &mut (impl Read + Seek),
    offset: u64,
    size: u64,
    truncated: &'static str,
) -> ReadResult<Vec<u8>> {
    reader.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::new();
    reader.take(size).read_to_end(&mut data)?;
    if data.len() as u64 != size {
        return Err(truncated.into());
    }
    Ok(data)
}

/// Verify the arm64 and x86_64 executable slices of a Universal 2 Mach-O.
/// The reader must start at the beginning of the image. Signature and product
/// checks belong to the caller.
pub fn verify_universal_executable(mut reader: impl Read + Seek) -> ReadResult<()> {
    let slices = universal_pair(&mut reader, "Expected a universal Mach-O executable")?;
    for slice in &slices {
        let name = slice.architecture()?;
        let (header, commands) = read_thin(&mut reader, slice.offset, slice.size)?;
        if header.width != 8
            || header.order != Order::Little
            || header.kind != MH_EXECUTE
            || !slice.matches_cpu(&header)
        {
            return Err(
                format!("Expected a 64-bit Mach-O executable matching the {name} slice").into(),
            );
        }
        header.commands(&commands, |_, _| Ok(()))?;
    }
    verify_slice_extent(&mut reader, &slices)
}

/// Read the dylib dependencies of each slice, leaving dependency names as bytes.
/// A non-Mach-O file returns `None`; a malformed Mach-O file returns an error.
/// The reader must start at the beginning of the image.
pub fn dylib_dependencies(mut reader: impl Read + Seek) -> ReadResult<Option<BTreeSet<Vec<u8>>>> {
    let mut magic = [0; 4];
    match reader.read_exact(&mut magic) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let mut dependencies = BTreeSet::new();
    let magic = u32::from_be_bytes(magic);
    if let Some(slices) = universal(&mut reader, magic, None)? {
        for slice in &slices {
            let (header, commands) = read_thin(&mut reader, slice.offset, slice.size)?;
            if !slice.matches_cpu(&header) {
                return Err("Mach-O slice header differs from its declared architecture".into());
            }
            dylib_loads(&header, &commands, &mut dependencies)?;
        }
        verify_slice_extent(&mut reader, &slices)?;
    } else if thin_encoding(magic).is_some() {
        let length = reader.seek(SeekFrom::End(0))?;
        let (header, commands) = read_thin(&mut reader, 0, length)?;
        dylib_loads(&header, &commands, &mut dependencies)?;
    } else {
        return Ok(None);
    }
    Ok(Some(dependencies))
}

fn deployment_version(version: &str) -> Option<u32> {
    let (major, minor) = version.split_once('.')?;
    let (major, minor) = (major.parse::<u16>().ok()?, minor.parse::<u8>().ok()?);
    if format!("{major}.{minor}") != version {
        return None;
    }
    Some((u32::from(major) << 16) | (u32::from(minor) << 8))
}

fn read_symbol_tables(
    reader: &mut (impl Read + Seek),
    slice: &Slice,
    symtab: &[u8],
    commands_end: u64,
) -> ReadResult<(Vec<u8>, Vec<u8>)> {
    if symtab.len() != 24 {
        return Err("Invalid Mach-O symbol table command".into());
    }
    let symbols = u64::from(word(symtab, 8)?);
    let symbols_size = u64::from(word(symtab, 12)?) * 16;
    let strings = u64::from(word(symtab, 16)?);
    let strings_size = u64::from(word(symtab, 20)?);
    let symbols_end = symbols + symbols_size;
    let strings_end = strings + strings_size;
    let truncated = "Truncated Mach-O range";
    if symbols_end > slice.size || strings_end > slice.size {
        return Err(truncated.into());
    }
    if symbols < commands_end
        || strings < commands_end
        || (symbols < strings_end && strings < symbols_end)
    {
        return Err("Overlapping Mach-O symbol, string or command ranges".into());
    }
    let entries = read_range(reader, slice.offset + symbols, symbols_size, truncated)?;
    let names = read_range(reader, slice.offset + strings, strings_size, truncated)?;
    Ok((entries, names))
}

fn export_names<'a>(entries: &[u8], names: &'a [u8]) -> Result<BTreeSet<&'a [u8]>, &'static str> {
    let mut exports = BTreeSet::new();
    for symbol in entries.as_chunks::<16>().0 {
        let kind = symbol[4];
        // Match defined external nlist entries: ignore local and STAB symbols
        // and undefined externals with no common allocation.
        if kind & N_STAB != 0
            || kind & N_EXT == 0
            || (kind & N_TYPE == 0 && symbol[8..].iter().all(|&byte| byte == 0))
        {
            continue;
        }
        let name = terminated(names, word(symbol, 0)? as usize)?;
        if name.is_empty() || !exports.insert(name) {
            return Err("Empty or duplicate Mach-O export");
        }
    }
    Ok(exports)
}

fn inspect_slice(
    reader: &mut (impl Read + Seek),
    slice: &Slice,
    minimum: u32,
    install_name: &[u8],
    expected: &BTreeSet<&[u8]>,
) -> Result<(), String> {
    let (header, commands) =
        read_thin(reader, slice.offset, slice.size).map_err(|error| error.to_string())?;
    if header.width != 8
        || header.order != Order::Little
        || header.cpu != slice.cpu
        || header.subtype != slice.subtype
        || header.kind != MH_DYLIB
    {
        return Err("Expected a 64-bit Mach-O dylib matching its slice architecture".into());
    }
    // The symbol table alone is authoritative for SDK-built images. Reject an
    // image that directs symbol tools to supplement nlist with dyld data.
    if header.flags & MH_NLIST_OUTOFSYNC_WITH_DYLDINFO != 0 {
        return Err("Mach-O symbols are out of sync with dyld metadata".into());
    }
    let commands_end = header.size() as u64 + commands.len() as u64;
    let (mut platform, mut id, mut symbols) = (None, None, None);
    header.commands(&commands, |kind, command| {
        let field = match kind {
            LC_BUILD_VERSION => &mut platform,
            LC_ID_DYLIB => &mut id,
            LC_SYMTAB => &mut symbols,
            LC_VERSION_MIN_MACOSX
            | LC_VERSION_MIN_IPHONEOS
            | LC_VERSION_MIN_TVOS
            | LC_VERSION_MIN_WATCHOS => {
                return Err("Expected a single modern Mach-O build version command");
            }
            _ => return Ok(()),
        };
        if field.replace(command).is_some() {
            return Err("Duplicate Mach-O platform, install name or symbol table command");
        }
        Ok(())
    })?;
    let platform = platform.ok_or("Missing Mach-O build version")?;
    let tool_count = word(platform, 20)? as usize;
    if (platform.len() - 24) / 8 != tool_count {
        return Err("Invalid Mach-O build version command size".into());
    }
    if word(platform, 8)? != PLATFORM_MACOS || word(platform, 12)? != minimum {
        return Err("Native platform/minimum OS differs from the required macOS version".into());
    }
    let id = id.ok_or("Missing Mach-O install name")?;
    if header.dylib_name(id)? != install_name {
        return Err("Native framework install name differs".into());
    }
    let (entries, names) = read_symbol_tables(
        reader,
        slice,
        symbols.ok_or("Missing Mach-O symbol table")?,
        commands_end,
    )
    .map_err(|error| error.to_string())?;
    let actual = export_names(&entries, &names)?;
    if &actual != expected {
        let differences: Vec<_> = actual
            .symmetric_difference(expected)
            .map(|symbol| String::from_utf8_lossy(symbol))
            .collect();
        return Err(format!(
            "Native exports differ from the expected symbols: {differences:?}"
        ));
    }
    Ok(())
}

/// Verify both slices of an arm64/x86_64 universal macOS dylib.
///
/// `expected_exports` contains exact Mach-O symbol names (including any leading
/// underscores). The reader must start at the beginning of the image. Signature
/// and product-specific ABI checks belong to the caller.
pub fn verify_universal_dylib(
    mut reader: impl Read + Seek,
    minimum_macos: &OsStr,
    install_name: &OsStr,
    expected_exports: &BTreeSet<&[u8]>,
) -> Result<(), String> {
    let minimum = minimum_macos
        .to_str()
        .and_then(deployment_version)
        .ok_or("The minimum macOS version must have major.minor form")?;
    let slices = universal_pair(&mut reader, "Expected a universal Mach-O library")
        .map_err(|error| error.to_string())?;
    for slice in &slices {
        let name = slice.architecture()?;
        inspect_slice(
            &mut reader,
            slice,
            minimum,
            install_name.as_encoded_bytes(),
            expected_exports,
        )
        .map_err(|error| format!("{name}: {error}"))?;
    }
    verify_slice_extent(&mut reader, &slices).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
