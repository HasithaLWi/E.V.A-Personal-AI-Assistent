#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use sysinfo::Disks;

const EMBEDDED_PAYLOAD: &[u8] = include_bytes!("../payload/eva-payload.zip");

#[derive(Debug, Clone, Serialize)]
pub struct DriveInfo {
    pub mount: String,
    pub free_gb: f64,
    pub total_gb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvInspection {
    pub default_install_dir: String,
    pub payload_embedded: bool,
    pub drives: Vec<DriveInfo>,
    pub has_vulkan_runtime: bool,
    pub has_cpu_runtime: bool,
    pub has_qwen_model: bool,
    pub has_whisper: bool,
    pub has_piper: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallResult {
    pub install_dir: String,
    pub installed_files: Vec<String>,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub registry_registered: bool,
    pub message: String,
}

pub fn validate_install_dir(dir: &Path) -> Result<(), String> {
    let raw = dir.to_string_lossy().trim().to_string();
    if raw.is_empty() || raw.len() < 4 {
        return Err("Please choose a dedicated folder path such as D:\\PersonalAI\\App.".into());
    }
    let lower = raw.to_lowercase().trim_end_matches(['\\', '/']).to_string();
    if lower.ends_with(':') {
        return Err("Cannot install directly into a drive root.".into());
    }
    for bad in [
        "c:\\windows",
        "c:\\program files",
        "c:\\program files (x86)",
        "d:\\personalai\\brain",
        "d:\\personalai\\models",
    ] {
        if lower == bad || lower.starts_with(&format!("{}\\", bad)) {
            return Err(format!("Protected directory '{}' cannot be used as app install location.", raw));
        }
    }
    Ok(())
}

pub fn extract_zip_to_dir(zip_bytes: &[u8], dest_dir: &Path) -> Result<Vec<String>, String> {
    if zip_bytes.len() < 4 || &zip_bytes[0..2] != b"PK" {
        return Err("No release ZIP payload embedded in this dev build.".into());
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let temp_dir = PathBuf::from(r"D:\PersonalAI\Cache\temp");
    let _ = std::fs::create_dir_all(&temp_dir);
    let tmp_zip = temp_dir.join(format!("eva_setup_{}.zip", std::process::id()));
    std::fs::write(&tmp_zip, zip_bytes).map_err(|e| e.to_string())?;

    let status = Command::new("tar.exe")
        .args(["-xf", &tmp_zip.to_string_lossy(), "-C", &dest_dir.to_string_lossy()])
        .status();
    let ok = match status {
        Ok(s) if s.success() => true,
        _ => Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Expand-Archive -LiteralPath $env:EVA_ZIP -DestinationPath $env:EVA_DEST -Force",
            ])
            .env("EVA_ZIP", &tmp_zip)
            .env("EVA_DEST", dest_dir)
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
    };
    let _ = std::fs::remove_file(&tmp_zip);
    if !ok {
        return Err("Failed to extract E.V.A. payload archive.".into());
    }

    let mut files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dest_dir) {
        for ent in rd.flatten() {
            files.push(ent.file_name().to_string_lossy().to_string());
        }
    }
    Ok(files)
}

fn copy_local_dev_binaries(dest_dir: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let candidates = [
        (r"D:\PersonalAI\Cache\eva-desktop-target\release\eva-desktop.exe", "E.V.A.exe"),
        (r"D:\PersonalAI\Cache\eva-desktop-target\debug\eva-desktop.exe", "E.V.A.exe"),
        (r"e:\E.V.A\target\release\eva.exe", "eva.exe"),
        (r"e:\E.V.A\target\debug\eva.exe", "eva.exe"),
        (r"e:\E.V.A\target\release\eva-daemon.exe", "eva-daemon.exe"),
        (r"e:\E.V.A\target\debug\eva-daemon.exe", "eva-daemon.exe"),
    ];
    let mut installed = Vec::new();
    for (src, dst_name) in candidates {
        let sp = Path::new(src);
        let dp = dest_dir.join(dst_name);
        if sp.is_file() && !dp.exists() {
            std::fs::copy(sp, &dp).map_err(|e| e.to_string())?;
            installed.push(dst_name.to_string());
        }
    }
    if installed.is_empty() {
        return Err("No embedded release payload or locally compiled E.V.A. binaries found.".into());
    }
    Ok(installed)
}

fn create_shortcut(lnk_path: &Path, target_exe: &Path, work_dir: &Path) -> bool {
    if let Some(parent) = lnk_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ps = r#"
$sh = New-Object -ComObject WScript.Shell
$sc = $sh.CreateShortcut($env:EVA_LNK)
$sc.TargetPath = $env:EVA_EXE
$sc.WorkingDirectory = $env:EVA_DIR
$sc.Description = 'E.V.A. — Evolving Virtual Assistant'
$sc.Save()
"#;
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .env("EVA_LNK", lnk_path)
        .env("EVA_EXE", target_exe)
        .env("EVA_DIR", work_dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn register_per_user_uninstall(install_dir: &Path, uninstaller_exe: &Path) -> bool {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\EVAStudio";
    let uninst_cmd = format!("\"{}\" --uninstall \"{}\"", uninstaller_exe.display(), install_dir.display());
    let pairs = [
        ("DisplayName", "REG_SZ", "E.V.A. Studio"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "HasithWLi · E.V.A."),
        ("InstallLocation", "REG_SZ", &install_dir.to_string_lossy()),
        ("UninstallString", "REG_SZ", &uninst_cmd),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ];
    let mut ok = true;
    for (name, kind, val) in pairs {
        let st = Command::new("reg.exe")
            .args(["add", key, "/v", name, "/t", kind, "/d", val, "/f"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        ok &= st;
    }
    ok
}

pub fn uninstall_app_dir(install_dir: &Path, remove_registry: bool) -> Result<(), String> {
    validate_install_dir(install_dir)?;
    for rel in ["E.V.A.exe", "eva.exe", "eva-daemon.exe", "Uninstall-EVA.cmd"] {
        let p = install_dir.join(rel);
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
    if remove_registry {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let desktop_lnk = PathBuf::from(&profile).join("Desktop").join("E.V.A. Studio.lnk");
            let _ = std::fs::remove_file(desktop_lnk);
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            let start_dir = PathBuf::from(&appdata).join(r"Microsoft\Windows\Start Menu\Programs\E.V.A.");
            let _ = std::fs::remove_dir_all(start_dir);
        }
        let _ = Command::new("reg.exe")
            .args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\EVAStudio", "/f"])
            .status();
    }
    Ok(())
}

#[tauri::command]
fn inspect_environment() -> EnvInspection {
    let disks = Disks::new_with_refreshed_list();
    let drives: Vec<DriveInfo> = disks
        .list()
        .iter()
        .map(|d| DriveInfo {
            mount: d.mount_point().to_string_lossy().to_string(),
            free_gb: ((d.available_space() as f64 / (1024.0 * 1024.0 * 1024.0)) * 100.0).round() / 100.0,
            total_gb: ((d.total_space() as f64 / (1024.0 * 1024.0 * 1024.0)) * 100.0).round() / 100.0,
        })
        .collect();

    EnvInspection {
        default_install_dir: r"D:\PersonalAI\App".to_string(),
        payload_embedded: EMBEDDED_PAYLOAD.len() > 16 && &EMBEDDED_PAYLOAD[0..2] == b"PK",
        drives,
        has_vulkan_runtime: Path::new(r"D:\PersonalAI\Runtime\llama.cpp-vulkan\llama-server.exe").is_file(),
        has_cpu_runtime: Path::new(r"D:\PersonalAI\Runtime\llama.cpp\llama-server.exe").is_file(),
        has_qwen_model: Path::new(r"D:\PersonalAI\Models\Qwen3\Qwen3-1.7B-Q4_K_M.gguf").is_file(),
        has_whisper: Path::new(r"D:\PersonalAI\Runtime\whisper.cpp\whisper-cli.exe").is_file()
            || Path::new(r"D:\PersonalAI\Runtime\whisper.cpp\main.exe").is_file(),
        has_piper: Path::new(r"D:\PersonalAI\Runtime\piper\piper.exe").is_file(),
    }
}

#[tauri::command]
async fn run_install(
    install_dir: String,
    create_desktop: bool,
    create_start_menu: bool,
    init_data_dirs: bool,
) -> Result<InstallResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(install_dir.trim());
        validate_install_dir(&dir)?;

        if init_data_dirs {
            for sub in [
                r"D:\PersonalAI\Brain\Database",
                r"D:\PersonalAI\Brain\Knowledge",
                r"D:\PersonalAI\Brain\Memory",
                r"D:\PersonalAI\Brain\Skills",
                r"D:\PersonalAI\Brain\Captures",
                r"D:\PersonalAI\Backups\Quarantine",
                r"D:\PersonalAI\Models\Adapters",
                r"D:\PersonalAI\Runtime",
                r"D:\PersonalAI\Logs",
                r"D:\PersonalAI\Cache\temp",
            ] {
                let _ = std::fs::create_dir_all(sub);
            }
        }

        let installed_files = if EMBEDDED_PAYLOAD.len() > 16 && &EMBEDDED_PAYLOAD[0..2] == b"PK" {
            extract_zip_to_dir(EMBEDDED_PAYLOAD, &dir)?
        } else {
            copy_local_dev_binaries(&dir)?
        };

        let uninst_exe = dir.join("E.V.A-Uninstaller.exe");
        if let Ok(curr_exe) = std::env::current_exe() {
            let _ = std::fs::copy(curr_exe, &uninst_exe);
        }
        let app_exe = dir.join("E.V.A.exe");
        let desktop_shortcut = if create_desktop && app_exe.is_file() {
            std::env::var("USERPROFILE")
                .map(|p| create_shortcut(&PathBuf::from(p).join("Desktop").join("E.V.A. Studio.lnk"), &app_exe, &dir))
                .unwrap_or(false)
        } else {
            false
        };
        let start_menu_shortcut = if create_start_menu && app_exe.is_file() {
            std::env::var("APPDATA")
                .map(|p| {
                    create_shortcut(
                        &PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs\E.V.A.\E.V.A. Studio.lnk"),
                        &app_exe,
                        &dir,
                    )
                })
                .unwrap_or(false)
        } else {
            false
        };
        let registry_registered = register_per_user_uninstall(&dir, &uninst_exe);

        Ok(InstallResult {
            install_dir: dir.display().to_string(),
            installed_files,
            desktop_shortcut,
            start_menu_shortcut,
            registry_registered,
            message: format!("Installed E.V.A. Studio cleanly into {}", dir.display()),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn launch_app(app: tauri::AppHandle, install_dir: String) -> Result<(), String> {
    let exe = PathBuf::from(install_dir.trim()).join("E.V.A.exe");
    if !exe.is_file() {
        return Err(format!("E.V.A.exe not found at {}", exe.display()));
    }
    Command::new(&exe)
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .spawn()
        .map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--uninstall") {
        if let Some(dir) = args.get(pos + 1) {
            let _ = uninstall_app_dir(Path::new(dir), true);
        }
        return;
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            inspect_environment,
            run_install,
            launch_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running E.V.A. Setup");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_dir_validation_protects_os_and_brain_folders() {
        assert!(validate_install_dir(Path::new(r"D:\PersonalAI\App")).is_ok());
        assert!(validate_install_dir(Path::new(r"C:\Windows\System32")).is_err());
        assert!(validate_install_dir(Path::new(r"C:\Program Files\EVA")).is_err());
        assert!(validate_install_dir(Path::new(r"D:\PersonalAI\Brain")).is_err());
        assert!(validate_install_dir(Path::new(r"D:")).is_err());
    }

    #[test]
    fn uninstall_removes_app_files_without_touching_brain_data() {
        let dir = std::env::temp_dir().join(format!("eva_setup_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app_dir = dir.join("App");
        let brain_dir = dir.join("Brain");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&brain_dir).unwrap();
        std::fs::write(app_dir.join("E.V.A.exe"), b"bin").unwrap();
        std::fs::write(brain_dir.join("eva.db"), b"keepme").unwrap();

        uninstall_app_dir(&app_dir, false).unwrap();
        assert!(!app_dir.join("E.V.A.exe").exists());
        assert!(brain_dir.join("eva.db").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
