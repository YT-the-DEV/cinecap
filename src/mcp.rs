use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::config::AppConfig;
use crate::error::{CineCapError, Result};
use crate::server::{execute_cinematic_record, AppState};
use crate::types::{
    CameraShotRequest, CinematicRecordRequest, FrameRequest, RecordingRequest, ReplaySaveRequest,
    ReplayStartRequest, TrimRequest,
};

const PROTOCOL_VERSION: &str = "2024-11-05";

enum BackendMode {
    Daemon {
        base_url: String,
        client: reqwest::Client,
        token: Option<String>,
    },
    Local(AppState),
}

pub async fn run_mcp_stdio(config: AppConfig, daemon_override: Option<String>) -> Result<()> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    let probe_url = daemon_override
        .clone()
        .unwrap_or_else(|| config.daemon_url())
        .trim_end_matches('/')
        .to_string();

    let use_daemon = if daemon_override.is_some() {
        true
    } else {
        http.get(format!("{probe_url}/api/v1/health"))
            .timeout(Duration::from_millis(250))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    };

    let backend = if use_daemon {
        tracing::info!("MCP server proxying to daemon at {probe_url}");
        BackendMode::Daemon {
            base_url: probe_url,
            client: http,
            token: config.auth_token.clone().filter(|s| !s.trim().is_empty()),
        }
    } else {
        tracing::info!("MCP server running in standalone local mode");
        BackendMode::Local(AppState::new(config))
    };

    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                write_json_line(&mut stdout, &err_resp).await?;
                continue;
            }
        };

        if let Some(resp) = handle_rpc(&backend, parsed).await {
            write_json_line(&mut stdout, &resp).await?;
        }
    }

    Ok(())
}

async fn write_json_line(stdout: &mut tokio::io::Stdout, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    stdout.write_all(&bytes).await?;
    stdout.flush().await?;
    Ok(())
}

async fn handle_rpc(backend: &BackendMode, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications have no id and expect no reply.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "cinecap",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        })),
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions() }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(backend, name, args).await {
                Ok(content) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": content,
                        "isError": false
                    }
                })),
                Err(e) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": e.to_string() }],
                        "isError": true
                    }
                })),
            }
        }
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        })),
    }
}

async fn call_tool(backend: &BackendMode, name: &str, args: Value) -> Result<Vec<Value>> {
    match name {
        "cinecap_status" => text_json(
            dispatch_get(backend, "/api/v1/status", |s| async move {
                Ok(serde_json::to_value(s.recorder.status().await)?)
            })
            .await?,
        ),
        "cinecap_doctor" => text_json(
            dispatch_get(backend, "/api/v1/doctor", |s| async move {
                Ok(serde_json::to_value(s.recorder.doctor())?)
            })
            .await?,
        ),
        "cinecap_list_targets" => text_json(
            dispatch_get(backend, "/api/v1/targets", |s| async move {
                Ok(serde_json::to_value(s.recorder.list_targets()?)?)
            })
            .await?,
        ),
        "cinecap_list_audio_devices" => text_json(
            dispatch_get(backend, "/api/v1/audio", |s| async move {
                Ok(serde_json::to_value(s.recorder.list_audio())?)
            })
            .await?,
        ),
        "cinecap_list_encoders" => text_json(
            dispatch_get(backend, "/api/v1/encoders", |s| async move {
                Ok(serde_json::to_value(s.recorder.list_encoders())?)
            })
            .await?,
        ),
        "cinecap_list_recordings" => text_json(
            dispatch_get(backend, "/api/v1/recordings", |s| async move {
                Ok(serde_json::to_value(s.recorder.list_recordings().await?)?)
            })
            .await?,
        ),
        "cinecap_bridge_clients" => text_json(
            dispatch_get(backend, "/api/v1/bridge/clients", |s| async move {
                Ok(serde_json::to_value(s.bridge.list_clients().await)?)
            })
            .await?,
        ),
        "cinecap_start_recording" => {
            let req: RecordingRequest = serde_json::from_value(args)?;
            let val = dispatch_post(backend, "/api/v1/record/start", req, |s, req| async move {
                Ok(serde_json::to_value(
                    s.recorder.start_recording(req).await?,
                )?)
            })
            .await?;
            text_json(val)
        }
        "cinecap_stop_recording" => {
            let val = dispatch_post(
                backend,
                "/api/v1/record/stop",
                json!({}),
                |s, _| async move { Ok(serde_json::to_value(s.recorder.stop_recording().await?)?) },
            )
            .await?;
            text_json(val)
        }
        "cinecap_capture_frame" => {
            let include_image = args
                .get("include_image")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut req: FrameRequest = serde_json::from_value(args)?;
            req.include_base64 = include_image;
            let val = dispatch_post(backend, "/api/v1/frame", req, |s, req| async move {
                Ok(serde_json::to_value(s.recorder.capture_frame(req).await?)?)
            })
            .await?;
            let mut content = Vec::new();
            let b64 = val.get("base64").and_then(Value::as_str).map(String::from);
            let mime = val
                .get("mime_type")
                .and_then(Value::as_str)
                .unwrap_or("image/png")
                .to_string();
            let mut summary = val.clone();
            if let Some(obj) = summary.as_object_mut() {
                obj.remove("base64");
            }
            content.push(json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&summary)?
            }));
            if let Some(data) = b64 {
                content.push(json!({
                    "type": "image",
                    "data": data,
                    "mimeType": mime
                }));
            }
            Ok(content)
        }
        "cinecap_replay_control" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            match action.as_str() {
                "start" => {
                    let req: ReplayStartRequest = serde_json::from_value(args)?;
                    let val =
                        dispatch_post(backend, "/api/v1/replay/start", req, |s, req| async move {
                            Ok(serde_json::to_value(s.recorder.start_replay(req).await?)?)
                        })
                        .await?;
                    text_json(val)
                }
                "save" => {
                    let req: ReplaySaveRequest = serde_json::from_value(args)?;
                    let val =
                        dispatch_post(backend, "/api/v1/replay/save", req, |s, req| async move {
                            Ok(serde_json::to_value(s.recorder.save_replay(req).await?)?)
                        })
                        .await?;
                    text_json(val)
                }
                "stop" => {
                    let val = dispatch_post(
                        backend,
                        "/api/v1/replay/stop",
                        json!({}),
                        |s, _| async move {
                            let clean = s.recorder.stop_replay().await?;
                            Ok(json!({ "stopped": true, "clean_exit": clean }))
                        },
                    )
                    .await?;
                    text_json(val)
                }
                _ => Err(CineCapError::InvalidInput(
                    "replay action must be one of: start, save, stop.".to_string(),
                )),
            }
        }
        "cinecap_trim_clip" => {
            let req: TrimRequest = serde_json::from_value(args)?;
            let val = dispatch_post(backend, "/api/v1/clips/trim", req, |s, req| async move {
                Ok(serde_json::to_value(s.recorder.trim_clip(req).await?)?)
            })
            .await?;
            text_json(val)
        }
        "cinecap_camera_shot" => {
            let req: CameraShotRequest = serde_json::from_value(args)?;
            let val = dispatch_post(backend, "/api/v1/camera/shot", req, |s, req| async move {
                let (client_id, command, _rx) = s.bridge.enqueue_shot(req).await?;
                Ok(json!({ "client_id": client_id, "command": command }))
            })
            .await?;
            text_json(val)
        }
        "cinecap_cinematic_record" => {
            let req: CinematicRecordRequest = serde_json::from_value(args)?;
            let val = dispatch_post(
                backend,
                "/api/v1/camera/cinematic-record",
                req,
                |s, req| async move {
                    Ok(serde_json::to_value(
                        execute_cinematic_record(&s, req).await?,
                    )?)
                },
            )
            .await?;
            text_json(val)
        }
        other => Err(CineCapError::InvalidInput(format!("Unknown tool: {other}"))),
    }
}

fn text_json(val: Value) -> Result<Vec<Value>> {
    Ok(vec![json!({
        "type": "text",
        "text": serde_json::to_string_pretty(&val)?
    })])
}

async fn dispatch_get<F, Fut>(backend: &BackendMode, path: &str, local: F) -> Result<Value>
where
    F: FnOnce(AppState) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    match backend {
        BackendMode::Local(state) => local(state.clone()).await,
        BackendMode::Daemon {
            base_url,
            client,
            token,
        } => {
            let mut req = client.get(format!("{base_url}{path}"));
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await?;
            parse_daemon_response(resp).await
        }
    }
}

async fn dispatch_post<T, F, Fut>(
    backend: &BackendMode,
    path: &str,
    body: T,
    local: F,
) -> Result<Value>
where
    T: serde::Serialize,
    F: FnOnce(AppState, T) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    match backend {
        BackendMode::Local(state) => local(state.clone(), body).await,
        BackendMode::Daemon {
            base_url,
            client,
            token,
        } => {
            let mut req = client.post(format!("{base_url}{path}")).json(&body);
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await?;
            parse_daemon_response(resp).await
        }
    }
}

async fn parse_daemon_response(resp: reqwest::Response) -> Result<Value> {
    let status = resp.status();
    let val: Value = resp
        .json()
        .await
        .unwrap_or_else(|_| json!({ "error": format!("HTTP {status}") }));
    if !status.is_success() {
        let msg = val
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Daemon request failed")
            .to_string();
        return Err(CineCapError::Daemon(msg));
    }
    Ok(val)
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "cinecap_status",
            "description": "Get active recording status, replay buffer state, and output directory.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_doctor",
            "description": "Check FFmpeg availability, hardware encoders (QSV/AMF/NVENC/x264), audio devices, and capture readiness.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_list_targets",
            "description": "List capturable displays and application/game windows (including Roblox Studio).",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_list_audio_devices",
            "description": "List selectable microphone and system loopback audio devices.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_list_encoders",
            "description": "List supported H.264 video encoders and whether FFmpeg exposes them.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_start_recording",
            "description": "Start recording a display or window with selectable preset, FPS, resolution, encoder, and audio mode (none|system|mic|both).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Target ID, 'desktop', or window title substring." },
                    "preset": { "type": "string", "enum": ["low", "balanced", "high"] },
                    "fps": { "type": "integer", "minimum": 5, "maximum": 120 },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "audio": { "type": "string", "enum": ["none", "system", "mic", "both"] },
                    "mic_device": { "type": "string" },
                    "system_device": { "type": "string" },
                    "encoder": { "type": "string", "enum": ["auto", "qsv", "amf", "nvenc", "x264"] },
                    "duration_secs": { "type": "number" },
                    "output": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "cinecap_stop_recording",
            "description": "Gracefully stop the active recording and finalize the MP4 file.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_capture_frame",
            "description": "Capture a single screenshot frame so the AI can inspect framing before recording.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "width": { "type": "integer", "description": "Optional downscale width (e.g. 960) to save tokens." },
                    "format": { "type": "string", "enum": ["png", "jpg"] },
                    "output": { "type": "string" },
                    "include_image": { "type": "boolean", "default": true }
                }
            }
        }),
        json!({
            "name": "cinecap_replay_control",
            "description": "Control the low-RAM disk-backed rolling replay buffer (start, save last N seconds, stop).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["start", "save", "stop"] },
                    "target": { "type": "string" },
                    "window_secs": { "type": "integer" },
                    "last_secs": { "type": "integer" },
                    "audio": { "type": "string", "enum": ["none", "system", "mic", "both"] },
                    "output": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "cinecap_trim_clip",
            "description": "Trim a recorded video clip (uses fast stream copy by default for low-spec devices).",
            "inputSchema": {
                "type": "object",
                "required": ["input", "start_secs"],
                "properties": {
                    "input": { "type": "string" },
                    "start_secs": { "type": "number" },
                    "end_secs": { "type": "number" },
                    "duration_secs": { "type": "number" },
                    "output": { "type": "string" },
                    "stream_copy": { "type": "boolean", "default": true }
                }
            }
        }),
        json!({
            "name": "cinecap_list_recordings",
            "description": "List saved video clips and screenshots in the cinecap output directory.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_bridge_clients",
            "description": "List connected camera bridge plugins (e.g. Roblox Studio).",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cinecap_camera_shot",
            "description": "Queue a camera/scene command for a connected Roblox Studio bridge plugin (orbit, dolly, keyframes, set_camera, set_fov, set_dof, hide_ui, restore_ui, get_camera, stop).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "client_id": { "type": "string" },
                    "action": { "type": "string" },
                    "params": { "type": "object" }
                }
            }
        }),
        json!({
            "name": "cinecap_cinematic_record",
            "description": "Synchronized cinematic shot: starts recording, triggers a Roblox Studio camera move, waits for completion, and stops cleanly.",
            "inputSchema": {
                "type": "object",
                "required": ["shot"],
                "properties": {
                    "recording": { "type": "object" },
                    "shot": {
                        "type": "object",
                        "required": ["action"],
                        "properties": {
                            "client_id": { "type": "string" },
                            "action": { "type": "string" },
                            "params": { "type": "object" }
                        }
                    },
                    "pre_roll_secs": { "type": "number", "default": 0.35 },
                    "post_roll_secs": { "type": "number", "default": 0.5 },
                    "max_wait_secs": { "type": "number", "default": 12.0 }
                }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_tool_catalog_has_unique_names_and_schemas() {
        let tools = tool_definitions();
        assert!(tools.len() >= 12);
        let mut names = std::collections::HashSet::new();
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            assert!(names.insert(name.to_string()), "duplicate tool: {name}");
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }
}
