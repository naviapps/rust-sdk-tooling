use sdk_cargo_registry::committed_git::{Selection, head_revision, read};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[path = "support/git_consumer.rs"]
mod fixture;
use fixture::{commit, git, head, init, write};

fn selection<const N: usize>(required: [&str; N]) -> Selection<'_> {
    Selection {
        required: BTreeSet::from(required),
        source_tree: None,
        executable: BTreeSet::new(),
        blob_sizes: 0..=usize::MAX,
    }
}

#[test]
fn captures_literal_paths_and_binary_bytes_each_time_at_the_requested_commit() {
    let temp = tempfile::tempdir().unwrap();
    let root = init(&temp.path().join("source"));
    let binary = b"notice\0\xff\r\n";
    write(&root, "src/bin [1].txt", binary);
    write(&root, "src/empty", b"");
    write(&root, "README.md", b"first");
    write(&root, "src-other/ignore", b"ignored");
    commit(&root);
    let git_path = Path::new("git");
    let first = head_revision(git_path, &root).unwrap();
    assert_eq!(first, head(&root));

    let selected = || Selection {
        source_tree: Some("src"),
        ..selection(["README.md", "src/bin [1].txt"])
    };
    let original = BTreeMap::from([
        ("README.md".to_owned(), b"first".to_vec()),
        ("src/bin [1].txt".to_owned(), binary.to_vec()),
        ("src/empty".to_owned(), Vec::new()),
    ]);
    assert_eq!(read(git_path, &root, &first, selected()).unwrap(), original);

    write(&root, "README.md", b"second");
    commit(&root);
    let second = head_revision(git_path, &root).unwrap();
    write(&root, "README.md", b"dirty");
    assert_eq!(read(git_path, &root, &first, selected()).unwrap(), original);
    assert_eq!(
        read(git_path, &root, &second, selected()).unwrap()["README.md"],
        b"second"
    );
    assert_eq!(
        read(git_path, &root, &first, selection(["src/bin [1].txt"])).unwrap()["src/bin [1].txt"],
        binary
    );
    assert!(
        read(git_path, &root, &first, selection([]))
            .unwrap()
            .is_empty()
    );
    assert!(read(git_path, &root, "HEAD", selected()).is_err());
    git(&root, ["tag", "-a", "annotated", "-m", "Fixture", &first]);
    let tag = git(&root, ["rev-parse", "annotated"]);
    assert!(read(git_path, &root, &tag, selected()).is_err());
}

#[test]
fn enforces_required_paths_modes_and_sizes() {
    let temp = tempfile::tempdir().unwrap();
    let root = init(&temp.path().join("source"));
    write(&root, "src/plain", b"plain");
    write(&root, "src/program", b"executable");
    commit(&root);
    let previous = head(&root);
    let oid = git(&root, ["rev-parse", "HEAD:src/plain"]);
    for (mode, oid, path) in [
        ("100755", oid.as_str(), "src/program"),
        ("120000", oid.as_str(), "src/link"),
        ("160000", previous.as_str(), "src/submodule"),
    ] {
        git(
            &root,
            [
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{oid},{path}"),
            ],
        );
    }
    git(&root, ["commit", "--quiet", "-m", "Modes"]);
    let revision = head(&root);
    let git_path = Path::new("git");

    for name in ["src/missing", "src/program", "src/link", "src/submodule"] {
        let error = read(git_path, &root, &revision, selection([name])).unwrap_err();
        assert!(error.to_string().contains(name), "{error}");
    }
    let allowed = Selection {
        executable: BTreeSet::from(["src/program"]),
        ..selection(["src/program"])
    };
    assert_eq!(
        read(git_path, &root, &revision, allowed).unwrap()["src/program"],
        b"plain"
    );
    let too_small = Selection {
        blob_sizes: 1..=4,
        ..selection(["src/plain"])
    };
    assert!(read(git_path, &root, &revision, too_small).is_err());
}
