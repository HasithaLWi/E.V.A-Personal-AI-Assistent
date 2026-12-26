use crate::authority::{ActionProposal, ConfirmFn, PermissionLevel};
use crate::config::EvaConfig;
use crate::memory::BrainStore;
use anyhow::{bail, Result};
use chrono::{Duration, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct QuarantineReport {
    pub batch_id: String,
    pub moved_count: usize,
    pub skipped: Vec<String>,
    pub total_mb: f64,
    pub quarantine_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub batch_id: String,
    pub restored_count: usize,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurgeReport {
    pub purged_batches: usize,
    pub purged_files: usize,
    pub reclaimed_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupCompareReport {
    pub dir_a: String,
    pub dir_b: String,
    pub identical_files: usize,
    pub only_in_a: Vec<String>,
    pub only_in_b: Vec<String>,
    pub modified_in_both: Vec<String>,
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

fn is_protected_path(path: &Path, cfg: &EvaConfig, store: &BrainStore) -> bool {
    let norm = path.to_string_lossy().to_lowercase().replace('/', "\\");
    let system_prefixes = [
        "c:\\windows\\",
        "c:\\program files\\",
        "c:\\program files (x86)\\",
        "c:\\programdata\\microsoft\\windows defender\\",
    ];
    if norm == "c:\\windows" || system_prefixes.iter().any(|p| norm.starts_with(p)) {
        return true;
    }

    // Protect E.V.A.'s own brain/models/runtime directories
    let brain_root = cfg.db_path.parent().and_then(|p| p.parent());
    if let Some(root) = brain_root {
        let br = root.to_string_lossy().to_lowercase().replace('/', "\\");
        if norm.starts_with(&br) {
            return true;
        }
    }
    let models_like = r"d:\personalai\models";
    let runtime_like = r"d:\personalai\runtime";
    if norm.starts_with(models_like) || norm.starts_with(runtime_like) {
        return true;
    }

    // Protect registered project source trees
    if let Ok(projects) = store.list_projects() {
        for proj in projects {
            let pnorm = proj.path.to_lowercase().replace('/', "\\");
            if !pnorm.is_empty() && norm.starts_with(&pnorm) {
                return true;
            }
        }
    }

    false
}

/// Safely moves a file across drives if `rename` fails (copy -> verify SHA-256 -> delete original).
fn move_file_verified(src: &Path, dst: &Path, expected_sha256: &str) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    let actual_sha = sha256_file(dst)?;
    if actual_sha != expected_sha256 {
        let _ = std::fs::remove_file(dst);
        bail!("SHA-256 verification failed after copying '{}' to '{}'. Original left intact.", src.display(), dst.display());
    }
    std::fs::remove_file(src)?;
    Ok(())
}

/// Moves approved files to `D:\PersonalAI\Backups\Quarantine\<batch_id>\` with a SQLite
/// restore manifest — never permanently deletes files on first pass.
pub fn quarantine_files(
    cfg: &EvaConfig,
    store: &BrainStore,
    paths: &[PathBuf],
    reason: &str,
    confirm: ConfirmFn<'_>,
) -> Result<QuarantineReport> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` before quarantining files.");
    }

    let mut candidates: Vec<(PathBuf, u64, String)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();

    for p in paths {
        if !p.exists() {
            skipped.push(format!("Missing: {}", p.display()));
            continue;
        }
        if !p.is_file() {
            skipped.push(format!("Not a regular file: {}", p.display()));
            continue;
        }
        if is_protected_path(p, cfg, store) {
            skipped.push(format!("Protected path blocked: {}", p.display()));
            continue;
        }
        match (std::fs::metadata(p), sha256_file(p)) {
            (Ok(meta), Ok(hash)) => candidates.push((p.clone(), meta.len(), hash)),
            _ => skipped.push(format!("Unreadable: {}", p.display())),
        }
    }

    if candidates.is_empty() {
        bail!(
            "No eligible files to quarantine. Skipped: {}",
            skipped.join("; ")
        );
    }

    let total_bytes: u64 = candidates.iter().map(|(_, sz, _)| *sz).sum();
    let total_mb = round2(total_bytes as f64 / (1024.0 * 1024.0));
    let existing_ids: BTreeSet<String> = store
        .list_quarantine_batches()
        .unwrap_or_default()
        .into_iter()
        .map(|b| b.batch_id)
        .collect();
    let base_id = format!("q-{}", Utc::now().format("%Y%m%d-%H%M%S-%3f"));
    let mut batch_id = base_id.clone();
    let mut suffix = 1usize;
    while existing_ids.contains(&batch_id) || cfg.quarantine_dir.join(&batch_id).exists() {
        batch_id = format!("{}-{}", base_id, suffix);
        suffix += 1;
    }
    let batch_dir = cfg.quarantine_dir.join(&batch_id);

    let proposal = ActionProposal {
        level: PermissionLevel::L4DeleteOrQuarantine,
        action: "quarantine_files".into(),
        target: format!("{} file(s) ({:.2} MB)", candidates.len(), total_mb),
        details: format!(
            "Move to {} (reversible via `eva quarantine restore {}`). Reason: {}",
            batch_dir.display(),
            batch_id,
            reason
        ),
    };

    if !confirm(&proposal) {
        bail!("Quarantine cancelled by user.");
    }

    std::fs::create_dir_all(&batch_dir)?;
    store.create_quarantine_batch(&batch_id, reason)?;

    let mut moved_count = 0usize;
    let mut moved_bytes = 0u64;

    for (idx, (src, sz, hash)) in candidates.into_iter().enumerate() {
        let fname = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.bin");
        let dst = batch_dir.join(format!("{:04}_{}", idx + 1, fname));
        match move_file_verified(&src, &dst, &hash) {
            Ok(()) => {
                store.add_quarantine_item(
                    &batch_id,
                    &src.to_string_lossy(),
                    &dst.to_string_lossy(),
                    sz,
                    &hash,
                )?;
                moved_count += 1;
                moved_bytes = moved_bytes.saturating_add(sz);
            }
            Err(e) => skipped.push(format!("Failed {}: {}", src.display(), e)),
        }
    }

    Ok(QuarantineReport {
        batch_id,
        moved_count,
        skipped,
        total_mb: round2(moved_bytes as f64 / (1024.0 * 1024.0)),
        quarantine_dir: batch_dir.to_string_lossy().to_string(),
    })
}

/// Restores all quarantined files in a batch back to their original paths.
/// Refuses to overwrite if a different file currently occupies the original path.
pub fn restore_batch(
    store: &BrainStore,
    batch_id: &str,
    confirm: ConfirmFn<'_>,
) -> Result<RestoreReport> {
    let items = store.list_quarantine_items(batch_id)?;
    let pending: Vec<_> = items
        .into_iter()
        .filter(|i| i.status == "quarantined")
        .collect();
    if pending.is_empty() {
        bail!("No quarantined items found to restore for batch '{}'.", batch_id);
    }

    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "restore_quarantine".into(),
        target: batch_id.to_string(),
        details: format!("Restore {} file(s) to original locations", pending.len()),
    };
    if !confirm(&proposal) {
        bail!("Restore cancelled by user.");
    }

    let mut restored_count = 0usize;
    let mut skipped = Vec::new();
    for item in pending {
        let src = Path::new(&item.quarantine_path);
        let dst = Path::new(&item.original_path);
        if !src.exists() {
            skipped.push(format!("Quarantined copy missing: {}", src.display()));
            continue;
        }
        if dst.exists() {
            skipped.push(format!(
                "Destination already exists (not overwritten): {}",
                dst.display()
            ));
            continue;
        }
        match move_file_verified(src, dst, &item.sha256) {
            Ok(()) => {
                store.set_quarantine_item_status(item.id, "restored")?;
                restored_count += 1;
            }
            Err(e) => skipped.push(format!("Failed restoring {}: {}", dst.display(), e)),
        }
    }

    if skipped.is_empty() {
        store.set_quarantine_batch_status(batch_id, "restored")?;
    }

    Ok(RestoreReport {
        batch_id: batch_id.to_string(),
        restored_count,
        skipped,
    })
}

/// Permanently deletes quarantined copies older than `older_than_days` after explicit confirmation.
pub fn purge_old_batches(
    cfg: &EvaConfig,
    store: &BrainStore,
    older_than_days: i64,
    confirm: ConfirmFn<'_>,
) -> Result<PurgeReport> {
    if store.is_global_stop_active()? {
        bail!("Global Stop is active. Run `eva resume` before purging quarantine.");
    }

    let cutoff = (Utc::now() - Duration::days(older_than_days.max(0))).to_rfc3339();
    let eligible: Vec<_> = store
        .list_quarantine_batches()?
        .into_iter()
        .filter(|b| b.status == "active" && b.created_at <= cutoff)
        .collect();

    if eligible.is_empty() {
        return Ok(PurgeReport {
            purged_batches: 0,
            purged_files: 0,
            reclaimed_mb: 0.0,
        });
    }

    let total_files: usize = eligible.iter().map(|b| b.file_count).sum();
    let total_bytes: u64 = eligible.iter().map(|b| b.total_bytes).sum();

    let proposal = ActionProposal {
        level: PermissionLevel::L4DeleteOrQuarantine,
        action: "purge_quarantine".into(),
        target: format!("{} batch(es), {} file(s)", eligible.len(), total_files),
        details: format!(
            "PERMANENTLY DELETE quarantined copies older than {} day(s) (~{:.2} MB). Cannot be undone!",
            older_than_days,
            total_bytes as f64 / (1024.0 * 1024.0)
        ),
    };
    if !confirm(&proposal) {
        bail!("Purge cancelled by user.");
    }

    let mut purged_batches = 0usize;
    let mut purged_files = 0usize;
    let mut reclaimed_bytes = 0u64;

    for b in eligible {
        let items = store.list_quarantine_items(&b.batch_id)?;
        for item in items {
            if item.status == "quarantined" {
                let p = Path::new(&item.quarantine_path);
                if p.exists() {
                    std::fs::remove_file(p)?;
                }
                store.set_quarantine_item_status(item.id, "purged")?;
                purged_files += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(item.size_bytes);
            }
        }
        let bdir = cfg.quarantine_dir.join(&b.batch_id);
        if bdir.exists() {
            let _ = std::fs::remove_dir_all(&bdir);
        }
        store.set_quarantine_batch_status(&b.batch_id, "purged")?;
        purged_batches += 1;
    }

    Ok(PurgeReport {
        purged_batches,
        purged_files,
        reclaimed_mb: round2(reclaimed_bytes as f64 / (1024.0 * 1024.0)),
    })
}

/// Read-only comparison between two backup folders using relative path + size + SHA-256.
pub fn compare_backup_dirs(dir_a: &Path, dir_b: &Path) -> Result<BackupCompareReport> {
    if !dir_a.is_dir() {
        bail!("Directory A does not exist: {}", dir_a.display());
    }
    if !dir_b.is_dir() {
        bail!("Directory B does not exist: {}", dir_b.display());
    }

    let map_dir = |root: &Path| -> BTreeMap<String, (u64, PathBuf)> {
        let mut out = BTreeMap::new();
        for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
            if entry.file_type().is_file() {
                if let (Ok(rel), Ok(meta)) = (entry.path().strip_prefix(root), entry.metadata()) {
                    let key = rel.to_string_lossy().replace('\\', "/");
                    out.insert(key, (meta.len(), entry.into_path()));
                }
            }
        }
        out
    };

    let map_a = map_dir(dir_a);
    let map_b = map_dir(dir_b);
    let keys: BTreeSet<String> = map_a.keys().chain(map_b.keys()).cloned().collect();

    let mut identical_files = 0usize;
    let mut only_in_a = Vec::new();
    let mut only_in_b = Vec::new();
    let mut modified_in_both = Vec::new();

    for k in keys {
        match (map_a.get(&k), map_b.get(&k)) {
            (Some(_), None) => only_in_a.push(k),
            (None, Some(_)) => only_in_b.push(k),
            (Some((sz_a, pa)), Some((sz_b, pb))) => {
                if sz_a != sz_b {
                    modified_in_both.push(k);
                } else {
                    match (sha256_file(pa), sha256_file(pb)) {
                        (Ok(ha), Ok(hb)) if ha == hb => identical_files += 1,
                        _ => modified_in_both.push(k),
                    }
                }
            }
            (None, None) => {}
        }
    }

    Ok(BackupCompareReport {
        dir_a: dir_a.to_string_lossy().to_string(),
        dir_b: dir_b.to_string_lossy().to_string(),
        identical_files,
        only_in_a,
        only_in_b,
        modified_in_both,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn allow_all(_p: &ActionProposal) -> bool {
        true
    }

    #[test]
    fn quarantine_restore_and_purge_roundtrip() {
        let dir = std::env::temp_dir().join(format!("eva_q_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = EvaConfig::default();
        cfg.quarantine_dir = dir.join("Quarantine");
        cfg.db_path = dir.join("Brain").join("Database").join("eva.db");
        let store = BrainStore::open(&cfg.db_path).unwrap();

        let sample = dir.join("junk.tmp");
        File::create(&sample).unwrap().write_all(b"old-cache-data").unwrap();

        // Protected brain file must be skipped
        let brain_file = dir.join("Brain").join("Database").join("eva.db");
        let q = quarantine_files(&cfg, &store, &[sample.clone(), brain_file], "cleanup test", &allow_all).unwrap();
        assert_eq!(q.moved_count, 1);
        assert_eq!(q.skipped.len(), 1);
        assert!(!sample.exists());

        // Restore brings it right back with identical content
        let r = restore_batch(&store, &q.batch_id, &allow_all).unwrap();
        assert_eq!(r.restored_count, 1);
        assert!(sample.exists());
        assert_eq!(std::fs::read(&sample).unwrap(), b"old-cache-data");

        // Quarantine again and purge
        let q2 = quarantine_files(&cfg, &store, &[sample.clone()], "purge test", &allow_all).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let p = purge_old_batches(&cfg, &store, 0, &allow_all).unwrap();
        assert_eq!(p.purged_batches, 1);
        assert_eq!(p.purged_files, 1);
        assert!(store.list_quarantine_items(&q2.batch_id).unwrap()[0].status == "purged");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_compare_detects_identical_only_and_modified() {
        let dir = std::env::temp_dir().join(format!("eva_bcmp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = dir.join("A");
        let b = dir.join("B");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        File::create(a.join("same.txt")).unwrap().write_all(b"abc").unwrap();
        File::create(b.join("same.txt")).unwrap().write_all(b"abc").unwrap();
        File::create(a.join("mod.txt")).unwrap().write_all(b"v1").unwrap();
        File::create(b.join("mod.txt")).unwrap().write_all(b"v2").unwrap();
        File::create(a.join("only_a.txt")).unwrap().write_all(b"a").unwrap();
        File::create(b.join("only_b.txt")).unwrap().write_all(b"b").unwrap();

        let cmp = compare_backup_dirs(&a, &b).unwrap();
        assert_eq!(cmp.identical_files, 1);
        assert_eq!(cmp.only_in_a, vec!["only_a.txt"]);
        assert_eq!(cmp.only_in_b, vec!["only_b.txt"]);
        assert_eq!(cmp.modified_in_both, vec!["mod.txt"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
