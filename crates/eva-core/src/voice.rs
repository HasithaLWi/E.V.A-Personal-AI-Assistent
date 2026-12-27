use anyhow::{bail, Result};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const DEFAULT_WHISPER_DIR: &str = r"D:\PersonalAI\Runtime\whisper.cpp";
pub const DEFAULT_PIPER_DIR: &str = r"D:\PersonalAI\Runtime\piper";

#[derive(Debug, Clone, Serialize)]
pub struct VoiceStatus {
    pub whisper_dir: String,
    pub whisper_ready: bool,
    pub whisper_binary: Option<String>,
    pub whisper_models: Vec<String>,
    pub piper_dir: String,
    pub piper_ready: bool,
    pub piper_binary: Option<String>,
    pub piper_models: Vec<String>,
    pub note: String,
}

fn find_first_existing(dir: &Path, candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

fn list_files_with_ext(dir: &Path, ext: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            let match_ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map_or(false, |e| e.eq_ignore_ascii_case(ext));
            if match_ext {
                found.push(p.to_string_lossy().to_string());
            }
        }
    }
    found.sort();
    found
}

/// Checks whether optional local voice runtimes (`whisper.cpp` STT and `piper` TTS)
/// and model files are installed on `D:\PersonalAI\Runtime` (configurable via env vars)
/// without touching `C:`.
pub fn check_voice_status() -> VoiceStatus {
    let whisper_root = std::env::var("EVA_WHISPER_DIR")
        .unwrap_or_else(|_| DEFAULT_WHISPER_DIR.to_string());
    let piper_root = std::env::var("EVA_PIPER_DIR")
        .unwrap_or_else(|_| DEFAULT_PIPER_DIR.to_string());
    let w_dir = Path::new(&whisper_root);
    let p_dir = Path::new(&piper_root);

    let whisper_bin = find_first_existing(w_dir, &["whisper-cli.exe", "main.exe"]);
    let piper_bin = find_first_existing(p_dir, &["piper.exe"]);
    let whisper_models = list_files_with_ext(w_dir, "bin");
    let piper_models = list_files_with_ext(p_dir, "onnx");

    let whisper_ready = whisper_bin.is_some();
    let piper_ready = piper_bin.is_some();

    let note = if whisper_ready && piper_ready {
        "Both local STT (whisper.cpp) and TTS (piper) binaries detected.".to_string()
    } else {
        "Optional voice binaries not installed yet. Extract whisper.cpp (+ .bin model) into D:\\PersonalAI\\Runtime\\whisper.cpp and piper (+ .onnx voice model) into D:\\PersonalAI\\Runtime\\piper to enable local voice.".to_string()
    };

    VoiceStatus {
        whisper_dir: whisper_root,
        whisper_ready,
        whisper_binary: whisper_bin.map(|p| p.to_string_lossy().to_string()),
        whisper_models,
        piper_dir: piper_root,
        piper_ready,
        piper_binary: piper_bin.map(|p| p.to_string_lossy().to_string()),
        piper_models,
        note,
    }
}

/// Transcribes a local WAV file using `whisper.cpp` (`whisper-cli.exe` / `main.exe`) with no shell.
pub fn transcribe_wav(wav_path: &Path, model_override: Option<&Path>) -> Result<String> {
    if !wav_path.is_file() {
        bail!("Audio file not found: {}", wav_path.display());
    }
    let st = check_voice_status();
    let Some(bin) = st.whisper_binary else {
        bail!(
            "whisper.cpp binary not found in '{}'. Extract whisper-cli.exe (or main.exe) there first.",
            st.whisper_dir
        );
    };
    let model_path = match model_override {
        Some(m) => m.to_path_buf(),
        None => st
            .whisper_models
            .first()
            .map(PathBuf::from)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "No .bin Whisper model found in '{}'. Pass --model <path> or place a ggml-*.bin model there.",
                    st.whisper_dir
                )
            })?,
    };
    if !model_path.is_file() {
        bail!("Whisper model not found: {}", model_path.display());
    }

    let output = Command::new(&bin)
        .args([
            "-m",
            &model_path.to_string_lossy(),
            "-f",
            &wav_path.to_string_lossy(),
            "-nt",
        ])
        .output()?;
    if !output.status.success() {
        bail!(
            "whisper.cpp failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Synthesizes text to a local WAV file using `piper.exe` (piping text via stdin, no shell).
pub fn synthesize_speech(
    text: &str,
    out_wav: &Path,
    model_override: Option<&Path>,
) -> Result<PathBuf> {
    let clean = text.trim();
    if clean.is_empty() {
        bail!("Text to synthesize cannot be empty.");
    }
    let st = check_voice_status();
    let Some(bin) = st.piper_binary else {
        bail!(
            "piper.exe not found in '{}'. Extract piper there first.",
            st.piper_dir
        );
    };
    let model_path = match model_override {
        Some(m) => m.to_path_buf(),
        None => st
            .piper_models
            .first()
            .map(PathBuf::from)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "No .onnx Piper voice model found in '{}'. Pass --model <path> or place an .onnx model there.",
                    st.piper_dir
                )
            })?,
    };
    if !model_path.is_file() {
        bail!("Piper voice model not found: {}", model_path.display());
    }
    if let Some(parent) = out_wav.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut child = Command::new(&bin)
        .args([
            "--model",
            &model_path.to_string_lossy(),
            "--output_file",
            &out_wav.to_string_lossy(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(clean.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "piper.exe failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(out_wav.to_path_buf())
}

/// Plays a local WAV file via built-in Windows `System.Media.SoundPlayer` (env var, zero crates).
pub fn play_wav(wav_path: &Path) -> Result<()> {
    if !wav_path.is_file() {
        bail!("WAV file not found: {}", wav_path.display());
    }
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$p = New-Object System.Media.SoundPlayer $env:EVA_WAV_PATH; $p.PlaySync()",
        ])
        .env("EVA_WAV_PATH", wav_path)
        .status()?;
    if !status.success() {
        bail!("WAV playback failed.");
    }
    Ok(())
}

#[cfg(windows)]
mod mci {
    use anyhow::{bail, Result};
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    #[link(name = "winmm")]
    extern "system" {
        fn mciSendStringW(
            lpsz_command: *const u16,
            lpsz_return_string: *mut u16,
            cch_return: u32,
            hwnd_callback: isize,
        ) -> u32;
    }

    fn mci_cmd(cmd: &str) -> Result<()> {
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let code = unsafe { mciSendStringW(wide.as_ptr(), std::ptr::null_mut(), 0, 0) };
        if code != 0 {
            bail!("Windows audio recording command failed (MCI error {})", code);
        }
        Ok(())
    }

    pub fn record_wav(out_wav: &Path, seconds: u64) -> Result<()> {
        let secs = seconds.clamp(1, 20);
        let path_str = out_wav.to_string_lossy();
        if path_str.contains('"') {
            bail!("Output WAV path cannot contain quotes.");
        }
        if let Some(parent) = out_wav.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let _ = mci_cmd("close eva_ptt_rec");
        mci_cmd("open new type waveaudio alias eva_ptt_rec")?;
        let res = (|| -> Result<()> {
            mci_cmd("set eva_ptt_rec time format ms bitspersample 16 channels 1 samplespersec 16000 bytespersec 32000 alignment 2")?;
            mci_cmd("record eva_ptt_rec")?;
            thread::sleep(Duration::from_secs(secs));
            mci_cmd("stop eva_ptt_rec")?;
            mci_cmd(&format!("save eva_ptt_rec \"{}\"", path_str))?;
            Ok(())
        })();
        let _ = mci_cmd("close eva_ptt_rec");
        res
    }
}

#[cfg(not(windows))]
mod mci {
    use anyhow::{bail, Result};
    use std::path::Path;
    pub fn record_wav(_out_wav: &Path, _seconds: u64) -> Result<()> {
        bail!("Push-to-Talk microphone capture is implemented for Windows only.");
    }
}

/// Captures `seconds` (1..=20) of 16kHz 16-bit mono microphone audio into `out_wav`
/// using native `winmm.dll` (zero external crates).
pub fn record_wav_seconds(out_wav: &Path, seconds: u64) -> Result<PathBuf> {
    mci::record_wav(out_wav, seconds)?;
    Ok(out_wav.to_path_buf())
}

/// Records microphone audio and transcribes it locally with `whisper.cpp`.
pub fn push_to_talk_transcribe(seconds: u64, model_override: Option<&Path>) -> Result<String> {
    let wav = PathBuf::from(r"D:\PersonalAI\Cache\temp\eva_ptt.wav");
    record_wav_seconds(&wav, seconds)?;
    transcribe_wav(&wav, model_override)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_discovery_handles_missing_and_present_dirs() {
        let dir = std::env::temp_dir().join(format!("eva_voice_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("whisper-cli.exe"), b"stub").unwrap();
        std::fs::write(dir.join("ggml-tiny.en.bin"), b"model").unwrap();

        assert!(find_first_existing(&dir, &["whisper-cli.exe", "main.exe"]).is_some());
        assert_eq!(list_files_with_ext(&dir, "bin").len(), 1);
        assert!(list_files_with_ext(&dir, "onnx").is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transcribe_and_synthesize_reject_missing_inputs() {
        assert!(transcribe_wav(Path::new("nonexistent_eva_audio.wav"), None).is_err());
        assert!(synthesize_speech("   ", Path::new("out.wav"), None).is_err());
        assert!(record_wav_seconds(Path::new("bad\"quote.wav"), 2).is_err());
    }
}
