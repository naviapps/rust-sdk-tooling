//! Read the target machine and optional-header offset of a PE image without loading it.

use std::io::{self, Read, Seek, SeekFrom};

#[cfg(feature = "msvc")]
pub mod msvc;

/// The COFF machine and the location where the optional header would begin.
pub struct ExecutableHeader {
    pub machine: u16,
    pub optional_header_offset: u64,
}

/// Read the PE signature and machine without reading or requiring the optional header.
/// The reader must start at the beginning of the image.
pub fn executable_header(mut reader: impl Read + Seek) -> io::Result<ExecutableHeader> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut dos = [0; 64];
    reader.read_exact(&mut dos)?;
    if !dos.starts_with(b"MZ") {
        return Err(invalid("Missing DOS signature"));
    }
    let pe = u64::from(u32::from_le_bytes(dos[0x3c..].try_into().unwrap()));
    if pe < dos.len() as u64 {
        return Err(invalid("Invalid PE header offset"));
    }
    reader.seek(SeekFrom::Start(pe))?;
    let mut header = [0; 6];
    reader.read_exact(&mut header)?;
    if !header.starts_with(b"PE\0\0") {
        return Err(invalid("Missing PE signature"));
    }
    // The optional header follows the four-byte signature and 20-byte COFF header.
    Ok(ExecutableHeader {
        machine: u16::from_le_bytes([header[4], header[5]]),
        optional_header_offset: pe + 24,
    })
}

/// Read the raw COFF machine from the beginning of a PE image.
pub fn executable_machine(reader: impl Read + Seek) -> io::Result<u16> {
    executable_header(reader).map(|header| header.machine)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn header_image(machine: u16) -> Vec<u8> {
        let mut image = vec![0; 256];
        image[..2].copy_from_slice(b"MZ");
        image[0x3c..0x40].copy_from_slice(&128_u32.to_le_bytes());
        image[128..132].copy_from_slice(b"PE\0\0");
        image[132..134].copy_from_slice(&machine.to_le_bytes());
        image
    }

    #[test]
    fn reads_only_the_pe_machine_header() -> io::Result<()> {
        for machine in [0x8664, 0xaa64] {
            let mut reader = io::Cursor::new(header_image(machine));
            let header = executable_header(&mut reader)?;
            assert_eq!(header.machine, machine);
            assert_eq!(header.optional_header_offset, 152);
            assert_eq!(reader.position(), 134);
        }
        Ok(())
    }

    #[test]
    fn rejects_truncated_or_unrecognized_pe_headers() {
        let image = header_image(0x8664);
        for length in [63, 128, 133] {
            assert_eq!(
                executable_machine(io::Cursor::new(&image[..length]))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::UnexpectedEof,
            );
        }
        for (position, value) in [(0, b'N'), (0x3c, 63), (128, b'N')] {
            let mut invalid = image.clone();
            invalid[position] = value;
            assert_eq!(
                executable_machine(io::Cursor::new(invalid))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData,
            );
        }
    }
}
