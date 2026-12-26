# CineCap Bridge for Roblox Studio

A lightweight local Luau plugin that connects Roblox Studio's camera (`workspace.CurrentCamera`) to `cinecap serve` over `localhost` HTTP so you and your AI coding agent can compose and record smooth cinematic shots.

## Install (3 steps)

1. Copy [`CineCapBridge.lua`](./CineCapBridge.lua) into your Roblox Studio plugins folder:
   - **Windows:** `%LOCALAPPDATA%\Roblox\Plugins\CineCapBridge.lua`
   - **macOS:** `~/Documents/Roblox/Plugins/CineCapBridge.lua`
2. Restart Roblox Studio (or open **Plugins → Plugins Folder** and reload).
3. Start the daemon on your computer:
   ```bash
   cinecap serve
   ```
   Then click **CineCap Bridge** in the Roblox Studio toolbar.

> Note: Ensure **Game Settings → Security → Allow HTTP Requests** is enabled if your Studio version requires it for plugin requests to `127.0.0.1`.

## Supported camera actions

| Action | Description |
| --- | --- |
| `get_camera` | Reports current camera position, look vector, FOV, and selected part/model center |
| `set_camera` | Instantly frames the camera (`position`, `look_at`, optional `fov`) |
| `orbit` | Smooth circular orbit around `center` (or currently selected Part/Model) |
| `dolly` | Smooth linear push-in / pull-out / pan from `from` to `to` |
| `keyframes` | Multi-point cinematic path (`keyframes: [{ position, look_at, fov, duration }]`) |
| `set_fov` | Adjusts camera field of view (`20`–`110`) |
| `set_dof` | Adds/updates/disables a tagged `DepthOfFieldEffect` |
| `hide_ui` / `restore_ui` | Toggles `StarterGui.ShowDevelopmentGui` during captures |
| `stop` | Cancels the current camera move and restores `CameraType` |
