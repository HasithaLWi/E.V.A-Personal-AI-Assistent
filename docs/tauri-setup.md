# Tauri 2 Desktop Wrapper Blueprint (Optional — Keeps `C:` Clean)

Right now E.V.A. ships a **zero-bloat embedded web dashboard** via `eva-daemon` (`http://127.0.0.1:18081`) with zero `node_modules` or WebView2 build overhead.

When you want a native Windows system-tray / desktop window using **Tauri 2**, keep `CARGO_HOME`, `TEMP`, and `target` on `D:`/`E:` (never `C:`):

```json
{
  "productName": "E.V.A.",
  "version": "0.3.0",
  "identifier": "local.eva.guardian",
  "build": {
    "frontendDist": "http://127.0.0.1:18081"
  },
  "app": {
    "windows": [
      {
        "title": "E.V.A. — Evolving Virtual Assistant",
        "width": 1180,
        "height": 780,
        "resizable": true
      }
    ]
  }
}
```

Or link `eva-core = { path = "../crates/eva-core" }` directly inside `src-tauri/Cargo.toml` to expose Tauri IPC commands without needing HTTP.
