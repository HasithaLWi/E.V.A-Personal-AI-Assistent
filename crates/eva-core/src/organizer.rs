use crate::authority::{ActionProposal, ConfirmFn, PermissionLevel};
use crate::config::EvaConfig;
use crate::memory::BrainStore;
use crate::providers::redact_sensitive_text;
use anyhow::{bail, Result};
use chrono::Utc;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct PlannedMove {
    pub source: String,
    pub destination: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrganizePlan {
    pub root: String,
    pub total_files: usize,
    pub by_category: BTreeMap<String, usize>,
    pub moves: Vec<PlannedMove>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrganizeReport {
    pub batch_id: String,
    pub moved_count: usize,
    pub skipped: Vec<String>,
}

pub fn classify_extension(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" => "Images",
        "pdf" | "doc" | "docx" | "txt" | "md" | "xlsx" | "csv" | "pptx" | "odt" => "Documents",
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" => "Archives",
        "exe" | "msi" | "msix" | "appinstaller" => "Installers",
        "mp4" | "mkv" | "mov" | "avi" | "mp3" | "wav" | "flac" | "ogg" => "Media",
        "rs" | "java" | "py" | "js" | "ts" | "html" | "css" | "json" | "toml" | "sql" => "Code",
        _ => "Other",
    }
}

pub fn is_protected_organize_dir(cfg: &EvaConfig, store: &BrainStore, dir: &Path) -> bool {
    let raw = dir.to_string_lossy().to_lowercase();
    let norm = raw.trim_end_matches(['\\', '/']);
    if norm.len() <= 2 && norm.ends_with(':') {
        return true;
    }
    let blocked_prefixes = [
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\programdata",
        "c:\\users\\hasitha\\appdata",
    ];
    if blocked_prefixes.iter().any(|p| norm.starts_with(p)) {
        return true;
    }
    for protected_root in [&cfg.db_path, &cfg.skills_dir, &cfg.quarantine_dir] {
        if let Some(p) = protected_root.to_str() {
            let pl = p.to_lowercase();
            if norm.starts_with(&pl) || pl.starts_with(norm) {
                return true;
            }
        }
    }
    if let Ok(projects) = store.list_projects() {
        for proj in projects {
            let pl = proj.path.to_lowercase();
            if norm == pl || norm.starts_with(&format!("{}\\", pl)) {
                return true;
            }
        }
    }
    false
}

pub fn resolve_user_path(raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        bail!("Folder path cannot be empty");
    }
    if trimmed.contains("..") {
        bail!("Relative '..' path traversal is not allowed");
    }
    let user_home = std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\Users\Public".to_string());
    let norm = trimmed.replace('/', "\\");
    let resolve_alias = |prefix: &str, folder: &str| -> Option<PathBuf> {
        if norm.eq_ignore_ascii_case(prefix) {
            Some(PathBuf::from(&user_home).join(folder))
        } else if norm
            .get(..prefix.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(prefix))
            && norm.as_bytes().get(prefix.len()) == Some(&b'\\')
        {
            Some(PathBuf::from(&user_home).join(folder).join(&norm[prefix.len() + 1..]))
        } else {
            None
        }
    };
    if let Some(p) = resolve_alias("desktop", "Desktop")
        .or_else(|| resolve_alias("downloads", "Downloads"))
        .or_else(|| resolve_alias("documents", "Documents"))
        .or_else(|| resolve_alias("pictures", "Pictures"))
    {
        return Ok(p);
    }
    Ok(PathBuf::from(trimmed))
}

fn is_system_blocked_dir(dir: &Path) -> bool {
    let norm = dir
        .to_string_lossy()
        .to_lowercase()
        .replace('/', "\\");
    let norm = norm.trim_end_matches('\\');
    [
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "c:\\programdata",
        "c:\\system volume information",
    ]
    .iter()
    .any(|p| norm == *p || norm.starts_with(&format!("{}\\", p)))
}

pub fn list_folder_entries(raw_path: &str) -> Result<serde_json::Value> {
    let dir = resolve_user_path(raw_path)?;
    if is_system_blocked_dir(&dir) {
        bail!("Access to OS system directory '{}' is blocked.", dir.display());
    }
    if !dir.is_dir() {
        bail!("Folder does not exist: {}", dir.display());
    }
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            folders.push(name);
        } else {
            files.push(name);
        }
    }
    folders.sort_by_key(|a| a.to_lowercase());
    files.sort_by_key(|a| a.to_lowercase());
    let total_folders = folders.len();
    let total_files = files.len();
    folders.truncate(50);
    files.truncate(50);
    Ok(serde_json::json!({
        "path": dir.display().to_string(),
        "total_folders": total_folders,
        "total_files": total_files,
        "folders": folders,
        "files": files,
    }))
}

pub fn create_or_rename_folder(
    cfg: &EvaConfig,
    store: &BrainStore,
    parent_or_path: &str,
    folder_name: Option<&str>,
    rename_from: Option<&str>,
    confirm: ConfirmFn<'_>,
) -> Result<serde_json::Value> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Resume first.");
    }
    let base = resolve_user_path(parent_or_path)?;
    if is_protected_organize_dir(cfg, store, &base) || is_system_blocked_dir(&base) {
        bail!("Refused folder mutation inside protected directory: {}", base.display());
    }
    let target = match folder_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) {
                bail!("Invalid Windows folder name '{}'", name);
            }
            base.join(name)
        }
        None => base.clone(),
    };
    if is_protected_organize_dir(cfg, store, &target) || is_system_blocked_dir(&target) {
        bail!("Refused protected target folder: {}", target.display());
    }

    if let Some(old_name) = rename_from.map(str::trim).filter(|s| !s.is_empty()) {
        let src = if Path::new(old_name).is_absolute() {
            PathBuf::from(old_name)
        } else {
            base.join(old_name)
        };
        if !src.is_dir() {
            bail!("Source folder to rename does not exist: {}", src.display());
        }
        let prop = ActionProposal {
            level: PermissionLevel::L2AppAndFileOrganize,
            action: "rename_folder".into(),
            target: target.display().to_string(),
            details: format!("Rename '{}' -> '{}'", src.display(), target.display()),
        };
        if !confirm(&prop) {
            bail!("Action denied by user confirmation gate");
        }
        std::fs::rename(&src, &target)?;
        return Ok(serde_json::json!({
            "renamed": true,
            "from": src.display().to_string(),
            "path": target.display().to_string(),
            "message": format!("Renamed folder to {}", target.display()),
        }));
    }

    let prop = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "create_folder".into(),
        target: target.display().to_string(),
        details: format!("Create folder '{}'", target.display()),
    };
    if !confirm(&prop) {
        bail!("Action denied by user confirmation gate");
    }
    std::fs::create_dir_all(&target)?;
    Ok(serde_json::json!({
        "created": true,
        "path": target.display().to_string(),
        "message": format!("Created folder {}", target.display()),
    }))
}

pub fn open_folder_in_explorer(
    store: &BrainStore,
    raw_path: &str,
    confirm: ConfirmFn<'_>,
) -> Result<serde_json::Value> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Resume first.");
    }
    let dir = resolve_user_path(raw_path)?;
    if is_system_blocked_dir(&dir) {
        bail!("Opening system directory '{}' is blocked.", dir.display());
    }
    if !dir.is_dir() {
        bail!("Folder does not exist: {}", dir.display());
    }
    let prop = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "open_folder".into(),
        target: dir.display().to_string(),
        details: format!("Open folder '{}' in Windows File Explorer", dir.display()),
    };
    if !confirm(&prop) {
        bail!("Action denied by user confirmation gate");
    }
    Command::new("explorer.exe").arg(&dir).spawn()?;
    Ok(serde_json::json!({
        "opened": true,
        "path": dir.display().to_string(),
        "message": format!("Opened folder {}", dir.display()),
    }))
}

/// Scans top-level files inside a user folder (`Downloads`, `Screenshots`, etc.) and plans
/// category-based organization without touching protected OS or registered project folders.
pub fn plan_organize_folder(
    cfg: &EvaConfig,
    store: &BrainStore,
    dir: &Path,
) -> Result<OrganizePlan> {
    if !dir.is_dir() {
        bail!("Directory does not exist: {}", dir.display());
    }
    if is_protected_organize_dir(cfg, store, dir) {
        bail!(
            "Refused to organize protected OS, Brain, or registered Project directory: {}",
            dir.display()
        );
    }

    let mut by_category: BTreeMap<String, usize> = BTreeMap::new();
    let mut moves = Vec::new();
    let category_names = [
        "Images",
        "Documents",
        "Archives",
        "Installers",
        "Media",
        "Code",
        "Other",
    ];

    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with('.')
            || fname.eq_ignore_ascii_case("desktop.ini")
            || fname.eq_ignore_ascii_case("thumbs.db")
        {
            continue;
        }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url") {
            continue;
        }
        let cat = classify_extension(ext);
        if p.parent()
            .and_then(|par| par.file_name())
            .and_then(|n| n.to_str())
            .map_or(false, |n| category_names.contains(&n))
        {
            continue;
        }
        let dest = dir.join(cat).join(fname);
        *by_category.entry(cat.to_string()).or_insert(0) += 1;
        moves.push(PlannedMove {
            source: p.to_string_lossy().to_string(),
            destination: dest.to_string_lossy().to_string(),
            category: cat.to_string(),
        });
    }

    Ok(OrganizePlan {
        root: dir.to_string_lossy().to_string(),
        total_files: moves.len(),
        by_category,
        moves,
    })
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn safe_move_file(src: &Path, dst: &Path) -> Result<PathBuf> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut final_dst = dst.to_path_buf();
    let mut idx = 1usize;
    while final_dst.exists() {
        let stem = dst.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let ext = dst.extension().and_then(|e| e.to_str()).unwrap_or("");
        let candidate = if ext.is_empty() {
            format!("{}_{}", stem, idx)
        } else {
            format!("{}_{}.{}", stem, idx, ext)
        };
        final_dst = dst.with_file_name(candidate);
        idx += 1;
    }
    if std::fs::rename(src, &final_dst).is_ok() {
        return Ok(final_dst);
    }
    let h_src = sha256_file(src)?;
    std::fs::copy(src, &final_dst)?;
    let h_dst = sha256_file(&final_dst)?;
    if h_src != h_dst {
        let _ = std::fs::remove_file(&final_dst);
        bail!("Integrity SHA-256 mismatch while moving '{}'", src.display());
    }
    std::fs::remove_file(src)?;
    Ok(final_dst)
}

/// Organizes top-level files in a safe user folder into category subfolders after confirmation,
/// recording every move in SQLite `file_moves` so `undo_organize_batch` can reverse it cleanly.
pub fn organize_folder(
    cfg: &EvaConfig,
    store: &BrainStore,
    dir: &Path,
    reason: &str,
    confirm: ConfirmFn<'_>,
) -> Result<OrganizeReport> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` first.");
    }
    let plan = plan_organize_folder(cfg, store, dir)?;
    if plan.moves.is_empty() {
        return Ok(OrganizeReport {
            batch_id: String::new(),
            moved_count: 0,
            skipped: vec!["No top-level files to organize.".into()],
        });
    }

    let summary: Vec<String> = plan
        .by_category
        .iter()
        .map(|(k, v)| format!("{}: {}", k, v))
        .collect();
    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "organize_files".into(),
        target: dir.to_string_lossy().to_string(),
        details: format!(
            "Move {} top-level file(s) into category subfolders ({}) [reversible undo]",
            plan.total_files,
            summary.join(", ")
        ),
    };
    if !confirm(&proposal) {
        bail!("File organization cancelled by user.");
    }

    let batch_id = format!("org-{}", Utc::now().format("%Y%m%d-%H%M%S-%3f"));
    let mut moved_count = 0usize;
    let mut skipped = Vec::new();
    for m in &plan.moves {
        match safe_move_file(Path::new(&m.source), Path::new(&m.destination)) {
            Ok(actual_dst) => {
                store.record_file_move(
                    &batch_id,
                    reason,
                    &m.source,
                    &actual_dst.to_string_lossy(),
                )?;
                moved_count += 1;
            }
            Err(e) => skipped.push(format!("{}: {}", m.source, e)),
        }
    }

    Ok(OrganizeReport {
        batch_id,
        moved_count,
        skipped,
    })
}

/// Reverses a prior `organize_folder` batch cleanly using SQLite `file_moves`.
pub fn undo_organize_batch(
    store: &BrainStore,
    batch_id: &str,
    confirm: ConfirmFn<'_>,
) -> Result<usize> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` first.");
    }
    let items = store.list_file_moves_by_batch(batch_id)?;
    let pending: Vec<_> = items.into_iter().filter(|i| i.status == "moved").collect();
    if pending.is_empty() {
        bail!("No active file moves found for batch '{}'.", batch_id);
    }
    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "undo_organize_files".into(),
        target: batch_id.to_string(),
        details: format!("Restore {} file(s) back to their original paths", pending.len()),
    };
    if !confirm(&proposal) {
        bail!("Undo cancelled by user.");
    }

    let mut restored = 0usize;
    for item in pending {
        let dst_now = Path::new(&item.dest_path);
        let orig = Path::new(&item.source_path);
        if dst_now.exists() && safe_move_file(dst_now, orig).is_ok() {
            store.mark_file_move_undone(item.id)?;
            restored += 1;
        }
    }
    Ok(restored)
}

/// Reads plain text currently on the Windows clipboard (read-only) and strips obvious secrets.
pub fn read_clipboard_redacted() -> Result<(String, usize)> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Get-Clipboard -Raw"])
        .output()?;
    let raw = String::from_utf8_lossy(&output.stdout).to_string();
    let trimmed: String = raw.trim().chars().take(4000).collect();
    Ok(redact_sensitive_text(&trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organizer_categorizes_moves_and_undoes_cleanly() {
        let dir = std::env::temp_dir().join(format!("eva_org_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("shot.png"), b"pngdata").unwrap();
        std::fs::write(dir.join("notes.pdf"), b"pdfdata").unwrap();

        let cfg = EvaConfig::default();
        let store = BrainStore::open_in_memory().unwrap();
        let rep = organize_folder(&cfg, &store, &dir, "test sort", &|_| true).unwrap();
        assert_eq!(rep.moved_count, 2);
        assert!(dir.join("Images").join("shot.png").exists());
        assert!(dir.join("Documents").join("notes.pdf").exists());

        let restored = undo_organize_batch(&store, &rep.batch_id, &|_| true).unwrap();
        assert_eq!(restored, 2);
        assert!(dir.join("shot.png").exists());
        assert!(dir.join("notes.pdf").exists());

        // OS protected folder blocked
        assert!(plan_organize_folder(&cfg, &store, Path::new(r"C:\Windows")).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
