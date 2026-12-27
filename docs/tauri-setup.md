# Tauri 2 Desktop Wrapper (Standalone — Keeps `C:` Clean)

Right now E.V.A. ships a **full embedded web Guardian + Chat + Feedback + Models dashboard** via `eva-daemon` (`http://127.0.0.1:18081`) with zero `node_modules` or WebView2 build overhead.

A standalone Tauri 2 shell scaffold is placed in [desktop-shell/src-tauri/](file:///e:/E.V.A/desktop-shell/src-tauri/tauri.conf.json), intentionally **excluded** from the root [Cargo.toml](file:///e:/E.V.A/Cargo.toml) workspace so regular `eva.cmd` builds never bloat `C:`.

When you have space / want a native desktop window:
```cmd
set CARGO_HOME=D:\PersonalAI\Cache\cargo
set CARGO_TARGET_DIR=D:\PersonalAI\Cache\tauri-target
set TEMP=D:\PersonalAI\Cache\temp
set TMP=D:\PersonalAI\Cache\temp
cd /d e:\E.V.A\desktop-shell\src-tauri
cargo build --release
```
Make sure `eva-daemon.exe` is running on `http://127.0.0.1:18081` so the window loads the live dashboard immediately.



