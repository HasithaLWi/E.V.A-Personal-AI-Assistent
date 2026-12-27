use std::path::Path;

fn main() {
    let payload = Path::new("payload/eva-payload.zip");
    if let Some(parent) = payload.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !payload.exists() {
        let _ = std::fs::write(payload, b"DEV_PLACEHOLDER");
    }
    println!("cargo:rerun-if-changed=payload/eva-payload.zip");
    tauri_build::build();
}
