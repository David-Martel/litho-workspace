use anyhow::{Context, Result, ensure};
use litho_codex::provider::DocumentSection;
use std::path::Path;

pub(super) fn verify(root: &Path, sections: &[DocumentSection]) -> Result<()> {
    ensure!(!sections.is_empty(), "provider returned no documentation");
    for section in sections {
        let path = root.join(&section.filename);
        ensure!(
            !section.content.trim().is_empty(),
            "empty documentation for {}",
            path.display()
        );
        ensure!(
            section.content.lines().any(|line| line
                .trim_start()
                .strip_prefix("## ")
                .is_some_and(|title| !title.trim().is_empty())),
            "expected a Markdown section heading in {}",
            path.display()
        );
        let bytes = std::fs::read(&path)
            .with_context(|| format!("reading generated file {}", path.display()))?;
        ensure!(
            bytes == section.content.as_bytes(),
            "generated file differs from provider response: {}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Protects: generate reports success only for matching, nonempty files.
    // Detects: missing, stale, blank or plan-only output and empty results.
    // Needs: a temporary directory and synthetic provider sections.
    // Breadcrumb: crates/litho-cli/src/generated_files.rs, verify
    #[test]
    fn require_matching_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sections = [DocumentSection {
            title: "Overview".into(),
            filename: "codex-output.md".into(),
            content: "## Overview\nCurrent".into(),
        }];
        let path = root.join(&sections[0].filename);
        assert!(verify(root, &sections).is_err());
        std::fs::write(&path, "## Overview\nCurrent").unwrap();
        verify(root, &sections).unwrap();
        std::fs::write(&path, "## Overview\nEarlier").unwrap();
        assert!(verify(root, &sections).is_err());
        sections[0].content = "I will start by reading src/lib.rs.".into();
        std::fs::write(&path, &sections[0].content).unwrap();
        assert!(verify(root, &sections).is_err());
        sections[0].content = "  ".into();
        std::fs::write(path, "  ").unwrap();
        assert!(verify(root, &sections).is_err());
        assert!(verify(root, &[]).is_err());
    }
}
