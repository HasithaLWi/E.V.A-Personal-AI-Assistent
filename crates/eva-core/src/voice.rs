use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct VoiceStatus {
    pub whisper_dir: String,
    pub whisper_ready: bool,
    pub piper_dir: String,
    pub piper_ready: bool,
    pub note: String,
}

/// Checks whether optional local voice runtimes (`whisper.cpp` STT and `piper` TTS)
/// are installed on `D:\PersonalAI\Runtime` without touching `C:`.
pub fn check_voice_status() -> VoiceStatus {
    let whisper_dir = r"D:\PersonalAI\Runtime\whisper.cpp";
    let piper_dir = r"D:\PersonalAI\Runtime\piper";
    let whisper_ready = Path::new(whisper_dir).join("whisper-cli.exe").exists()
        || Path::new(whisper_dir).join("main.exe").exists();
    let piper_ready = Path::new(piper_dir).join("piper.exe").exists();

    let note = if whisper_ready && piper_ready {
        "Both local STT (whisper.cpp) and TTS (piper) binaries detected.".to_string()
    } else {
        "Optional voice binaries not installed yet. Extract whisper.cpp into D:\\PersonalAI\\Runtime\\whisper.cpp and piper into D:\\PersonalAI\\Runtime\\piper to enable local voice.".to_string()
    };

    VoiceStatus {
        whisper_dir: whisper_dir.to_string(),
        whisper_ready,
        piper_dir: piper_dir.to_string(),
        piper_ready,
        note,
    }
}
