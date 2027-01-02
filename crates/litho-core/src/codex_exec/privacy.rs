// Protects: access to generated responses and request schemas during a Codex turn.
// Detects: shared Unix directory modes, unusable request storage or files surviving drop.
// Needs: a writable temporary filesystem, with umask 022 on Unix to expose default modes.
// Breadcrumb: crates/litho-core/src/codex_exec.rs, request_dir
#[test]
fn codex_request_storage_is_private_and_temporary() {
    let directory = super::request_dir().unwrap();
    let path = directory.path().to_owned();
    for name in ["schema.json", "response.txt"] {
        let file = path.join(name);
        std::fs::write(&file, "private").unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), "private");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }
    drop(directory);
    assert!(!path.try_exists().unwrap());
}
