use crate::prompts;
use crate::provider::{DocGenerator, DocumentSection};
use anyhow::Context;
use async_trait::async_trait;
use litho_core::codex_exec::{self as cli_transport, CodexExec};
use litho_core::env::LithoEnv;
use litho_core::types::ExtractedCodebase;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A [`DocGenerator`] that delegates to the `codex exec` CLI tool.
pub struct CodexExecGenerator {
    /// Codex model identifier (e.g. `"o3"`, `"o4-mini"`).
    pub model: String,
    /// Only read-only sessions are supported for documentation requests.
    pub sandbox: String,
    /// Optional override for the `codex` binary path.
    pub binary_path: Option<PathBuf>,
}

impl Default for CodexExecGenerator {
    fn default() -> Self {
        Self {
            model: LithoEnv::codex_model().unwrap_or_default(),
            sandbox: "read-only".into(),
            binary_path: None,
        }
    }
}

impl CodexExecGenerator {
    /// Resolve the `codex` binary path.
    fn resolve_binary(&self) -> anyhow::Result<PathBuf> {
        self.binary_path
            .clone()
            .map_or_else(cli_transport::resolve_binary, Ok)
    }
}

#[async_trait]
impl DocGenerator for CodexExecGenerator {
    async fn validate_readiness(&self) -> anyhow::Result<()> {
        let bin = self.resolve_binary()?;
        let mut command = cli_transport::native_command(&bin)?;
        let output = tokio::time::timeout(
            Duration::from_secs(10),
            command.kill_on_drop(true).arg("--version").output(),
        )
        .await
        .context("codex --version timed out")?
        .with_context(|| format!("codex binary not found or not executable at {bin:?}"))?;

        if !output.status.success() {
            anyhow::bail!("codex --version failed with exit {}", output.status);
        }

        Ok(())
    }

    async fn generate(
        &self,
        extracted: &ExtractedCodebase,
        project_path: &Path,
        output_path: &Path,
    ) -> anyhow::Result<Vec<DocumentSection>> {
        anyhow::ensure!(
            self.sandbox == "read-only",
            "codex exec requires a read-only sandbox"
        );
        let bin = self.resolve_binary()?;
        let prompt = prompts::build_prompt_with_optional_qmd(extracted, "full", project_path);
        let request = CodexExec {
            binary: &bin,
            working_dir: Some(project_path),
            model: Some(&self.model),
            skip_git_repo_check: false,
            timeout: Duration::from_secs(120),
        };
        let content = request.run(&prompt, None).await?;
        tokio::fs::write(output_path.join("codex-output.md"), &content)
            .await
            .context("saving Codex documentation")?;

        Ok(vec![documentation_section(content)])
    }
}

/// A [`DocGenerator`] that calls the `codex` library directly.
#[cfg(feature = "codex-lib")]
pub struct CodexLibGenerator {
    /// Codex model identifier.
    pub model: String,
}

#[cfg(feature = "codex-lib")]
impl Default for CodexLibGenerator {
    fn default() -> Self {
        Self {
            model: LithoEnv::codex_model().unwrap_or_default(),
        }
    }
}

#[cfg(feature = "codex-lib")]
#[async_trait]
impl DocGenerator for CodexLibGenerator {
    async fn validate_readiness(&self) -> anyhow::Result<()> {
        // Since we are linked against the library, we are "ready" if we can initialize config.
        // We'll do a lightweight check by attempting to find codex home.
        codex_core::config::find_codex_home()
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("Failed to initialize codex library environment: {}", e))
    }

    async fn generate(
        &self,
        extracted: &ExtractedCodebase,
        project_path: &Path,
        output_path: &Path,
    ) -> anyhow::Result<Vec<DocumentSection>> {
        let prompt = prompts::build_prompt_with_optional_qmd(extracted, "full", project_path);
        let output_file = output_path.join("codex-output.md");
        let model = self.model.clone();
        let project_path = project_path.to_path_buf();
        let output_file_for_task = output_file.clone();

        // codex_exec::run_main uses non-Send types internally (dyn EventProcessor,
        // dyn PullProgressReporter), so we cannot .await it inside an async_trait
        // method (which requires Send futures). Work around this by running it on
        // a dedicated single-threaded runtime inside spawn_blocking.
        tokio::task::spawn_blocking(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| anyhow::anyhow!("Failed to create tokio runtime: {}", e))?;

            let local = tokio::task::LocalSet::new();
            local.block_on(&rt, async {
                let cli = codex_exec::Cli {
                    command: None,
                    images: vec![],
                    model: Some(model),
                    oss: false,
                    oss_provider: None,
                    sandbox_mode: Some(codex_utils_cli::SandboxModeCliArg::WorkspaceWrite),
                    config_profile: None,
                    full_auto: true,
                    dangerously_bypass_approvals_and_sandbox: false,
                    cwd: Some(project_path),
                    skip_git_repo_check: true,
                    add_dir: vec![],
                    ephemeral: true,
                    output_schema: None,
                    config_overrides: Default::default(),
                    color: codex_exec::Color::Auto,
                    json: false,
                    last_message_file: Some(output_file_for_task),
                    prompt: Some(prompt),
                };

                codex_exec::run_main(cli, None).await
            })
        })
        .await
        .map_err(|e| anyhow::anyhow!("Codex library thread panicked: {}", e))??;

        let content = std::fs::read_to_string(&output_file)
            .context("Failed to read documentation output from library call")?;

        Ok(vec![documentation_section(content)])
    }
}

/// Generate documentation using the build's default provider.
///
/// Uses the embedded library when enabled and the installed CLI otherwise.
/// The current directory is the project root.
pub async fn generate(
    extracted: &ExtractedCodebase,
    output_path: &Path,
) -> anyhow::Result<Vec<DocumentSection>> {
    #[cfg(feature = "codex-lib")]
    let generator = CodexLibGenerator::default();
    #[cfg(not(feature = "codex-lib"))]
    let generator = CodexExecGenerator::default();
    let project_path = Path::new(".");
    generator
        .generate(extracted, project_path, output_path)
        .await
        .with_context(|| format!("generating documentation in {}", output_path.display()))
}

fn documentation_section(content: String) -> DocumentSection {
    DocumentSection {
        title: "Architecture Documentation".into(),
        content,
        filename: "codex-output.md".into(),
    }
}

// Protects: the Codex section metadata names the agreed output file.
// Detects: returning the proposed architecture.md name instead of codex-output.md.
// Needs: a synthetic Markdown response, without a provider or filesystem.
// Breadcrumb: crates/litho-codex/src/exec.rs, documentation_section
#[test]
fn section_names_the_written_artifact() {
    let section = documentation_section("# Overview".into());
    assert_eq!(section.filename, "codex-output.md");
    assert_eq!(section.content, "# Overview");
}
