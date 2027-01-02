use super::{git_output, isolated_git, tempdir};

// Protects: the caller's worktree, index and configuration during pre-push tests.
// Detects: inheriting a repository selector even when the test changes directory.
// Needs: Git on PATH and a writable temporary directory.
// Breadcrumb: crates/litho-generator/src/integrations/change_detector.rs, isolated_git
#[test]
fn git_fixture_clears_repository_local_environment() {
    let temp = tempdir().unwrap();
    let command = isolated_git(temp.path(), &["init"]);
    // Ask Git for the complete set so new repository variables cannot slip through.
    let names = git_output(temp.path(), &["rev-parse", "--local-env-vars"]);
    assert!(names.lines().any(|name| name == "GIT_DIR"));
    for name in names.lines() {
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == name && value.is_none()),
            "fixture inherits {name}"
        );
    }
}
