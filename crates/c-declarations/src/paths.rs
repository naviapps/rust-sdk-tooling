use std::{
    fs::Metadata,
    io,
    path::{Component, Path},
};

use crate::Error;

pub(crate) fn ordinary_file(path: &Path, allow_missing: bool) -> Result<(), Error> {
    ordinary_path(path, false, allow_missing)?;
    Ok(())
}

pub(crate) fn ordinary_path(
    path: &Path,
    directory: bool,
    allow_missing: bool,
) -> Result<bool, Error> {
    let kind = if directory { "directory" } else { "file" };
    let invalid = || format!("C bindings require an ordinary {kind}: {}", path.display());
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(invalid().into());
    }

    let ancestors: Vec<_> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        let metadata = match ancestor.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return if allow_missing {
                    Ok(false)
                } else {
                    Err(invalid().into())
                };
            }
            Err(error) => return Err(error.into()),
        };
        let valid_type = if ancestor != path || directory {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        if !valid_type || is_link(&metadata) {
            return Err(invalid().into());
        }
    }
    Ok(true)
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        // Junctions and other reparse points can redirect an ordinary lookup.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}
