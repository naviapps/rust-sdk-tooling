//! Read ordinary files from an exact local Git commit.

use crate::{
    Result,
    git_build::{tree_name, tree_records},
    git_checkout::{
        batch_blob_header, batch_input, committed_command, is_commit_id, take_batch_blob,
    },
    inspection::capture_git_limited,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::Path,
};

const INVENTORY_LIMIT: u64 = 4 * 1024 * 1024;
const BATCH_LIMIT: usize = 32 * 1024 * 1024;

/// The files to retain, using literal, portable UTF-8 paths relative to the repository.
pub struct Selection<'a> {
    /// Each named file must exist in the commit.
    pub required: BTreeSet<&'a str>,
    /// Also retain files below this directory, if supplied.
    pub source_tree: Option<&'a str>,
    /// The selected files that may have the Git executable bit set.
    pub executable: BTreeSet<&'a str>,
    /// The allowed byte length of each selected file.
    pub blob_sizes: RangeInclusive<usize>,
}

struct Blob<'a> {
    name: &'a str,
    oid: &'a str,
    size: usize,
}

/// Resolve HEAD to a full, lowercase 40-character commit ID using the supplied Git executable.
pub fn head_revision(git: &Path, repository: &Path) -> Result<String> {
    resolve_commit(git, repository, "HEAD")
}

fn resolve_commit(git: &Path, repository: &Path, name: &str) -> Result<String> {
    let mut command = committed_command(git, repository);
    command.args([
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{name}^{{commit}}"),
    ]);
    let output = capture_git_limited(command, "Git source revision", None, 42)?;
    let revision = std::str::from_utf8(&output)?.trim_end_matches(['\r', '\n']);
    if !is_commit_id(revision) {
        return Err("Expected an exact committed Git revision".into());
    }
    Ok(revision.to_owned())
}

/// Return raw file bytes from a full, lowercase 40-character commit ID in a local repository.
///
/// The inventory is limited to 4 MiB and the blob batch, including framing, to 32 MiB.
/// Git reads local objects without contacting a remote or inspecting the working copy.
pub fn read(
    git: &Path,
    repository: &Path,
    revision: &str,
    selection: Selection<'_>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if !is_commit_id(revision) || resolve_commit(git, repository, revision)? != revision {
        return Err("Expected an exact committed Git revision".into());
    }
    for name in selection
        .required
        .iter()
        .copied()
        .chain(selection.source_tree)
    {
        validate_path(name)?;
    }
    if selection.required.is_empty() && selection.source_tree.is_none() {
        return Ok(BTreeMap::new());
    }
    let mut command = committed_command(git, repository);
    command
        .args(["ls-tree", "-rlz", "--full-tree", revision, "--"])
        .args(&selection.required)
        .args(selection.source_tree);
    let listing = capture_git_limited(command, "Git source inventory", None, INVENTORY_LIMIT)?;
    let blobs = selected_blobs(&listing, selection)?;
    if blobs.is_empty() {
        return Ok(BTreeMap::new());
    }

    // Request object IDs only after admitting the complete inventory and all sizes.
    let limit = batch_limit(&blobs)?;
    let input = batch_input(blobs.iter().map(|blob| blob.oid));
    let mut command = committed_command(git, repository);
    command.args(["cat-file", "--batch"]);
    let packed = capture_git_limited(command, "Git source bytes", Some(input), limit)?;
    decode_batch(&packed, &blobs)
}

fn validate_path(name: &str) -> Result<()> {
    if tree_name(Path::new(name))? != name {
        return Err("Unsafe relative Git source path".into());
    }
    Ok(())
}

fn selected_blobs<'a>(listing: &'a [u8], mut selection: Selection<'_>) -> Result<Vec<Blob<'a>>> {
    let unexpected = "Git returned an unexpected source file inventory";
    if !listing.is_empty()
        && (listing.first() == Some(&0)
            || listing.last() != Some(&0)
            || listing.windows(2).any(|bytes| bytes == [0, 0]))
    {
        return Err(unexpected.into());
    }
    let mut blobs = BTreeMap::new();
    for record in tree_records(listing) {
        let (metadata, name) = record?;
        validate_path(name)?;
        let in_source_tree = selection.source_tree.is_some_and(|tree| {
            name.strip_prefix(tree)
                .is_some_and(|suffix| suffix.starts_with('/'))
        });
        let invalid = || format!("Expected a bounded ordinary Git source file: {name}");
        if selection.source_tree == Some(name) {
            return Err(invalid().into());
        }
        if !selection.required.remove(name) && !in_source_tree {
            return Err(unexpected.into());
        }
        let mut fields = metadata.split_ascii_whitespace();
        let (Some(mode), Some("blob"), Some(oid), Some(size), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(invalid().into());
        };
        if (mode != "100644" && !(mode == "100755" && selection.executable.contains(name)))
            || !is_commit_id(oid)
        {
            return Err(invalid().into());
        }
        let size = size
            .parse::<usize>()
            .ok()
            .filter(|size| selection.blob_sizes.contains(size))
            .ok_or_else(invalid)?;
        if blobs.insert(name, Blob { name, oid, size }).is_some() {
            return Err(unexpected.into());
        }
    }
    if let Some(name) = selection.required.first() {
        return Err(format!("Expected a bounded ordinary Git source file: {name}").into());
    }
    Ok(blobs.into_values().collect())
}

fn batch_limit(blobs: &[Blob<'_>]) -> Result<u64> {
    let over_limit = "Selected Git files exceed the blob batch size limit";
    let mut total = 0usize;
    for &Blob { oid, size, .. } in blobs {
        total = total
            .checked_add(batch_blob_header(oid, size).len() + 1)
            .and_then(|total| total.checked_add(size))
            .filter(|total| *total <= BATCH_LIMIT)
            .ok_or(over_limit)?;
    }
    Ok(total as u64)
}

fn decode_batch(mut packed: &[u8], blobs: &[Blob<'_>]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for &Blob { name, oid, size } in blobs {
        let bytes = take_batch_blob(&mut packed, oid, size)
            .ok_or_else(|| format!("Git did not return the expected source blob: {name}"))?;
        files.insert(name.to_owned(), bytes.to_vec());
    }
    if !packed.is_empty() {
        return Err("Git returned unexpected extra source data".into());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incomplete_wrong_and_trailing_batch_data() {
        let oid = "a".repeat(40);
        let blobs = [Blob {
            name: "binary",
            oid: &oid,
            size: 2,
        }];
        for invalid in [
            format!("{oid} blob 2\n\0\n"),
            format!("{oid} blob 3\n\0\n\n"),
            format!("{oid} blob 2\n\0\n\nextra"),
            format!("{} blob 2\n\0\n\n", "b".repeat(40)),
        ] {
            assert!(decode_batch(invalid.as_bytes(), &blobs).is_err());
        }
        let valid = format!("{oid} blob 2\n\0\n\n");
        assert_eq!(
            decode_batch(valid.as_bytes(), &blobs).unwrap()["binary"],
            b"\0\n"
        );
        assert_eq!(batch_limit(&blobs).unwrap(), valid.len() as u64);
    }

    #[test]
    fn limits_the_total_blob_batch_before_requesting_contents() {
        let blobs = ["first", "second"].map(|name| Blob {
            name,
            oid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            size: BATCH_LIMIT / 2,
        });
        assert!(batch_limit(&blobs[..1]).is_ok());
        assert!(batch_limit(&blobs).is_err());
    }
}
