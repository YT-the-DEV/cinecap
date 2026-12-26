# cinecap

**Lightweight open-source video & game recorder built in Rust for low-spec devices** — pluggable into any IDE, AI coding agent (**MCP**, **REST API**, **WebSocket**, **CLI**), and **Roblox Studio** for automated cinematic camera shots.

[![CI](https://github.com/YT-the-DEV/cinecap/actions/workflows/ci.yml/badge.svg)](https://github.com/YT-the-DEV/cinecap/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

---

## Why cinecap?

Most screen recorders and automation tools eat significant RAM and CPU before you even hit record. **cinecap** ships as a single lean Rust binary (no Electron, no Chromium, no bloated background runtime) designed to stay fast and light on **low-spec PCs**:

- **Built for low-spec devices:** Defaults to `low` preset (`720p @ 30fps`), streams straight to FFmpeg (tiny RAM footprint), auto-detects hardware encoders (**Intel QSV**, **AMD AMF**, **NVIDIA NVENC**) with `libx264 -preset ultrafast` fallback, and uses a disk-backed rolling replay buffer instead of holding raw frames in memory.
- **Selectable audio:** Choose `none`, `system` (game/app loopback), `mic`, or `both` (mixed cleanly into one MP4) with selectable devices per recording.
- **Pluggable to any IDE & AI coding agent:**
  - **MCP Server (`cinecap mcp`)** over stdio — works with Antigravity, Codex CLI, Claude Code, Cursor, VS Code, Windsurf, Cline, and any MCP-compatible agent.
  - **REST API + WebSocket (`cinecap serve`)** on `127.0.0.1:47821` — optional Bearer token auth (`--token` / `CINECAP_TOKEN`).
  - **CLI (`cinecap ... --json`)** — easy for terminal agents and scripts.
- **AI vision feedback:** `cinecap_capture_frame` grabs a downscaled screenshot and returns it directly as an MCP image content block so coding agents can inspect framing before recording.
- **Cinematic camera shots (Roblox Studio):** Includes a companion **Luau Studio plugin** (`plugins/roblox-studio/CineCapBridge.lua`) for smooth `orbit`, `dolly`, multi-point `keyframes`, FOV/DepthOfField control, UI hiding, and synchronized one-call shot recording.

---

## Quick Start

### 1. Get `cinecap`

- **Download prebuilt Windows `.exe`:** Grab the latest `cinecap-windows-x86_64` artifact from [GitHub Actions](https://github.com/YT-the-DEV/cinecap/actions) (or Releases once tagged), and add the folder containing `cinecap.exe` to your `PATH`.
- **Or build from source:**
  ```bash
  git clone https://github.com/YT-the-DEV/cinecap.git
  cd cinecap
  cargo build --release
  ```

### 2. Install FFmpeg

`cinecap` uses FFmpeg for low-overhead capture, encoding, frame grabbing, and stream-copy trimming.

- **Windows:**
  ```powershell
  winget install Gyan.FFmpeg
  ```
  *(Or simply place `ffmpeg.exe` in the same folder as `cinecap.exe`.)*
- **Linux (Debian/Ubuntu):** `sudo apt install ffmpeg`
- **macOS:** `brew install ffmpeg`

### 3. Verify your setup

```bash
cinecap doctor
cinecap targets
cinecap audio
cinecap encoders
```

---

## Plugging into IDEs & Coding Agents (MCP)

`cinecap mcp` runs over **stdio**. If `cinecap serve` is already running on `127.0.0.1:47821`, `cinecap mcp` automatically proxies to it so your IDE agent, terminal commands, and Roblox Studio plugin all share live state. Otherwise it runs standalone.

Ready-to-copy templates are in [`integrations/`](./integrations/).

### Antigravity / Cursor / generic `mcpServers`

```json
{
  "mcpServers": {
    "cinecap": {
      "command": "cinecap",
      "args": ["mcp"]
    }
  }
}
```

### Codex CLI (`~/.codex/config.toml`)

```toml
[mcp_servers.cinecap]
command = "cinecap"
args = ["mcp"]
```

### Claude Code

```bash
claude mcp add cinecap -- cinecap mcp
```

### VS Code (`.vscode/mcp.json`)

```json
{
  "servers": {
    "cinecap": {
      "type": "stdio",
      "command": "cinecap",
      "args": ["mcp"]
    }
  }
}
```

### Exposed MCP tools

| Tool | Purpose |
| --- | --- |
| `cinecap_status` | Active recording and replay buffer status |
| `cinecap_doctor` | Environment, FFmpeg, encoder, and audio readiness |
| `cinecap_list_targets` | Open windows and displays |
| `cinecap_list_audio_devices` | Selectable mic and system loopback devices |
| `cinecap_list_encoders` | Available H.264 encoders (`qsv`, `amf`, `nvenc`, `x264`) |
| `cinecap_start_recording` | Start recording with target, preset, FPS, resolution, encoder, and audio mode |
| `cinecap_stop_recording` | Stop gracefully and finalize MP4 |
| `cinecap_capture_frame` | Capture a screenshot frame (optionally returned as inline image) |
| `cinecap_replay_control` | `start`, `save`, or `stop` the rolling replay buffer |
| `cinecap_trim_clip` | Trim a clip (fast stream copy by default) |
| `cinecap_list_recordings` | List saved clips and screenshots |
| `cinecap_bridge_clients` | List connected camera bridge plugins |
| `cinecap_camera_shot` | Queue camera/scene commands for Roblox Studio |
| `cinecap_cinematic_record` | Synchronized start record → move camera → stop record |

---

## CLI Usage (for humans & terminal agents)

```bash
# List screens and windows (use --json for machine-readable output)
cinecap targets --json

# Record a window with the default low-spec preset (720p @ 30fps, auto hardware encoder)
cinecap record --target "Roblox Studio" --preset low --duration 10

# Record with selectable audio: none | system | mic | both
cinecap record --target desktop --audio mic
cinecap record --target desktop --audio system
cinecap record --target desktop --audio both --mic-device "Microphone" --system-device "Stereo Mix"

# Grab a single screenshot frame for quick inspection
cinecap shot --target "Roblox Studio" --width 960 --output preview.png

# Trim fast without re-encoding
cinecap trim clip.mp4 --start 2 --end 8 --output highlight.mp4

# Write editable defaults to ~/.cinecap/config.toml
cinecap config --init
```

> **Windows system audio note (v0.1):** DirectShow capture of game/system audio uses a loopback input such as **Stereo Mix** (in Windows Sound settings) or a virtual cable (e.g., VB-Cable). Native zero-config WASAPI loopback is planned for v0.2.

---

## Roblox Studio Cinematic Shots

1. Start the local daemon:
   ```bash
   cinecap serve
   ```
2. Install [`plugins/roblox-studio/CineCapBridge.lua`](./plugins/roblox-studio/CineCapBridge.lua) into your Roblox Studio plugins folder (see [plugin instructions](./plugins/roblox-studio/README.md)).
3. Click **CineCap Bridge** in the Roblox Studio toolbar.
4. Trigger a synchronized cinematic orbit shot (via REST, CLI, or your AI agent's `cinecap_cinematic_record` tool):
   ```bash
   curl -X POST http://127.0.0.1:47821/api/v1/camera/cinematic-record \
     -H "Content-Type: application/json" \
     -d @integrations/example-shot.json
   ```

---

## REST API & WebSocket (`127.0.0.1:47821`)

All endpoints bind strictly to `127.0.0.1` by default. Pass `--token <secret>` (or set `CINECAP_TOKEN`) to require `Authorization: Bearer <secret>`.

- `GET  /api/v1/health`
- `GET  /api/v1/doctor`
- `GET  /api/v1/targets`
- `GET  /api/v1/audio`
- `GET  /api/v1/encoders`
- `GET  /api/v1/status`
- `POST /api/v1/record/start`
- `POST /api/v1/record/stop`
- `POST /api/v1/frame` *(supports `?raw=true` to return image bytes directly)*
- `POST /api/v1/replay/start` · `/save` · `/stop`
- `POST /api/v1/clips/trim` · `/concat` · `/speed`
- `GET  /api/v1/recordings`
- `POST /api/v1/bridge/register` · `GET /api/v1/bridge/poll` · `POST /api/v1/bridge/event` · `GET /api/v1/bridge/clients`
- `POST /api/v1/camera/shot`
- `POST /api/v1/camera/cinematic-record`
- `GET  /ws` *(live event stream)*

---

## Status & Roadmap

**v0.1.0 (current):**
- Native Win32 window & monitor enumeration (`windows-sys`), Unix fallback (`xrandr`/`wmctrl`)
- FFmpeg capture engine (`gdigrab`, optional `ddagrab`, `x11grab`, `avfoundation`) with hardware encoder probing (`h264_qsv`, `h264_amf`, `h264_nvenc`, `libx264` ultrafast fallback)
- Selectable audio (`none` / `system` / `mic` / `both`), disk-backed replay buffer, clip trimming/concat/speed
- Stdio MCP server, localhost REST/WebSocket daemon, CLI, and Roblox Studio Luau camera bridge

**Planned for v0.2:**
- Native Windows Graphics Capture (WGC) backend for smoother DX11/DX12 game capture
- Zero-config WASAPI system-audio loopback on Windows (no Stereo Mix / virtual cable needed)
- Optional global hotkeys & lightweight native tray icon
- Additional camera bridge plugins (Godot, Unity, Unreal Engine, Blender)

> **Fair play note:** Camera bridge plugins are designed for editors, sandbox tools, single-player workflows, and official plugin APIs — not for injecting into protected multiplayer games with anti-cheat.

---

## Contributing & License

Contributions, bug reports, and test results on different low-spec hardware are very welcome! See [CONTRIBUTING.md](./CONTRIBUTING.md).

Released under the [MIT License](./LICENSE).
