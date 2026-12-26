# Contributing to cinecap

Thanks for helping make screen recording and AI-driven cinematic capture lighter and more accessible for low-spec devices!

## Development setup

- **Rust** (stable, 2021 edition)
- **FFmpeg** on `PATH` (for live recording, frame capture, and clip editing)

Run checks locally:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Areas where contributions help most

- **Windows capture backends:** Native Windows Graphics Capture (WGC) for smoother game capture without `gdigrab` quirks.
- **Zero-config system audio:** Native WASAPI loopback capture so Windows users don't need Stereo Mix or a virtual cable.
- **More camera bridge plugins:** Companion plugins for Unity, Unreal Engine, Godot, or Blender using the same `/api/v1/bridge/*` endpoints.
- **Lightweight UX:** Optional global hotkeys or a tiny native system tray toggle.
- **Agent integration configs:** Verified setup templates for additional IDEs and terminal agents.

## Guidelines

1. Keep memory and CPU usage minimal — prefer streaming over large in-memory buffers.
2. Keep the core binary lean; avoid heavy embedded browser/UI frameworks.
3. Never use shell interpolation (`sh -c` / `cmd /C`) when invoking external binaries.
4. Keep localhost binding (`127.0.0.1`) as the default for security.
5. Open a PR with tests for new logic and clear notes on what OS/hardware you tested on.
