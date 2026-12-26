mod bridge;
mod capture;
mod config;
mod encoder;
mod error;
mod mcp;
mod recorder;
mod server;
mod types;

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tokio::time::{sleep, Duration};

use crate::config::AppConfig;
use crate::error::{CineCapError, Result};
use crate::server::AppState;
use crate::types::{
    AudioMode, CameraShotRequest, CaptureBackendKind, EncoderMode, FrameRequest, QualityPreset,
    RecordingRequest, TrimRequest,
};

#[derive(Parser)]
#[command(
    name = "cinecap",
    version,
    about = "Lightweight Rust video/game recorder & cinematic camera bridge for low-spec devices."
)]
struct Cli {
    /// Optional path to a custom config.toml file.
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// Emit machine-readable JSON where supported (great for terminal agents).
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the localhost REST + WebSocket daemon (needed for Roblox Studio bridge & shared state).
    Serve {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long, env = "CINECAP_TOKEN")]
        token: Option<String>,
    },
    /// Start the MCP server over stdio for IDEs and AI coding agents (Antigravity, Codex, Cursor, Claude Code, etc.).
    Mcp {
        /// Optional running daemon URL (e.g. http://127.0.0.1:47821). Auto-detected when omitted.
        #[arg(long)]
        daemon: Option<String>,
    },
    /// Check FFmpeg, encoders, audio devices, and capture readiness.
    Doctor,
    /// List capturable displays and windows.
    Targets,
    /// List selectable microphone and system loopback audio devices.
    Audio,
    /// List supported video encoders.
    Encoders,
    /// Record a display or window directly from the terminal.
    Record {
        #[arg(long)]
        target: Option<String>,
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long, value_enum)]
        audio: Option<AudioMode>,
        #[arg(long)]
        mic_device: Option<String>,
        #[arg(long)]
        system_device: Option<String>,
        #[arg(long, value_enum)]
        encoder: Option<EncoderMode>,
        #[arg(long, value_enum)]
        capture_backend: Option<CaptureBackendKind>,
        #[arg(long)]
        duration: Option<f64>,
        #[arg(long, short)]
        output: Option<String>,
    },
    /// Capture a single PNG/JPEG screenshot frame.
    Shot {
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long, default_value = "png")]
        format: String,
        #[arg(long, short)]
        output: Option<String>,
    },
    /// Trim a recorded video clip (uses fast stream copy by default).
    Trim {
        input: String,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: Option<f64>,
        #[arg(long)]
        duration: Option<f64>,
        #[arg(long, short)]
        output: Option<String>,
        #[arg(long)]
        reencode: bool,
    },
    /// Show status of a running cinecap daemon (or local configuration).
    Status {
        #[arg(long)]
        daemon: Option<String>,
    },
    /// Stop an active recording on a running cinecap daemon.
    Stop {
        #[arg(long)]
        daemon: Option<String>,
    },
    /// Queue a cinematic camera command on a running cinecap daemon (e.g. Roblox Studio plugin).
    Camera {
        /// Action: orbit, dolly, keyframes, set_camera, set_fov, set_dof, hide_ui, restore_ui, get_camera, stop.
        action: String,
        /// Optional JSON object with shot parameters.
        #[arg(long, default_value = "{}")]
        params: String,
        #[arg(long)]
        client_id: Option<String>,
        #[arg(long)]
        daemon: Option<String>,
    },
    /// Manage cinecap configuration.
    Config {
        /// Write default config to ~/.cinecap/config.toml.
        #[arg(long)]
        init: bool,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    // Always route logs to stderr so stdout stays strictly clean for JSON and MCP stdio.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = run(cli).await {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let mut cfg = AppConfig::load(cli.config.as_deref())?;
    let json_mode = cli.json;

    match cli.command {
        Commands::Serve { host, port, token } => {
            if let Some(h) = host {
                cfg.host = h;
            }
            if let Some(p) = port {
                cfg.port = p;
            }
            if token.is_some() {
                cfg.auth_token = token;
            }
            server::run_server(cfg).await
        }
        Commands::Mcp { daemon } => mcp::run_mcp_stdio(cfg, daemon).await,
        Commands::Doctor => {
            let state = AppState::new(cfg);
            let report = state.recorder.doctor();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("cinecap doctor ({}/{})", report.os, report.arch);
                println!(
                    "  FFmpeg:       {}",
                    if report.ffmpeg_found {
                        report
                            .ffmpeg_version
                            .unwrap_or_else(|| report.ffmpeg_path.unwrap_or_default())
                    } else {
                        "NOT FOUND".to_string()
                    }
                );
                println!("  Encoder:      {}", report.default_encoder);
                println!("  Targets:      {}", report.targets_count);
                println!(
                    "  Audio:        {} device(s) (mic: {}, system loopback: {})",
                    report.audio_devices_count, report.has_mic_audio, report.has_loopback_audio
                );
                for note in report.notes {
                    println!("  Note:         {note}");
                }
            }
            Ok(())
        }
        Commands::Targets => {
            let state = AppState::new(cfg);
            let list = state.recorder.list_targets()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                for t in list {
                    let proc_tag = t
                        .process_name
                        .as_deref()
                        .map(|p| format!(" [{p}]"))
                        .unwrap_or_default();
                    println!(
                        "{:<16} {:<7} {}x{} {}{}",
                        t.id,
                        format!("{:?}", t.kind).to_lowercase(),
                        t.bounds.width,
                        t.bounds.height,
                        t.title,
                        proc_tag
                    );
                }
            }
            Ok(())
        }
        Commands::Audio => {
            let state = AppState::new(cfg);
            let list = state.recorder.list_audio();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else if list.is_empty() {
                println!("No audio devices detected.");
            } else {
                for d in list {
                    println!(
                        "{:<8} {:<12} {}",
                        format!("{:?}", d.kind).to_lowercase(),
                        d.backend,
                        d.name
                    );
                }
            }
            Ok(())
        }
        Commands::Encoders => {
            let state = AppState::new(cfg);
            let list = state.recorder.list_encoders();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                for e in list {
                    println!(
                        "{:<12} {:<11} {:<8} {}",
                        e.name,
                        if e.available { "available" } else { "missing" },
                        if e.hardware { "hw" } else { "sw" },
                        e.description
                    );
                }
            }
            Ok(())
        }
        Commands::Record {
            target,
            preset,
            fps,
            width,
            height,
            audio,
            mic_device,
            system_device,
            encoder,
            capture_backend,
            duration,
            output,
        } => {
            let state = AppState::new(cfg);
            let info = state
                .recorder
                .start_recording(RecordingRequest {
                    target,
                    preset,
                    fps,
                    width,
                    height,
                    crf: None,
                    audio,
                    mic_device,
                    system_device,
                    encoder,
                    capture_backend,
                    draw_mouse: None,
                    duration_secs: duration,
                    output,
                })
                .await?;
            if !json_mode {
                eprintln!(
                    "Recording '{}' -> {} ({}x{} @ {}fps, encoder={}, audio={:?}). Press Ctrl+C to stop.",
                    info.target, info.output_path, info.width, info.height, info.fps, info.encoder, info.audio
                );
            }
            if let Some(secs) = duration {
                sleep(Duration::from_secs_f64(secs.max(0.2))).await;
            } else {
                let _ = tokio::signal::ctrl_c().await;
            }
            let stopped = state.recorder.stop_recording().await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&stopped)?);
            } else {
                println!(
                    "Saved {} ({:.1}s, {} bytes)",
                    stopped.output_path, stopped.duration_secs, stopped.file_size_bytes
                );
            }
            Ok(())
        }
        Commands::Shot {
            target,
            width,
            format,
            output,
        } => {
            let state = AppState::new(cfg);
            let res = state
                .recorder
                .capture_frame(FrameRequest {
                    target,
                    width,
                    format: Some(format),
                    output,
                    include_base64: false,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Saved frame: {} ({} bytes)",
                    res.output_path, res.file_size_bytes
                );
            }
            Ok(())
        }
        Commands::Trim {
            input,
            start,
            end,
            duration,
            output,
            reencode,
        } => {
            let state = AppState::new(cfg);
            let res = state
                .recorder
                .trim_clip(TrimRequest {
                    input,
                    start_secs: start,
                    end_secs: end,
                    duration_secs: duration,
                    output,
                    stream_copy: !reencode,
                })
                .await?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Saved trimmed clip: {} ({} bytes)",
                    res.path, res.size_bytes
                );
            }
            Ok(())
        }
        Commands::Status { daemon } => {
            let base = daemon.unwrap_or_else(|| cfg.daemon_url());
            let val = daemon_get(&base, "/api/v1/status", cfg.auth_token.as_deref()).await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
            Ok(())
        }
        Commands::Stop { daemon } => {
            let base = daemon.unwrap_or_else(|| cfg.daemon_url());
            let val = daemon_post(
                &base,
                "/api/v1/record/stop",
                &serde_json::json!({}),
                cfg.auth_token.as_deref(),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
            Ok(())
        }
        Commands::Camera {
            action,
            params,
            client_id,
            daemon,
        } => {
            let base = daemon.unwrap_or_else(|| cfg.daemon_url());
            let parsed_params: serde_json::Value = serde_json::from_str(&params).map_err(|e| {
                CineCapError::InvalidInput(format!("Invalid JSON for --params: {e}"))
            })?;
            let req = CameraShotRequest {
                client_id,
                action,
                params: parsed_params,
            };
            let val = daemon_post(
                &base,
                "/api/v1/camera/shot",
                &req,
                cfg.auth_token.as_deref(),
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&val)?);
            Ok(())
        }
        Commands::Config { init } => {
            if init {
                let path = cfg.save(cli.config.as_deref())?;
                println!("Wrote default config to {}", path.display());
            } else {
                let raw =
                    toml::to_string_pretty(&cfg).map_err(|e| CineCapError::Toml(e.to_string()))?;
                println!("{raw}");
            }
            Ok(())
        }
    }
}

async fn daemon_get(base: &str, path: &str, token: Option<&str>) -> Result<serde_json::Value> {
    let client = reqwest::Client::new();
    let mut req = client.get(format!("{}{}", base.trim_end_matches('/'), path));
    if let Some(t) = token.filter(|s| !s.trim().is_empty()) {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.map_err(|e| {
        CineCapError::Daemon(format!(
            "Could not reach cinecap daemon at {base} ({e}). Start it with `cinecap serve`."
        ))
    })?;
    Ok(resp.json().await?)
}

async fn daemon_post<T: serde::Serialize>(
    base: &str,
    path: &str,
    body: &T,
    token: Option<&str>,
) -> Result<serde_json::Value> {
    let client = reqwest::Client::new();
    let mut req = client
        .post(format!("{}{}", base.trim_end_matches('/'), path))
        .json(body);
    if let Some(t) = token.filter(|s| !s.trim().is_empty()) {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.map_err(|e| {
        CineCapError::Daemon(format!(
            "Could not reach cinecap daemon at {base} ({e}). Start it with `cinecap serve`."
        ))
    })?;
    Ok(resp.json().await?)
}
