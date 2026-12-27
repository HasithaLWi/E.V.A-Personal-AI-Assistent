use crate::authority::is_forbidden_executable;
use crate::memory::{is_protected_match, ProtectedApp};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use sysinfo::{Disks, ProcessesToUpdate, System};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct DriveInfo {
    pub mount: String,
    pub file_system: String,
    pub total_gb: f64,
    pub used_gb: f64,
    pub free_gb: f64,
    pub free_percent: f64,
    pub low_space_warning: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessSummary {
    pub name: String,
    pub instances: usize,
    pub total_memory_mb: f64,
    pub total_cpu_percent: f32,
    pub protected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileSizeEntry {
    pub path: String,
    pub size_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TempScanReport {
    pub scanned_roots: Vec<String>,
    pub file_count: usize,
    pub total_mb: f64,
    pub skipped_entries: usize,
    pub largest_files: Vec<FileSizeEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    pub sha256: String,
    pub file_size_bytes: u64,
    pub reclaimable_mb: f64,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateReport {
    pub root: String,
    pub scanned_files: usize,
    pub truncated: bool,
    pub duplicate_group_count: usize,
    pub total_reclaimable_mb: f64,
    pub groups: Vec<DuplicateGroup>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatusReport {
    pub requested_name: String,
    pub matches: Vec<ServiceMatch>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceMatch {
    pub service_name: String,
    pub display_name: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SystemSnapshot {
    pub total_ram_gb: f64,
    pub used_ram_gb: f64,
    pub available_ram_gb: f64,
    pub drives: Vec<DriveInfo>,
    pub top_memory_processes: Vec<ProcessSummary>,
    pub temp_summary: TempScanReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredApp {
    pub alias: String,
    pub name: String,
    pub executable: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectedDevice {
    pub kind: String,
    pub name: String,
    pub detail: String,
}

fn bytes_to_gb(bytes: u64) -> f64 {
    (bytes as f64) / (1024.0 * 1024.0 * 1024.0)
}

fn bytes_to_mb(bytes: u64) -> f64 {
    (bytes as f64) / (1024.0 * 1024.0)
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

pub fn get_disk_usage(drive_filter: Option<&str>) -> Vec<DriveInfo> {
    let disks = Disks::new_with_refreshed_list();
    let filter_letter = drive_filter
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty() && s != "ALL")
        .map(|s| s.chars().next().unwrap_or_default().to_string());

    let mut out = Vec::new();
    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_string();
        if let Some(ref letter) = filter_letter {
            if !mount.to_uppercase().starts_with(letter) {
                continue;
            }
        }
        let total = disk.total_space();
        let free = disk.available_space();
        let used = total.saturating_sub(free);
        let free_pct = if total > 0 {
            (free as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        let free_gb = bytes_to_gb(free);
        out.push(DriveInfo {
            mount,
            file_system: disk.file_system().to_string_lossy().to_string(),
            total_gb: round2(bytes_to_gb(total)),
            used_gb: round2(bytes_to_gb(used)),
            free_gb: round2(free_gb),
            free_percent: round2(free_pct),
            low_space_warning: free_gb < 15.0 || free_pct < 15.0,
        });
    }
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out
}

static PROC_SYS: OnceLock<Mutex<System>> = OnceLock::new();

pub fn get_running_processes(
    sort_by: &str,
    limit: usize,
    protected: &[ProtectedApp],
) -> (f64, f64, f64, Vec<ProcessSummary>) {
    let mut already_warm = true;
    let lock = PROC_SYS.get_or_init(|| {
        already_warm = false;
        let mut sys = System::new();
        sys.refresh_memory();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        Mutex::new(sys)
    });
    let mut sys = lock.lock().unwrap_or_else(|e| e.into_inner());
    sys.refresh_memory();
    if !already_warm && sort_by.eq_ignore_ascii_case("cpu") {
        std::thread::sleep(std::time::Duration::from_millis(180));
    }
    sys.refresh_processes(ProcessesToUpdate::All, true);

    let total_gb = round2(bytes_to_gb(sys.total_memory()));
    let available_gb = round2(bytes_to_gb(sys.available_memory()));
    let used_gb = round2(bytes_to_gb(sys.used_memory()));

    let mut grouped: HashMap<String, ProcessSummary> = HashMap::new();
    for proc_ in sys.processes().values() {
        let display_name = proc_.name().to_string_lossy().to_string();
        let key = display_name.to_lowercase();
        let mem_mb = bytes_to_mb(proc_.memory());
        let cpu = proc_.cpu_usage();
        let is_prot = protected
            .iter()
            .any(|p| is_protected_match(&display_name, &p.name));

        grouped
            .entry(key)
            .and_modify(|entry| {
                entry.instances += 1;
                entry.total_memory_mb += mem_mb;
                entry.total_cpu_percent += cpu;
                entry.protected = entry.protected || is_prot;
            })
            .or_insert(ProcessSummary {
                name: display_name,
                instances: 1,
                total_memory_mb: mem_mb,
                total_cpu_percent: cpu,
                protected: is_prot,
            });
    }

    let mut list: Vec<ProcessSummary> = grouped
        .into_values()
        .map(|mut p| {
            p.total_memory_mb = round2(p.total_memory_mb);
            p.total_cpu_percent = (p.total_cpu_percent * 10.0).round() / 10.0;
            p
        })
        .collect();

    if sort_by.eq_ignore_ascii_case("cpu") {
        list.sort_by(|a, b| {
            b.total_cpu_percent
                .total_cmp(&a.total_cpu_percent)
                .then_with(|| b.total_memory_mb.total_cmp(&a.total_memory_mb))
        });
    } else {
        list.sort_by(|a, b| b.total_memory_mb.total_cmp(&a.total_memory_mb));
    }

    list.truncate(limit.clamp(1, 30));
    (total_gb, used_gb, available_gb, list)
}

pub fn default_temp_roots() -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut roots = Vec::new();
    let env_temp = std::env::temp_dir();
    if env_temp.exists() {
        let norm = env_temp.to_string_lossy().to_lowercase();
        if seen.insert(norm) {
            roots.push(env_temp);
        }
    }
    let win_temp = PathBuf::from(r"C:\Windows\Temp");
    if win_temp.exists() {
        let norm = win_temp.to_string_lossy().to_lowercase();
        if seen.insert(norm) {
            roots.push(win_temp);
        }
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let user_temp = PathBuf::from(local_app).join("Temp");
        if user_temp.exists() {
            let norm = user_temp.to_string_lossy().to_lowercase();
            if seen.insert(norm) {
                roots.push(user_temp);
            }
        }
    }
    roots
}

pub fn scan_temp_storage(path_override: Option<&Path>, max_entries: usize) -> Result<TempScanReport> {
    let roots: Vec<PathBuf> = match path_override {
        Some(p) => {
            if !p.exists() {
                bail!("Path does not exist: {}", p.display());
            }
            vec![p.to_path_buf()]
        }
        None => default_temp_roots(),
    };

    let mut file_count = 0usize;
    let mut total_bytes = 0u64;
    let mut skipped_entries = 0usize;
    let mut largest: Vec<(u64, String)> = Vec::new();

    for root in &roots {
        for entry in WalkDir::new(root)
            .follow_links(false)
            .max_depth(6)
            .into_iter()
            .take(max_entries)
        {
            match entry {
                Ok(e) => {
                    if e.file_type().is_file() {
                        match e.metadata() {
                            Ok(meta) => {
                                let len = meta.len();
                                file_count += 1;
                                total_bytes = total_bytes.saturating_add(len);
                                largest.push((len, e.path().to_string_lossy().to_string()));
                                if largest.len() > 64 {
                                    largest.sort_by(|a, b| b.0.cmp(&a.0));
                                    largest.truncate(10);
                                }
                            }
                            Err(_) => skipped_entries += 1,
                        }
                    }
                }
                Err(_) => skipped_entries += 1,
            }
        }
    }

    largest.sort_by(|a, b| b.0.cmp(&a.0));
    largest.truncate(10);

    Ok(TempScanReport {
        scanned_roots: roots
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
        file_count,
        total_mb: round2(bytes_to_mb(total_bytes)),
        skipped_entries,
        largest_files: largest
            .into_iter()
            .map(|(sz, path)| FileSizeEntry {
                path,
                size_mb: round2(bytes_to_mb(sz)),
            })
            .collect(),
    })
}

fn partial_fingerprint(path: &Path, len: u64) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());

    let mut head = [0u8; 4096];
    let n1 = file.read(&mut head)?;
    hasher.update(&head[..n1]);

    if len > 4096 {
        let tail_start = len.saturating_sub(4096);
        file.seek(SeekFrom::Start(tail_start))?;
        let mut tail = [0u8; 4096];
        let n2 = file.read(&mut tail)?;
        hasher.update(&tail[..n2]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn full_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Three-stage read-only exact duplicate detector:
/// 1) Group non-empty files by byte size
/// 2) Partial head+tail SHA-256 fingerprint for size collisions
/// 3) Full SHA-256 hash only for remaining candidates
pub fn find_duplicates(root: &Path, max_files: usize) -> Result<DuplicateReport> {
    if !root.exists() {
        bail!("Path does not exist: {}", root.display());
    }

    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut scanned_files = 0usize;
    let mut truncated = false;

    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            if scanned_files >= max_files {
                truncated = true;
                break;
            }
            if let Ok(meta) = entry.metadata() {
                let len = meta.len();
                scanned_files += 1;
                if len > 0 {
                    by_size.entry(len).or_default().push(entry.into_path());
                }
            }
        }
    }

    let mut by_partial: HashMap<(u64, String), Vec<PathBuf>> = HashMap::new();
    for (len, paths) in by_size {
        if paths.len() < 2 {
            continue;
        }
        for p in paths {
            if let Ok(fp) = partial_fingerprint(&p, len) {
                by_partial.entry((len, fp)).or_default().push(p);
            }
        }
    }

    let mut by_full: HashMap<(u64, String), Vec<PathBuf>> = HashMap::new();
    for ((len, _), paths) in by_partial {
        if paths.len() < 2 {
            continue;
        }
        for p in paths {
            if let Ok(digest) = full_sha256(&p) {
                by_full.entry((len, digest)).or_default().push(p);
            }
        }
    }

    let mut groups = Vec::new();
    let mut total_reclaimable_bytes = 0u64;

    for ((len, digest), paths) in by_full {
        if paths.len() < 2 {
            continue;
        }
        let reclaimable_bytes = len.saturating_mul((paths.len() - 1) as u64);
        total_reclaimable_bytes = total_reclaimable_bytes.saturating_add(reclaimable_bytes);
        let mut str_paths: Vec<String> = paths
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        str_paths.sort();

        groups.push(DuplicateGroup {
            sha256: digest,
            file_size_bytes: len,
            reclaimable_mb: round2(bytes_to_mb(reclaimable_bytes)),
            paths: str_paths,
        });
    }

    groups.sort_by(|a, b| {
        b.reclaimable_mb
            .total_cmp(&a.reclaimable_mb)
            .then_with(|| a.sha256.cmp(&b.sha256))
    });
    let total_groups = groups.len();
    groups.truncate(20);

    Ok(DuplicateReport {
        root: root.to_string_lossy().to_string(),
        scanned_files,
        truncated,
        duplicate_group_count: total_groups,
        total_reclaimable_mb: round2(bytes_to_mb(total_reclaimable_bytes)),
        groups,
    })
}

pub fn is_valid_service_query(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

pub fn check_service(service_name: &str) -> Result<ServiceStatusReport> {
    let cleaned = service_name.trim();
    if !is_valid_service_query(cleaned) {
        bail!(
            "Invalid service query '{}'. Only letters, digits, '.', '_', '-' are allowed.",
            service_name
        );
    }

    let output = Command::new("sc.exe")
        .args(["query", "type=", "service", "state=", "all"])
        .output()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let needle = cleaned.to_lowercase();

    let mut matches = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_display: Option<String> = None;
    let mut cur_state: Option<String> = None;

    let flush = |name: &mut Option<String>,
                 display: &mut Option<String>,
                 state: &mut Option<String>,
                 out: &mut Vec<ServiceMatch>| {
        if let Some(svc) = name.take() {
            let disp = display.take().unwrap_or_default();
            let st = state.take().unwrap_or_else(|| "UNKNOWN".to_string());
            if svc.to_lowercase().contains(&needle) || disp.to_lowercase().contains(&needle) {
                out.push(ServiceMatch {
                    service_name: svc,
                    display_name: disp,
                    state: st,
                });
            }
        } else {
            *display = None;
            *state = None;
        }
    };

    for line in stdout.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("SERVICE_NAME:") {
            flush(&mut cur_name, &mut cur_display, &mut cur_state, &mut matches);
            cur_name = Some(rest.trim().to_string());
        } else if let Some(rest) = l.strip_prefix("DISPLAY_NAME:") {
            cur_display = Some(rest.trim().to_string());
        } else if let Some(rest) = l.strip_prefix("STATE") {
            let state_val = rest
                .split(':')
                .nth(1)
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| rest.trim().to_string());
            cur_state = Some(state_val);
        }
    }
    flush(&mut cur_name, &mut cur_display, &mut cur_state, &mut matches);
    matches.truncate(10);

    Ok(ServiceStatusReport {
        requested_name: cleaned.to_string(),
        matches,
    })
}

pub fn collect_system_snapshot(protected: &[ProtectedApp]) -> Result<SystemSnapshot> {
    let drives = get_disk_usage(None);
    let (total_ram_gb, used_ram_gb, available_ram_gb, top_memory_processes) =
        get_running_processes("memory", 8, protected);
    let temp_summary = scan_temp_storage(None, 25_000)?;

    Ok(SystemSnapshot {
        total_ram_gb,
        used_ram_gb,
        available_ram_gb,
        drives,
        top_memory_processes,
        temp_summary,
    })
}

fn sanitize_alias(name: &str) -> String {
    let mut out = String::new();
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 28 {
            break;
        }
    }
    out.trim_matches('_').to_string()
}

/// Discovers installed desktop apps from Windows Start Menu `.lnk` shortcuts (read-only),
/// excluding shells, uninstallers, and non-executable helpers.
pub fn discover_installed_apps() -> Result<Vec<DiscoveredApp>> {
    let ps = r#"
$sh = New-Object -ComObject WScript.Shell
$roots = @(
  "$env:ProgramData\Microsoft\Windows\Start Menu\Programs",
  "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
)
$out = @()
foreach ($r in $roots) {
  if (Test-Path $r) {
    Get-ChildItem -Path $r -Filter *.lnk -Recurse -ErrorAction SilentlyContinue | ForEach-Object {
      try {
        $sc = $sh.CreateShortcut($_.FullName)
        $t = $sc.TargetPath
        if ($t -and $t.ToLower().EndsWith('.exe') -and (Test-Path $t)) {
          $out += [PSCustomObject]@{ name = $_.BaseName; executable = $t }
        }
      } catch {}
    }
  }
}
$out | ConvertTo-Json -Compress
"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output()?;
    let raw = String::from_utf8_lossy(&output.stdout);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    #[derive(Deserialize)]
    struct RawShortcut {
        name: String,
        executable: String,
    }
    let parsed: Vec<RawShortcut> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else if let Ok(one) = serde_json::from_str::<RawShortcut>(trimmed) {
        vec![one]
    } else {
        Vec::new()
    };

    let mut seen_exe = BTreeSet::new();
    let mut apps = Vec::new();
    for item in parsed {
        let lower_name = item.name.to_lowercase();
        if lower_name.contains("uninstall")
            || lower_name.contains("remove ")
            || is_forbidden_executable(&item.executable)
        {
            continue;
        }
        let exe_key = item.executable.to_lowercase();
        if !seen_exe.insert(exe_key) {
            continue;
        }
        let alias = sanitize_alias(&item.name);
        if alias.is_empty() {
            continue;
        }
        apps.push(DiscoveredApp {
            alias,
            name: item.name,
            executable: item.executable,
        });
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(apps)
}

/// Read-only inspection of removable USB drives and connected portable/MTP devices (e.g. phones).
pub fn list_connected_devices() -> Vec<ConnectedDevice> {
    let mut out = Vec::new();
    let disks = Disks::new_with_refreshed_list();
    for d in disks.list() {
        if d.is_removable() {
            out.push(ConnectedDevice {
                kind: "Removable Drive".into(),
                name: d.mount_point().to_string_lossy().to_string(),
                detail: format!(
                    "{} ({:.2} GB free / {:.2} GB)",
                    d.name().to_string_lossy(),
                    bytes_to_gb(d.available_space()),
                    bytes_to_gb(d.total_space())
                ),
            });
        }
    }

    let ps = "Get-CimInstance Win32_PnPEntity -Filter \"Status='OK' AND (PNPClass='WPD' OR PNPClass='USBDevice')\" -ErrorAction SilentlyContinue | Select-Object -First 12 Name, Manufacturer | ConvertTo-Json -Compress";
    if let Ok(output) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output()
    {
        let raw = String::from_utf8_lossy(&output.stdout);
        let trimmed = raw.trim();
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Pnp {
            name: Option<String>,
            manufacturer: Option<String>,
        }
        let items: Vec<Pnp> = if trimmed.starts_with('[') {
            serde_json::from_str(trimmed).unwrap_or_default()
        } else if trimmed.starts_with('{') {
            serde_json::from_str::<Pnp>(trimmed).map(|x| vec![x]).unwrap_or_default()
        } else {
            Vec::new()
        };
        for p in items {
            if let Some(name) = p.name {
                let lower = name.to_lowercase();
                if lower.contains("root hub") || lower.contains("host controller") {
                    continue;
                }
                out.push(ConnectedDevice {
                    kind: "USB / MTP Device".into(),
                    name,
                    detail: p.manufacturer.unwrap_or_else(|| "Connected".into()),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn duplicate_detector_finds_exact_matches_only() {
        let dir = std::env::temp_dir().join(format!("eva_dupe_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let c = dir.join("c.txt");
        File::create(&a).unwrap().write_all(b"same-content-12345").unwrap();
        File::create(&b).unwrap().write_all(b"same-content-12345").unwrap();
        File::create(&c).unwrap().write_all(b"diff-content-99999").unwrap();

        let report = find_duplicates(&dir, 100).unwrap();
        assert_eq!(report.scanned_files, 3);
        assert_eq!(report.duplicate_group_count, 1);
        assert_eq!(report.groups[0].paths.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn service_name_validation_blocks_injection() {
        assert!(is_valid_service_query("MySQL80"));
        assert!(is_valid_service_query("wuauserv"));
        assert!(!is_valid_service_query("mysql & calc"));
        assert!(!is_valid_service_query(""));
    }
}
