//! Read-only Codex CLI transport shared by extraction and documentation generation.

use crate::LithoEnv;
use anyhow::{Context, Result, ensure};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Resolve the native executable without executing npm's shell wrappers.
///
/// # Errors
/// Returns an error if no binary or explicit override is available.
pub fn resolve_binary() -> Result<PathBuf> {
    if let Some(path) = LithoEnv::codex_bin().filter(|p| !p.as_os_str().is_empty()) {
        return Ok(path);
    }

    let sibling = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned));
    let path = env::var_os("PATH").unwrap_or_default();
    for dir in sibling.into_iter().chain(env::split_paths(&path)) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(if cfg!(windows) { "codex.exe" } else { "codex" });
        if candidate.is_file() {
            return Ok(candidate);
        }
        #[cfg(windows)]
        if let Some(binary) = npm_binary(&dir) {
            return Ok(binary);
        }
    }
    anyhow::bail!("codex binary not found. Set CODEX_BINARY_PATH to the native executable")
}

#[cfg(windows)]
fn npm_binary(prefix: &Path) -> Option<PathBuf> {
    let (package, target) = match env::consts::ARCH {
        "x86_64" => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
        "aarch64" => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
        _ => return None,
    };
    let vendor = prefix
        .join("node_modules/@openai/codex/node_modules/@openai")
        .join(package)
        .join("vendor")
        .join(target);
    ["bin/codex.exe", "codex/codex.exe"]
        .into_iter()
        .map(|path| vendor.join(path))
        .find(|path| path.is_file())
}

/// Select the executable for a direct process launch.
///
/// # Errors
/// Rejects Windows shell scripts without a corresponding native npm binary.
pub fn native_command(binary: &Path) -> Result<Command> {
    #[cfg(windows)]
    if binary
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["cmd", "bat", "ps1"]
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
        })
    {
        let native = binary
            .parent()
            .and_then(npm_binary)
            .context("Set CODEX_BINARY_PATH to a native codex.exe instead of a shell wrapper")?;
        return Ok(Command::new(native));
    }
    Ok(Command::new(binary))
}

/// Options for a single ephemeral, read-only Codex session.
pub struct CodexExec<'a> {
    pub binary: &'a Path,
    pub working_dir: Option<&'a Path>,
    pub model: Option<&'a str>,
    pub skip_git_repo_check: bool,
    pub timeout: Duration,
}

impl CodexExec<'_> {
    fn command(&self, output: &Path, schema: Option<&Path>) -> Result<Command> {
        let mut cmd = native_command(self.binary)?;
        cmd.args(["exec", "--ephemeral", "--sandbox", "read-only"]);
        if let Some(dir) = self.working_dir {
            cmd.arg("--cd").arg(dir);
        }
        if self.skip_git_repo_check {
            cmd.arg("--skip-git-repo-check");
        }
        if let Some(model) = self.model.filter(|s| !s.trim().is_empty()) {
            cmd.arg("--model").arg(model);
        }
        if let Some(path) = schema {
            cmd.arg("--output-schema").arg(path);
        }
        cmd.arg("--output-last-message").arg(output).arg("-");
        Ok(cmd)
    }

    /// Send UTF-8 via stdin and read only this invocation's final message.
    ///
    /// # Errors
    /// Fails on timeout, I/O failure, nonzero exit or missing/empty output.
    pub async fn run(&self, prompt: &str, schema: Option<&[u8]>) -> Result<String> {
        let dir = request_dir().context("creating Codex request directory")?;
        let output = dir.path().join("response.txt");
        let schema_path = dir.path().join("schema.json");
        if let Some(bytes) = schema {
            tokio::fs::write(&schema_path, bytes)
                .await
                .context("writing Codex schema")?;
        }
        let cmd = self.command(&output, schema.map(|_| schema_path.as_path()))?;
        exchange(cmd, prompt, &output, self.timeout).await
    }
}

fn request_dir() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("litho-codex-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

async fn exchange(
    mut command: Command,
    prompt: &str,
    path: &Path,
    limit: Duration,
) -> Result<String> {
    tokio::time::timeout(limit, async {
        let mut child = command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            // Codex diagnostics can include the prompt and source excerpts.
            .stderr(Stdio::null())
            .spawn()
            .context("failed to start codex exec")?;
        let mut stdin = child.stdin.take().context("missing Codex stdin pipe")?;
        // Send EOF before waiting. Prefer the exit status if the child closed the pipe.
        let written = stdin.write_all(prompt.as_bytes()).await;
        drop(stdin);
        let status = child.wait().await.context("waiting for codex exec")?;
        ensure!(status.success(), "codex exec failed ({status})");
        written.context("writing Codex prompt")?;
        let content = tokio::fs::read_to_string(path)
            .await
            .context("reading Codex final message")?;
        ensure!(!content.trim().is_empty(), "empty Codex final message");
        Ok(content)
    })
    .await
    .with_context(|| format!("codex exec timed out after {limit:?}"))?
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod privacy;
