use crate::{Result, hash_file, is_link, regular_file_matches};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::Path,
};

#[derive(Default)]
pub(super) struct NativeOutputs {
    pub(crate) files: BTreeMap<String, String>,
    pub(crate) links: BTreeSet<String>,
}

/// Inventory native files while leaving the caller to preserve its literal link spelling.
pub(super) fn native_output_inventory(directory: &Path) -> Result<NativeOutputs> {
    let metadata = directory.symlink_metadata()?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err("Expected an ordinary native output directory".into());
    }
    let mut inventory = NativeOutputs::default();
    collect(&directory.canonicalize()?, "", &mut inventory)?;
    Ok(inventory)
}

fn collect(directory: &Path, prefix: &str, inventory: &mut NativeOutputs) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Expected a UTF-8 native output name")?;
        let path = entry.path();
        let relative = format!("{prefix}{name}");
        let metadata = path.symlink_metadata()?;
        if metadata.is_symlink() {
            inventory.links.insert(relative);
        } else if is_link(&metadata) {
            return Err("Unexpected reparse point in native outputs".into());
        } else if metadata.is_dir() {
            collect(&path, &format!("{relative}/"), inventory)?;
        } else if metadata.is_file() && regular_file_matches(&path, &path)? {
            let digest = hex::encode(hash_file(File::open(&path)?)?.1);
            inventory.files.insert(relative, digest);
        } else {
            return Err("Expected an ordinary native output file".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use tempfile::tempdir;

    fn digest(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    #[test]
    fn inventories_exact_receipt_bytes_nested_members_and_empty_directories() {
        let directory = tempdir().unwrap();
        let root = directory.path().join("win-x64");
        fs::create_dir_all(root.join("Other/empty")).unwrap();
        let receipt = b"{\"schema\":2}\r\n";
        fs::write(root.join("native-build.json"), receipt).unwrap();
        fs::write(root.join("fixture.dll"), b"native fixture").unwrap();
        fs::write(root.join("Other/notice.txt"), b"license fixture").unwrap();

        let inventory = native_output_inventory(&root).unwrap();
        assert_eq!(
            inventory.files,
            BTreeMap::from([
                ("Other/notice.txt".into(), digest(b"license fixture")),
                ("fixture.dll".into(), digest(b"native fixture")),
                ("native-build.json".into(), digest(receipt)),
            ]),
        );
        assert!(inventory.links.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn reports_links_without_visiting_the_target() {
        use std::os::unix::fs::symlink;

        let directory = tempdir().unwrap();
        let root = directory.path().join("win-arm64");
        fs::create_dir_all(&root).unwrap();
        fs::write(directory.path().join("notice.txt"), b"outside the root").unwrap();
        symlink("..", root.join("parent")).unwrap();
        symlink("absent", root.join("dangling")).unwrap();

        let inventory = native_output_inventory(&root).unwrap();
        assert!(inventory.files.is_empty());
        assert_eq!(
            inventory.links,
            BTreeSet::from(["dangling".into(), "parent".into()]),
        );
        assert!(native_output_inventory(&root.join("parent")).is_err());
    }
}
