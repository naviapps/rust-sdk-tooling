use std::{
    collections::BTreeSet,
    env,
    error::Error,
    ffi::OsStr,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
    str,
};

#[path = "../../../c_header.rs"]
mod c_header;

use c_header::CHeader;
use sdk_windows_pe::verify_dll;

type ReadResult<T> = Result<T, Box<dyn Error>>;

fn parse_machine(value: &OsStr) -> Result<u16, &'static str> {
    let value = value.to_str().ok_or("Invalid PE machine")?;
    u16::from_str_radix(value.strip_prefix("0x").unwrap_or(value), 16)
        .map_err(|_| "Invalid PE machine")
}

fn inspect_named_exports(
    file: &OsStr,
    machine: u16,
    static_crt: bool,
) -> ReadResult<BTreeSet<String>> {
    let mut symbols = Vec::new();
    io::stdin().read_to_end(&mut symbols)?;
    let symbols = str::from_utf8(&symbols)?;
    let expected = if symbols.is_empty() {
        Vec::new()
    } else {
        symbols
            .strip_suffix('\0')
            .ok_or("Expected NUL-terminated export names")?
            .split('\0')
            .collect()
    };
    verify_dll(Path::new(file), machine, &expected, static_crt)
}

fn inspect_c_header(
    file: &OsStr,
    machine: u16,
    prefix: &OsStr,
    static_crt: bool,
    output: &mut impl Write,
) -> ReadResult<BTreeSet<String>> {
    let prefix = c_header::identifier(prefix).ok_or("A C identifier prefix is required")?;
    let text = io::read_to_string(io::stdin())
        .map_err(|error| format!("Cannot read C header: {error}"))?;
    let header = CHeader::parse(
        &text,
        prefix,
        Some(|name| match name {
            b"_WIN32" => Some(true),
            b"__APPLE__" => Some(false),
            _ => None,
        }),
    );
    let portable = format!("{prefix}abi_version");
    if !header.functions.contains(portable.as_str()) {
        return Err(format!("Declare the public C function {portable}").into());
    }
    let portable_version = header.version(OsStr::new(&portable.to_ascii_uppercase()))?;
    let windows = format!("{prefix}windows_abi_version");
    let windows_version = if header.functions.contains(windows.as_str()) {
        Some(header.version(OsStr::new(&windows.to_ascii_uppercase()))?)
    } else {
        None
    };
    let exports: Vec<_> = header.functions.into_iter().collect();
    let imports = verify_dll(Path::new(file), machine, &exports, static_crt)?;

    // The version fields precede the exports, followed by an empty field and the imports.
    write!(output, "{portable_version}\0")?;
    if let Some(version) = windows_version {
        write!(output, "{version}")?;
    }
    output.write_all(b"\0")?;
    for name in exports {
        write!(output, "{name}\0")?;
    }
    output.write_all(b"\0")?;
    Ok(imports)
}

fn run() -> ReadResult<()> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let (arguments, static_crt) = match arguments.as_slice() {
        [arguments @ .., flag] if flag == "--require-static-crt" => (arguments, true),
        arguments => (arguments, false),
    };
    let mut output = io::stdout().lock();
    let imports = match arguments {
        [mode, file, machine, prefix] if mode == "--inspect-c-header" => inspect_c_header(
            file,
            parse_machine(machine)?,
            prefix,
            static_crt,
            &mut output,
        )?,
        [mode, ..] if mode == "--inspect-c-header" => {
            return Err("Usage: sdk-windows-pe --inspect-c-header FILE MACHINE_HEX PREFIX [--require-static-crt]".into());
        }
        [file, machine] => inspect_named_exports(file, parse_machine(machine)?, static_crt)?,
        _ => return Err("Usage: sdk-windows-pe FILE MACHINE_HEX [--require-static-crt]".into()),
    };
    for name in imports {
        write!(output, "{name}\0")?;
    }
    output.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return if error.is::<io::Error>() {
            ExitCode::FAILURE
        } else {
            ExitCode::from(2)
        };
    }
    ExitCode::SUCCESS
}
