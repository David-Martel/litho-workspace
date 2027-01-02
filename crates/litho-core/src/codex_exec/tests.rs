use super::*;

// Protects: read-only Codex sessions including the schema and model overrides.
// Detects: legacy flags, missing exec, argv prompts, or split paths with spaces.
// Needs: no executable, credentials or model.
// Breadcrumb: crates/litho-core/src/codex_exec.rs, CodexExec::command
#[test]
fn codex_exec_arguments_request_read_only_stdin_and_optional_schema() {
    let mut request = CodexExec {
        binary: Path::new("codex"),
        working_dir: None,
        model: None,
        skip_git_repo_check: false,
        timeout: Duration::from_secs(5),
    };
    let output = Path::new("final message");
    let plain = request.command(output, None).unwrap();
    assert_eq!(
        plain.as_std().get_args().collect::<Vec<_>>(),
        [
            "exec",
            "--ephemeral",
            "--sandbox",
            "read-only",
            "--output-last-message",
            "final message",
            "-"
        ]
    );
    request.working_dir = Some(Path::new("example project"));
    request.model = Some("example-model");
    request.skip_git_repo_check = true;
    let structured = request
        .command(output, Some(Path::new("schema.json")))
        .unwrap();
    assert_eq!(
        structured.as_std().get_args().collect::<Vec<_>>(),
        [
            "exec",
            "--ephemeral",
            "--sandbox",
            "read-only",
            "--cd",
            "example project",
            "--skip-git-repo-check",
            "--model",
            "example-model",
            "--output-schema",
            "schema.json",
            "--output-last-message",
            "final message",
            "-"
        ]
    );
}

// Protects: direct launches on Windows machines with npm command shims.
// Detects: invoking cmd.exe, selecting a missing binary, or ignoring the npm package.
// Needs: writable temporary directory on Windows x64 or Arm64.
// Breadcrumb: crates/litho-core/src/codex_exec.rs, native_command
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn codex_exec_finds_native_windows_package_without_a_shell() {
    let prefix = tempfile::tempdir().unwrap();
    let shim = prefix.path().join("codex.cmd");
    std::fs::write(&shim, "unused").unwrap();
    assert!(native_command(&shim).is_err());
    let package = if cfg!(target_arch = "x86_64") {
        "codex-win32-x64/vendor/x86_64-pc-windows-msvc"
    } else {
        "codex-win32-arm64/vendor/aarch64-pc-windows-msvc"
    };
    let exe = prefix
        .path()
        .join("node_modules/@openai/codex/node_modules/@openai")
        .join(package)
        .join("bin/codex.exe");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "unused").unwrap();
    assert_eq!(
        Path::new(native_command(&shim).unwrap().as_std().get_program()),
        exe
    );
}

// Protects: UTF-8 prompt transport, final-message provenance and prompt write deadlines.
// Detects: truncated or blocked stdin, diagnostic leaks and accepting output after failure.
// Needs: the test executable can launch itself and write temporary files.
// Breadcrumb: crates/litho-core/src/codex_exec.rs, exchange
#[tokio::test]
async fn codex_exec_transport_checks_stdin_exit_and_output() {
    const ACTION: &str = "LITHO_TEST_CODEX_CHILD";
    const FILE: &str = "LITHO_TEST_CODEX_REPLY";
    // Run this test as its own offline child so neither a shell nor a model is needed.
    if let Ok(action) = env::var(ACTION) {
        if action == "stall" {
            std::thread::sleep(Duration::from_secs(10));
            return;
        }
        let input = std::io::read_to_string(std::io::stdin()).unwrap();
        let path = env::var_os(FILE).unwrap();
        match action.as_str() {
            "echo" => std::fs::write(path, input).unwrap(),
            "missing" => println!("diagnostics only"),
            "empty" => std::fs::write(path, "  ").unwrap(),
            "fail" => {
                std::fs::write(path, "partial answer").unwrap();
                eprintln!("private transcript sentinel");
                panic!("fixture exited with an error");
            }
            _ => panic!("unknown fixture mode"),
        }
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let prompt = "日本語\n\n🚀".repeat(64 * 1024);
    for (action, expected) in [
        ("echo", None),
        ("fail", Some("codex exec failed")),
        ("missing", Some("reading Codex final message")),
        ("empty", Some("empty Codex final message")),
        ("stall", Some("timed out")),
    ] {
        let path = temp.path().join(action);
        let mut child = Command::new(env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "codex_exec::tests::codex_exec_transport_checks_stdin_exit_and_output",
                "--nocapture",
            ])
            .env(ACTION, action)
            .env(FILE, &path);
        let limit = if action == "stall" {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(15)
        };
        let result = exchange(child, &prompt, &path, limit).await;
        if let Some(message) = expected {
            let error = result.unwrap_err().to_string();
            assert!(!error.contains("private transcript sentinel"));
            assert!(error.contains(message), "{action}: {error}");
        } else {
            assert_eq!(result.unwrap(), prompt);
        }
    }
}
