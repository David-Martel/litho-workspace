use super::{DocumentationManifest, PathBuf, detect_changes, fs, git_output, run_git, tempdir};
use tempfile::TempDir;

fn committed_baseline() -> (TempDir, DocumentationManifest) {
    let temp = tempdir().expect("create temporary repository");
    let root = temp.path();
    run_git(root, &["init"]);
    run_git(root, &["config", "user.email", "litho@test.local"]);
    run_git(root, &["config", "user.name", "Litho Test"]);

    // A single edit stays below the 30% full rebuild threshold.
    let mut manifest = DocumentationManifest::new(root.to_path_buf());
    for file in ["a.rs", "b.rs", "c.rs", "d.rs"] {
        fs::write(root.join(file), "fn initial() {}\n").expect("write tracked file");
        manifest
            .file_hashes
            .insert(PathBuf::from(file), "hash".into());
    }
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-m", "baseline"]);
    manifest.git_commit = Some(git_output(root, &["rev-parse", "HEAD"]));
    (temp, manifest)
}

// Protects: a full generation when the manifest lacks a usable commit.
// Detects: treating an omitted revision or Git's implicit HEAD in ..HEAD as a match.
// Needs: Git on PATH and a writable temporary repository with a valid HEAD.
// Breadcrumb: crates/litho-generator/src/integrations/change_detector.rs, ChangeSet::can_skip_generation
#[tokio::test]
async fn missing_manifest_commit_requires_generation() {
    let (temp, mut manifest) = committed_baseline();
    for baseline in [None, Some(String::new()), Some("  ".to_owned())] {
        manifest.git_commit = baseline;
        let changes = detect_changes(temp.path(), &manifest).await.unwrap();
        assert!(changes.is_empty());
        assert!(changes.full_rebuild_needed, "{:?}", manifest.git_commit);
        assert!(!changes.can_skip_generation());
    }
}

// Protects: a full generation after the recorded commit disappears.
// Detects: silently skipping a rebuild when Git cannot resolve the baseline.
// Needs: Git on PATH and a writable temporary repository with a valid HEAD.
// Breadcrumb: crates/litho-generator/src/integrations/change_detector.rs, ChangeSet::can_skip_generation
#[tokio::test]
async fn unknown_manifest_commit_requires_generation() {
    let (temp, mut manifest) = committed_baseline();
    manifest.git_commit = Some("missing-baseline".into());
    let changes = detect_changes(temp.path(), &manifest).await.unwrap();
    assert!(changes.is_empty());
    assert!(changes.full_rebuild_needed);
    assert!(!changes.can_skip_generation());
}

// Protects: skipping an unchanged baseline and regenerating after a small edit.
// Detects: always running generation or skipping all changes below the threshold.
// Needs: Git on PATH and a writable temporary repository with four tracked files.
// Breadcrumb: crates/litho-generator/src/integrations/change_detector.rs, ChangeSet::can_skip_generation
#[tokio::test]
async fn valid_baseline_skips_only_until_a_file_changes() {
    let (temp, manifest) = committed_baseline();
    let root = temp.path();
    let unchanged = detect_changes(root, &manifest).await.unwrap();
    assert!(unchanged.can_skip_generation());

    fs::write(root.join("a.rs"), "fn updated() {}\n").expect("edit tracked file");
    run_git(root, &["add", "a.rs"]);
    run_git(root, &["commit", "-m", "edit one file"]);
    let changed = detect_changes(root, &manifest).await.unwrap();
    assert_eq!(changed.changed_files, [PathBuf::from("a.rs")]);
    assert!(!changed.full_rebuild_needed);
    assert!(!changed.can_skip_generation());
}
