use crate::authority::{ActionProposal, ConfirmFn, PermissionLevel};
use crate::memory::BrainStore;
use crate::providers::redact_sensitive_text;
use anyhow::{bail, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct ProjectScanReport {
    pub path: String,
    pub project_type: String,
    pub total_files: usize,
    pub extension_counts: BTreeMap<String, usize>,
    pub key_manifests: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CodeContextSnippet {
    pub file: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestRunResult {
    pub runner: String,
    pub succeeded: bool,
    pub exit_code: Option<i32>,
    pub output_preview: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitDiffReport {
    pub staged: bool,
    pub stat: String,
    pub redacted_diff: String,
    pub redactions: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectAdviceCheck {
    pub project_type: String,
    pub manifests: Vec<String>,
    pub warnings: Vec<String>,
    pub compatible_notes: Vec<String>,
}

fn should_skip_dir(name: &str) -> bool {
    matches!(
        name,
        "target" | "node_modules" | ".git" | "build" | "dist" | "__pycache__" | ".idea" | ".gradle"
    )
}

pub fn scan_project(project_path: &Path) -> Result<ProjectScanReport> {
    if !project_path.is_dir() {
        bail!("Project path does not exist: {}", project_path.display());
    }

    let mut manifests = Vec::new();
    for m in [
        "Cargo.toml",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "package.json",
        "pyproject.toml",
        "requirements.txt",
    ] {
        if project_path.join(m).exists() {
            manifests.push(m.to_string());
        }
    }

    let project_type = if manifests.iter().any(|m| m == "Cargo.toml") {
        "Rust"
    } else if manifests
        .iter()
        .any(|m| m == "pom.xml" || m.starts_with("build.gradle"))
    {
        "Java"
    } else if manifests.iter().any(|m| m == "package.json") {
        "Node/JS"
    } else if manifests.iter().any(|m| m == "pyproject.toml" || m == "requirements.txt") {
        "Python"
    } else {
        "Generic"
    }
    .to_string();

    let mut total_files = 0usize;
    let mut ext_counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in WalkDir::new(project_path)
        .follow_links(false)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| !should_skip_dir(&e.file_name().to_string_lossy()))
        .flatten()
    {
        if entry.file_type().is_file() {
            total_files += 1;
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_else(|| "(no_ext)".to_string());
            *ext_counts.entry(ext).or_insert(0) += 1;
        }
    }

    Ok(ProjectScanReport {
        path: project_path.to_string_lossy().to_string(),
        project_type,
        total_files,
        extension_counts: ext_counts,
        key_manifests: manifests,
    })
}

/// Collects compact, secret-redacted code snippets matching query keywords for local/cloud coding help.
pub fn collect_code_context(
    project_path: &Path,
    query: &str,
    max_bytes: usize,
) -> Result<Vec<CodeContextSnippet>> {
    if !project_path.is_dir() {
        bail!("Project path does not exist: {}", project_path.display());
    }
    let terms: Vec<String> = query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 2)
        .map(ToString::to_string)
        .collect();

    let mut snippets = Vec::new();
    let mut used_bytes = 0usize;

    for entry in WalkDir::new(project_path)
        .follow_links(false)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| !should_skip_dir(&e.file_name().to_string_lossy()))
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if fname.starts_with(".env") || fname.ends_with(".key") || fname.ends_with(".pem") {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .unwrap_or_default();
        if !matches!(
            ext.as_str(),
            "rs" | "java" | "py" | "js" | "ts" | "toml" | "json" | "md" | "sql"
        ) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(path) else {
            continue;
        };
        let hay = format!("{} {}", fname, raw.to_lowercase());
        if !terms.is_empty() && !terms.iter().any(|t| hay.contains(t)) {
            continue;
        }
        let (clean, _) = redact_sensitive_text(&raw);
        let take = clean.chars().take(1200).collect::<String>();
        let rel = path
            .strip_prefix(project_path)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        used_bytes += take.len();
        snippets.push(CodeContextSnippet {
            file: rel,
            content: take,
        });
        if used_bytes >= max_bytes || snippets.len() >= 5 {
            break;
        }
    }

    Ok(snippets)
}

/// Creates an isolated Git branch + worktree so experimental changes never damage the main tree.
pub fn create_isolated_worktree(
    store: &BrainStore,
    repo_path: &Path,
    branch_name: &str,
    worktree_dir: &Path,
    confirm: ConfirmFn<'_>,
) -> Result<String> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` first.");
    }
    let clean_branch = branch_name.trim();
    if clean_branch.is_empty()
        || !clean_branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'))
    {
        bail!("Invalid branch name '{}'.", branch_name);
    }

    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "git_worktree_add".into(),
        target: worktree_dir.to_string_lossy().to_string(),
        details: format!(
            "Create branch '{}' and isolated worktree from {}",
            clean_branch,
            repo_path.display()
        ),
    };
    if !confirm(&proposal) {
        bail!("Worktree creation cancelled by user.");
    }

    let output = Command::new("git")
        .args([
            "-C",
            &repo_path.to_string_lossy(),
            "worktree",
            "add",
            "-b",
            clean_branch,
            &worktree_dir.to_string_lossy(),
        ])
        .output()?;
    if !output.status.success() {
        bail!(
            "git worktree add failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(format!(
        "Created isolated worktree '{}' on branch '{}'.",
        worktree_dir.display(),
        clean_branch
    ))
}

/// Runs only allowlisted project test runners detected from manifest files.
pub fn run_project_tests(
    store: &BrainStore,
    project_path: &Path,
    confirm: ConfirmFn<'_>,
) -> Result<TestRunResult> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` first.");
    }
    let (program, args, runner_label): (&str, Vec<&str>, &str) = if project_path.join("Cargo.toml").exists() {
        ("cargo", vec!["test"], "cargo test")
    } else if project_path.join("pom.xml").exists() {
        ("mvn", vec!["test"], "mvn test")
    } else if project_path.join("pyproject.toml").exists() {
        ("pytest", vec![], "pytest")
    } else if project_path.join("package.json").exists() {
        ("npm", vec!["test"], "npm test")
    } else {
        bail!("No supported manifest (Cargo.toml, pom.xml, pyproject.toml, package.json) found.");
    };

    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "run_project_tests".into(),
        target: project_path.to_string_lossy().to_string(),
        details: format!("Run `{}` inside project directory", runner_label),
    };
    if !confirm(&proposal) {
        bail!("Test run cancelled by user.");
    }

    let output = Command::new(program)
        .args(&args)
        .current_dir(project_path)
        .output()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let preview: String = combined.chars().rev().take(1200).collect::<String>().chars().rev().collect();

    Ok(TestRunResult {
        runner: runner_label.to_string(),
        succeeded: output.status.success(),
        exit_code: output.status.code(),
        output_preview: preview.trim().to_string(),
    })
}

/// Captures `git diff --stat` and a secret-redacted diff patch (excluding `.env`, `.key`, `.pem`).
pub fn git_diff_summary(repo_path: &Path, staged: bool) -> Result<GitDiffReport> {
    if !repo_path.is_dir() {
        bail!("Repository path does not exist: {}", repo_path.display());
    }
    let mut stat_args = vec!["-C", "", "diff", "--stat"];
    let repo_str = repo_path.to_string_lossy().to_string();
    stat_args[1] = &repo_str;
    if staged {
        stat_args.push("--cached");
    }
    stat_args.extend(["--", ".", ":(exclude).env*", ":(exclude)*.key", ":(exclude)*.pem"]);

    let stat_out = Command::new("git").args(&stat_args).output()?;
    if !stat_out.status.success() {
        bail!(
            "git diff --stat failed: {}",
            String::from_utf8_lossy(&stat_out.stderr).trim()
        );
    }

    let mut diff_args = vec!["-C", &repo_str, "diff"];
    if staged {
        diff_args.push("--cached");
    }
    diff_args.extend(["--", ".", ":(exclude).env*", ":(exclude)*.key", ":(exclude)*.pem"]);
    let diff_out = Command::new("git").args(&diff_args).output()?;
    let raw_diff = String::from_utf8_lossy(&diff_out.stdout).to_string();
    let (clean, redactions) = redact_sensitive_text(&raw_diff);
    let max_chars = 8000usize;
    let truncated = clean.chars().count() > max_chars;
    let redacted_diff: String = clean.chars().take(max_chars).collect();

    Ok(GitDiffReport {
        staged,
        stat: String::from_utf8_lossy(&stat_out.stdout).trim().to_string(),
        redacted_diff,
        redactions,
        truncated,
    })
}

/// Compares external AI advice against the local project stack & safety boundaries
/// so mismatched commands or destructive suggestions are flagged before you apply them.
pub fn compare_advice_with_project(project_path: &Path, advice: &str) -> Result<ProjectAdviceCheck> {
    let scan = scan_project(project_path)?;
    let lower = advice.to_lowercase();
    let mut warnings = Vec::new();
    let mut compatible_notes = Vec::new();

    if ["rm -rf", "format ", "del /s /q", "rmdir /s /q", "reg delete"]
        .iter()
        .any(|d| lower.contains(d))
    {
        warnings.push("Advice mentions destructive shell/delete commands — reject and use Quarantine or Git worktree instead.".into());
    }

    match scan.project_type.as_str() {
        "Rust" => {
            if lower.contains("cargo ") {
                compatible_notes.push("Matches Rust project (uses `cargo`).".into());
            }
            if lower.contains("npm install") || lower.contains("pip install") || lower.contains("mvn ") {
                warnings.push("Advice mentions non-Rust package/build commands (npm/pip/mvn) for a Rust project.".into());
            }
        }
        "Java" => {
            if lower.contains("mvn ") || lower.contains("gradle") {
                compatible_notes.push("Matches Java project (uses Maven/Gradle).".into());
            }
            if lower.contains("cargo ") || lower.contains("pip install") {
                warnings.push("Advice mentions Rust/Python commands for a Java project.".into());
            }
        }
        "Python" => {
            if lower.contains("pip ") || lower.contains("pytest") {
                compatible_notes.push("Matches Python project (uses pip/pytest).".into());
            }
            if lower.contains("cargo ") || lower.contains("mvn ") {
                warnings.push("Advice mentions Rust/Java commands for a Python project.".into());
            }
        }
        "Node/JS" => {
            if lower.contains("npm ") || lower.contains("pnpm ") || lower.contains("yarn ") {
                compatible_notes.push("Matches Node/JS project.".into());
            }
            if lower.contains("cargo ") || lower.contains("mvn ") {
                warnings.push("Advice mentions Rust/Java commands for a Node/JS project.".into());
            }
        }
        _ => {}
    }

    if lower.contains("sudo ") || lower.contains("chmod ") {
        warnings.push("Advice assumes Linux/POSIX commands (`sudo`/`chmod`); adapt for Windows.".into());
    }

    if lower.contains("openai_api_key=") || lower.contains("sk-") {
        warnings.push("Advice appears to contain an inline secret or key example — never commit or store plaintext keys in SQLite.".into());
    }

    if warnings.is_empty() && compatible_notes.is_empty() {
        compatible_notes.push(format!(
            "No stack conflicts detected against {} project ({:?}).",
            scan.project_type, scan.key_manifests
        ));
    }

    Ok(ProjectAdviceCheck {
        project_type: scan.project_type,
        manifests: scan.key_manifests,
        warnings,
        compatible_notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn scanner_and_context_skip_env_files_and_detect_rust() {
        let dir = std::env::temp_dir().join(format!("eva_code_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();

        std::fs::File::create(dir.join("Cargo.toml"))
            .unwrap()
            .write_all(b"[package]\nname = \"demo\"")
            .unwrap();
        std::fs::File::create(dir.join(".env"))
            .unwrap()
            .write_all(b"API_KEY=sk-secret")
            .unwrap();
        std::fs::File::create(dir.join("src/main.rs"))
            .unwrap()
            .write_all(b"fn auth_login() { /* hello */ }")
            .unwrap();

        let report = scan_project(&dir).unwrap();
        assert_eq!(report.project_type, "Rust");
        assert!(report.key_manifests.contains(&"Cargo.toml".to_string()));

        let snippets = collect_code_context(&dir, "auth_login", 4000).unwrap();
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].file, "src/main.rs");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn advice_comparator_flags_stack_mismatch_and_unsafe_commands() {
        let dir = std::env::temp_dir().join(format!("eva_cmp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"").unwrap();

        let check = compare_advice_with_project(
            &dir,
            "Try running sudo rm -rf target && npm install foo",
        )
        .unwrap();
        assert_eq!(check.project_type, "Rust");
        assert!(check.warnings.len() >= 3);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
