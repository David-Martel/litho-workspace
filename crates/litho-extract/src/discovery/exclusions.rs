use super::{discover_files, source_walker};
use litho_core::config::LithoConfig;
use std::fs;
use std::path::Path;

fn write_source(root: &Path, name: &str) -> std::io::Result<()> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, "fn main() {}")
}

// Protects: source discovery when an explicit project root or ancestor has an excluded name.
// Detects: checking absolute path components and silently returning an empty project.
// Needs: a temporary project under each of several default directory exclusions.
// Breadcrumb: crates/litho-extract/src/discovery.rs, discover_files
#[test]
fn discovery_respects_the_selected_root() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let config = LithoConfig::default();
    for name in [
        "target/project",
        ".git/project",
        "node_modules/project",
        "src/build",
    ] {
        let root = temp.path().join(name);
        write_source(&root, "src/lib.rs")?;
        write_source(&root, "src/target/skip.rs")?;

        let files = discover_files(
            &root,
            &config.excluded_dirs,
            &config.excluded_extensions,
            config.max_file_size,
        );
        let paths: Vec<_> = files.iter().map(|file| &file.path).collect();
        assert_eq!(paths, [&root.join("src/lib.rs")], "root {name}");
    }
    Ok(())
}

// Protects: pruning excluded directory trees before processing their children.
// Detects: filtering only after walking, matching prefixes or excluding same-named files.
// Needs: an isolated tree with nested exclusions, sibling files and a local ignore rule.
// Breadcrumb: crates/litho-extract/src/discovery.rs, source_walker
#[test]
fn discovery_prunes_only_matching_directories() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for name in [
        "src/generated/skip.rs",
        "src/generated_more/keep.rs",
        "src/ignored.rs",
        "vendor/skip.rs",
        "generated",
    ] {
        write_source(root, name)?;
    }
    fs::write(root.join(".ignore"), "ignored.rs\n")?;

    let excluded = ["generated".to_owned(), "vendor".to_owned()];
    let mut entries: Vec<_> = source_walker(root, &excluded)
        .map(|entry| entry.unwrap().into_path())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [
            root.to_owned(),
            root.join("generated"),
            root.join("src"),
            root.join("src/generated_more"),
            root.join("src/generated_more/keep.rs"),
        ]
    );
    Ok(())
}
