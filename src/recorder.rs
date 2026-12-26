use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{DateTime, Utc};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, Mutex};
use tokio::time::{timeout, Duration};
use uuid::Uuid;

use crate::capture::{default_backend, resolve_target, CaptureBackend};
use crate::config::AppConfig;
use crate::encoder::{
    backend_name, build_frame_args, build_record_args, build_replay_args, ffmpeg_version,
    find_ffmpeg, list_audio_devices, list_encoders, resolve_audio_selection, resolve_encoder,
    VideoSpec,
};
use crate::error::{CineCapError, Result};
use crate::types::{
    ActiveRecordingInfo, AudioDevice, AudioDeviceKind, AudioMode, CaptureTarget, ConcatRequest,
    DoctorReport, EncoderInfo, FrameRequest, FrameResult, RecordingRequest, RecordingStatus,
    ReplaySaveRequest, ReplayStartRequest, ReplayStatus, SavedRecording, SpeedRequest,
    StopRecordingResult, TrimRequest,
};

const MAX_LOG_LINES: usize = 32;
const REPLAY_SEGMENT_SECS: u32 = 5;

struct ActiveSession {
    id: String,
    output_path: PathBuf,
    target_label: String,
    fps: u32,
    width: u32,
    height: u32,
    audio: AudioMode,
    encoder: String,
    backend: String,
    started_at: DateTime<Utc>,
    pid: Option<u32>,
    child: Child,
    stdin: Option<ChildStdin>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

struct ReplaySession {
    buffer_dir: PathBuf,
    segment_secs: u32,
    max_segments: u32,
    encoder: String,
    started_at: DateTime<Utc>,
    child: Child,
    stdin: Option<ChildStdin>,
}

pub struct RecorderManager {
    config: AppConfig,
    backend: Box<dyn CaptureBackend>,
    active: Mutex<Option<ActiveSession>>,
    replay: Mutex<Option<ReplaySession>>,
    events: broadcast::Sender<serde_json::Value>,
}

impl RecorderManager {
    pub fn new(config: AppConfig, events: broadcast::Sender<serde_json::Value>) -> Self {
        Self {
            config,
            backend: default_backend(),
            active: Mutex::new(None),
            replay: Mutex::new(None),
            events,
        }
    }

    pub fn output_dir(&self) -> PathBuf {
        self.config.resolved_output_dir()
    }

    pub fn list_targets(&self) -> Result<Vec<CaptureTarget>> {
        self.backend.list_targets()
    }

    pub fn list_audio(&self) -> Vec<AudioDevice> {
        let ffmpeg = find_ffmpeg(self.config.ffmpeg_path.as_deref());
        list_audio_devices(ffmpeg.as_deref())
    }

    pub fn list_encoders(&self) -> Vec<EncoderInfo> {
        let ffmpeg = find_ffmpeg(self.config.ffmpeg_path.as_deref());
        list_encoders(ffmpeg.as_deref())
    }

    pub fn doctor(&self) -> DoctorReport {
        let ffmpeg = find_ffmpeg(self.config.ffmpeg_path.as_deref());
        let version = ffmpeg.as_deref().and_then(ffmpeg_version);
        let encoders = list_encoders(ffmpeg.as_deref());
        let audio = list_audio_devices(ffmpeg.as_deref());
        let targets = self.list_targets().unwrap_or_default();
        let has_loopback = audio.iter().any(|d| d.kind == AudioDeviceKind::System);
        let has_mic = audio.iter().any(|d| d.kind == AudioDeviceKind::Mic);
        let default_encoder = ffmpeg
            .as_deref()
            .map(|f| resolve_encoder(f, self.config.default_encoder).ffmpeg_name)
            .unwrap_or_else(|| "unavailable (install FFmpeg)".to_string());

        let mut notes = Vec::new();
        if ffmpeg.is_none() {
            notes.push(
                "FFmpeg not found. Install it (Windows: `winget install Gyan.FFmpeg`) or place `ffmpeg.exe` next to `cinecap.exe`."
                    .to_string(),
            );
        }
        if cfg!(target_os = "windows") && !has_loopback {
            notes.push(
                "No system loopback audio device detected yet. Enable 'Stereo Mix' or install a virtual audio cable (e.g. VB-Cable) to capture game/system audio."
                    .to_string(),
            );
        }
        if !has_mic {
            notes.push("No microphone device detected.".to_string());
        }
        notes.push(
            "Default preset is `low` (720p @ 30fps, hardware encoder auto-detect with ultrafast CPU fallback) for low-spec devices."
                .to_string(),
        );

        DoctorReport {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            ffmpeg_found: ffmpeg.is_some(),
            ffmpeg_path: ffmpeg.map(|p| p.to_string_lossy().to_string()),
            ffmpeg_version: version,
            default_encoder,
            encoders,
            audio_devices_count: audio.len(),
            has_loopback_audio: has_loopback,
            has_mic_audio: has_mic,
            targets_count: targets.len(),
            notes,
        }
    }

    pub async fn status(&self) -> RecordingStatus {
        let mut active_guard = self.active.lock().await;
        // Reap finished recordings automatically if FFmpeg already exited.
        if let Some(session) = active_guard.as_mut() {
            if let Ok(Some(_)) = session.child.try_wait() {
                *active_guard = None;
            }
        }
        let active = match active_guard.as_ref() {
            Some(s) => {
                let logs = s.logs.lock().await.iter().cloned().collect();
                Some(ActiveRecordingInfo {
                    id: s.id.clone(),
                    output_path: s.output_path.to_string_lossy().to_string(),
                    target: s.target_label.clone(),
                    fps: s.fps,
                    width: s.width,
                    height: s.height,
                    audio: s.audio,
                    encoder: s.encoder.clone(),
                    backend: s.backend.clone(),
                    started_at: s.started_at,
                    elapsed_secs: (Utc::now() - s.started_at).num_milliseconds().max(0) as f64
                        / 1000.0,
                    pid: s.pid,
                    last_logs: logs,
                })
            }
            None => None,
        };
        drop(active_guard);

        let replay_guard = self.replay.lock().await;
        let replay = match replay_guard.as_ref() {
            Some(r) => ReplayStatus {
                active: true,
                buffer_dir: Some(r.buffer_dir.to_string_lossy().to_string()),
                segment_secs: r.segment_secs,
                max_segments: r.max_segments,
                approx_window_secs: r.segment_secs * r.max_segments,
                encoder: Some(r.encoder.clone()),
                started_at: Some(r.started_at),
            },
            None => ReplayStatus {
                active: false,
                buffer_dir: None,
                segment_secs: REPLAY_SEGMENT_SECS,
                max_segments: (self.config.replay_window_secs / REPLAY_SEGMENT_SECS).max(2),
                approx_window_secs: self.config.replay_window_secs,
                encoder: None,
                started_at: None,
            },
        };

        RecordingStatus {
            recording: active.is_some(),
            active,
            replay,
            output_dir: self.output_dir().to_string_lossy().to_string(),
        }
    }

    pub async fn start_recording(&self, req: RecordingRequest) -> Result<ActiveRecordingInfo> {
        let mut active_guard = self.active.lock().await;
        if let Some(existing) = active_guard.as_mut() {
            if let Ok(None) = existing.child.try_wait() {
                return Err(CineCapError::AlreadyRecording(existing.id.clone()));
            }
            *active_guard = None;
        }

        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let targets = self.list_targets().unwrap_or_default();
        let target = resolve_target(&targets, req.target.as_deref())?;

        let preset = req.preset.unwrap_or(self.config.default_preset);
        let (def_w, def_h) = preset.default_dims();
        let width = req.width.unwrap_or(def_w).max(64);
        let height = req.height.unwrap_or(def_h).max(64);
        let fps = req
            .fps
            .unwrap_or_else(|| preset.default_fps())
            .clamp(5, 120);
        let crf = req
            .crf
            .unwrap_or_else(|| preset.default_crf())
            .clamp(10, 45);
        let draw_mouse = req.draw_mouse.unwrap_or(self.config.draw_mouse);
        let backend = req
            .capture_backend
            .unwrap_or(self.config.default_capture_backend);
        let audio_mode = req.audio.unwrap_or(self.config.default_audio);
        let audio_devices = if audio_mode != AudioMode::None {
            list_audio_devices(Some(&ffmpeg))
        } else {
            Vec::new()
        };
        let (mic_device, system_device) = resolve_audio_selection(
            audio_mode,
            req.mic_device
                .as_deref()
                .or(self.config.default_mic_device.as_deref()),
            req.system_device
                .as_deref()
                .or(self.config.default_system_device.as_deref()),
            &audio_devices,
        )?;

        let encoder = resolve_encoder(&ffmpeg, req.encoder.unwrap_or(self.config.default_encoder));
        let output_path = self.resolve_output_path(req.output.as_deref(), "rec", "mp4")?;
        let target_label = target
            .as_ref()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Primary Display".to_string());

        let spec = VideoSpec {
            target,
            width,
            height,
            fps,
            crf,
            preset,
            draw_mouse,
            backend,
            encoder: encoder.clone(),
            mic_device,
            system_device,
            duration_secs: req.duration_secs,
            output_path: output_path.clone(),
        };

        let args = build_record_args(&spec);
        let mut cmd = new_ffmpeg_command(&ffmpeg);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| CineCapError::Process(format!("Failed to spawn FFmpeg: {e}")))?;
        let pid = child.id();
        let stdin = child.stdin.take();
        let stderr = child.stderr.take();
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)));
        if let Some(err) = stderr {
            spawn_log_reader(err, logs.clone());
        }

        // Wait briefly to catch immediate FFmpeg startup errors (bad device/window title).
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(Some(exit)) = child.try_wait() {
            let captured = logs
                .lock()
                .await
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(CineCapError::Process(format!(
                "FFmpeg exited immediately ({exit}): {captured}"
            )));
        }

        let id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let started_at = Utc::now();
        let info = ActiveRecordingInfo {
            id: id.clone(),
            output_path: output_path.to_string_lossy().to_string(),
            target: target_label.clone(),
            fps,
            width,
            height,
            audio: audio_mode,
            encoder: encoder.ffmpeg_name.clone(),
            backend: backend_name(backend).to_string(),
            started_at,
            elapsed_secs: 0.0,
            pid,
            last_logs: Vec::new(),
        };

        *active_guard = Some(ActiveSession {
            id,
            output_path,
            target_label,
            fps,
            width,
            height,
            audio: audio_mode,
            encoder: encoder.ffmpeg_name,
            backend: backend_name(backend).to_string(),
            started_at,
            pid,
            child,
            stdin,
            logs,
        });

        let _ = self.events.send(serde_json::json!({
            "type": "recording_started",
            "recording": info,
        }));

        Ok(info)
    }

    pub async fn stop_recording(&self) -> Result<StopRecordingResult> {
        let mut session = self
            .active
            .lock()
            .await
            .take()
            .ok_or(CineCapError::NotRecording)?;

        let clean_exit = graceful_stop_child(&mut session.child, session.stdin.take()).await;
        let duration_secs =
            (Utc::now() - session.started_at).num_milliseconds().max(0) as f64 / 1000.0;
        let file_size_bytes = tokio::fs::metadata(&session.output_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let last_logs = session.logs.lock().await.iter().cloned().collect();

        let result = StopRecordingResult {
            id: session.id,
            output_path: session.output_path.to_string_lossy().to_string(),
            duration_secs,
            file_size_bytes,
            encoder: session.encoder,
            clean_exit,
            last_logs,
        };

        let _ = self.events.send(serde_json::json!({
            "type": "recording_stopped",
            "result": result,
        }));

        Ok(result)
    }

    pub async fn capture_frame(&self, req: FrameRequest) -> Result<FrameResult> {
        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let targets = self.list_targets().unwrap_or_default();
        let target = resolve_target(&targets, req.target.as_deref())?;
        let fmt = req.format.as_deref().unwrap_or("png").to_ascii_lowercase();
        let (ext, mime_type) = match fmt.as_str() {
            "jpg" | "jpeg" => ("jpg", "image/jpeg"),
            _ => ("png", "image/png"),
        };
        let output_path = self.resolve_output_path(req.output.as_deref(), "frame", ext)?;
        let args = build_frame_args(
            self.config.default_capture_backend,
            target.as_ref(),
            req.width,
            &output_path,
        );

        let out = new_ffmpeg_command(&ffmpeg)
            .args(&args)
            .output()
            .await
            .map_err(|e| CineCapError::Process(format!("Failed to capture frame: {e}")))?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(CineCapError::Process(format!(
                "FFmpeg frame capture failed: {}",
                err.trim()
            )));
        }

        let bytes = tokio::fs::read(&output_path).await?;
        let file_size_bytes = bytes.len() as u64;
        let base64 = if req.include_base64 {
            Some(BASE64.encode(&bytes))
        } else {
            None
        };

        Ok(FrameResult {
            output_path: output_path.to_string_lossy().to_string(),
            mime_type: mime_type.to_string(),
            file_size_bytes,
            base64,
        })
    }

    pub async fn start_replay(&self, req: ReplayStartRequest) -> Result<ReplayStatus> {
        let mut guard = self.replay.lock().await;
        if let Some(existing) = guard.as_mut() {
            if let Ok(None) = existing.child.try_wait() {
                return Err(CineCapError::ReplayAlreadyRunning);
            }
            *guard = None;
        }

        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let targets = self.list_targets().unwrap_or_default();
        let target = resolve_target(&targets, req.target.as_deref())?;
        let preset = req.preset.unwrap_or(self.config.default_preset);
        let (width, height) = preset.default_dims();
        let fps = req.fps.unwrap_or_else(|| preset.default_fps()).clamp(5, 60);
        let audio_mode = req.audio.unwrap_or(self.config.default_audio);
        let audio_devices = if audio_mode != AudioMode::None {
            list_audio_devices(Some(&ffmpeg))
        } else {
            Vec::new()
        };
        let (mic_device, system_device) = resolve_audio_selection(
            audio_mode,
            req.mic_device.as_deref(),
            req.system_device.as_deref(),
            &audio_devices,
        )?;
        let encoder = resolve_encoder(&ffmpeg, req.encoder.unwrap_or(self.config.default_encoder));

        let window_secs = req
            .window_secs
            .unwrap_or(self.config.replay_window_secs)
            .clamp(10, 300);
        let max_segments = (window_secs as f64 / REPLAY_SEGMENT_SECS as f64).ceil() as u32;
        let max_segments = max_segments.max(2);

        let buffer_dir = self.output_dir().join(".replay_buffer");
        let _ = tokio::fs::remove_dir_all(&buffer_dir).await;
        tokio::fs::create_dir_all(&buffer_dir).await?;
        let pattern = buffer_dir.join("seg_%03d.ts");

        let spec = VideoSpec {
            target,
            width,
            height,
            fps,
            crf: preset.default_crf(),
            preset,
            draw_mouse: self.config.draw_mouse,
            backend: self.config.default_capture_backend,
            encoder: encoder.clone(),
            mic_device,
            system_device,
            duration_secs: None,
            output_path: pattern.clone(),
        };

        let args = build_replay_args(&spec, REPLAY_SEGMENT_SECS, max_segments, &pattern);
        let mut child = new_ffmpeg_command(&ffmpeg)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| CineCapError::Process(format!("Failed to start replay buffer: {e}")))?;
        let stdin = child.stdin.take();
        let started_at = Utc::now();

        *guard = Some(ReplaySession {
            buffer_dir: buffer_dir.clone(),
            segment_secs: REPLAY_SEGMENT_SECS,
            max_segments,
            encoder: encoder.ffmpeg_name.clone(),
            started_at,
            child,
            stdin,
        });

        Ok(ReplayStatus {
            active: true,
            buffer_dir: Some(buffer_dir.to_string_lossy().to_string()),
            segment_secs: REPLAY_SEGMENT_SECS,
            max_segments,
            approx_window_secs: REPLAY_SEGMENT_SECS * max_segments,
            encoder: Some(encoder.ffmpeg_name),
            started_at: Some(started_at),
        })
    }

    pub async fn save_replay(&self, req: ReplaySaveRequest) -> Result<SavedRecording> {
        let buffer_dir = {
            let guard = self.replay.lock().await;
            let session = guard.as_ref().ok_or(CineCapError::ReplayNotRunning)?;
            session.buffer_dir.clone()
        };

        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let mut entries = Vec::new();
        let mut rd = tokio::fs::read_dir(&buffer_dir).await?;
        while let Some(entry) = rd.next_entry().await? {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("ts") {
                if let Ok(meta) = entry.metadata().await {
                    if let Ok(modified) = meta.modified() {
                        if meta.len() > 0 {
                            entries.push((modified, path));
                        }
                    }
                }
            }
        }
        entries.sort_by_key(|(t, _)| *t);
        if entries.is_empty() {
            return Err(CineCapError::InvalidInput(
                "Replay buffer has no completed segments yet. Wait a few seconds and try again."
                    .to_string(),
            ));
        }

        if let Some(secs) = req.last_secs {
            let keep = ((secs as f64 / REPLAY_SEGMENT_SECS as f64).ceil() as usize).max(1);
            if entries.len() > keep {
                let start = entries.len() - keep;
                entries = entries.split_off(start);
            }
        }

        let list_file = buffer_dir.join("concat_list.txt");
        let list_body = entries
            .iter()
            .map(|(_, p)| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''")))
            .collect::<String>();
        tokio::fs::write(&list_file, list_body).await?;

        let output_path = self.resolve_output_path(req.output.as_deref(), "replay", "mp4")?;
        let out = new_ffmpeg_command(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ])
            .arg(&list_file)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&output_path)
            .output()
            .await
            .map_err(|e| CineCapError::Process(format!("Failed to save replay: {e}")))?;

        if !out.status.success() {
            return Err(CineCapError::Process(format!(
                "FFmpeg replay mux failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }

        saved_info(&output_path).await
    }

    pub async fn stop_replay(&self) -> Result<bool> {
        let mut session = self
            .replay
            .lock()
            .await
            .take()
            .ok_or(CineCapError::ReplayNotRunning)?;
        let clean = graceful_stop_child(&mut session.child, session.stdin.take()).await;
        let _ = tokio::fs::remove_dir_all(&session.buffer_dir).await;
        Ok(clean)
    }

    pub async fn trim_clip(&self, req: TrimRequest) -> Result<SavedRecording> {
        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let input = PathBuf::from(&req.input);
        if !input.exists() {
            return Err(CineCapError::InvalidInput(format!(
                "Input clip does not exist: {}",
                req.input
            )));
        }
        let output_path = self.resolve_output_path(req.output.as_deref(), "trim", "mp4")?;
        let mut args = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-ss".into(),
            format!("{:.3}", req.start_secs.max(0.0)),
            "-i".into(),
            input.to_string_lossy().to_string(),
        ];
        if let Some(dur) = req.duration_secs {
            args.extend(["-t".into(), format!("{:.3}", dur.max(0.1))]);
        } else if let Some(end) = req.end_secs {
            if end <= req.start_secs {
                return Err(CineCapError::InvalidInput(
                    "`end_secs` must be greater than `start_secs`.".to_string(),
                ));
            }
            args.extend(["-t".into(), format!("{:.3}", end - req.start_secs)]);
        }

        if req.stream_copy {
            args.extend(["-c".into(), "copy".into()]);
        } else {
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "ultrafast".into(),
                "-crf".into(),
                "26".into(),
                "-c:a".into(),
                "aac".into(),
            ]);
        }
        args.extend([
            "-movflags".into(),
            "+faststart".into(),
            output_path.to_string_lossy().to_string(),
        ]);

        let out = new_ffmpeg_command(&ffmpeg).args(&args).output().await?;
        if !out.status.success() {
            return Err(CineCapError::Process(format!(
                "FFmpeg trim failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        saved_info(&output_path).await
    }

    pub async fn concat_clips(&self, req: ConcatRequest) -> Result<SavedRecording> {
        if req.inputs.len() < 2 {
            return Err(CineCapError::InvalidInput(
                "Provide at least 2 clip paths to concatenate.".to_string(),
            ));
        }
        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let out_dir = self.output_dir();
        tokio::fs::create_dir_all(&out_dir).await?;
        let list_path = out_dir.join(format!(".concat_{}.txt", Uuid::new_v4().simple()));
        let mut body = String::new();
        for p in &req.inputs {
            let pb = PathBuf::from(p);
            if !pb.exists() {
                return Err(CineCapError::InvalidInput(format!(
                    "Clip does not exist: {p}"
                )));
            }
            body.push_str(&format!(
                "file '{}'\n",
                pb.to_string_lossy().replace('\'', "'\\''")
            ));
        }
        tokio::fs::write(&list_path, body).await?;

        let output_path = self.resolve_output_path(req.output.as_deref(), "joined", "mp4")?;
        let out = new_ffmpeg_command(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ])
            .arg(&list_path)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&output_path)
            .output()
            .await?;
        let _ = tokio::fs::remove_file(&list_path).await;
        if !out.status.success() {
            return Err(CineCapError::Process(format!(
                "FFmpeg concat failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        saved_info(&output_path).await
    }

    pub async fn change_speed(&self, req: SpeedRequest) -> Result<SavedRecording> {
        let factor = req.factor;
        if !(0.25..=4.0).contains(&factor) {
            return Err(CineCapError::InvalidInput(
                "Speed factor must be between 0.25 and 4.0.".to_string(),
            ));
        }
        let ffmpeg =
            find_ffmpeg(self.config.ffmpeg_path.as_deref()).ok_or(CineCapError::FfmpegNotFound)?;
        let input = PathBuf::from(&req.input);
        if !input.exists() {
            return Err(CineCapError::InvalidInput(format!(
                "Input clip does not exist: {}",
                req.input
            )));
        }
        let output_path = self.resolve_output_path(req.output.as_deref(), "speed", "mp4")?;
        let video_pts = 1.0 / factor;
        let out = new_ffmpeg_command(&ffmpeg)
            .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&input)
            .args([
                "-filter:v",
                &format!("setpts={video_pts:.4}*PTS"),
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "25",
                "-movflags",
                "+faststart",
            ])
            .arg(&output_path)
            .output()
            .await?;
        if !out.status.success() {
            return Err(CineCapError::Process(format!(
                "FFmpeg speed adjustment failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        saved_info(&output_path).await
    }

    pub async fn list_recordings(&self) -> Result<Vec<SavedRecording>> {
        let dir = self.output_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        let mut rd = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = rd.next_entry().await? {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "png" | "jpg" | "jpeg") {
                continue;
            }
            if let Ok(info) = saved_info(&path).await {
                items.push(info);
            }
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.modified_at));
        Ok(items)
    }

    fn resolve_output_path(
        &self,
        explicit: Option<&str>,
        prefix: &str,
        ext: &str,
    ) -> Result<PathBuf> {
        let path = if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            let pb = PathBuf::from(raw);
            if pb.is_absolute() {
                pb
            } else {
                self.output_dir().join(pb)
            }
        } else {
            let stamp = Utc::now().format("%Y%m%d_%H%M%S");
            let short = &Uuid::new_v4().simple().to_string()[..6];
            self.output_dir()
                .join(format!("{prefix}_{stamp}_{short}.{ext}"))
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(path)
    }
}

fn new_ffmpeg_command(bin: &Path) -> Command {
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut cmd = Command::new(bin);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW keeps background capture from flashing a console over games.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn spawn_log_reader(stderr: tokio::process::ChildStderr, logs: Arc<Mutex<VecDeque<String>>>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            let mut guard = logs.lock().await;
            if guard.len() >= MAX_LOG_LINES {
                guard.pop_front();
            }
            guard.push_back(trimmed);
        }
    });
}

async fn graceful_stop_child(child: &mut Child, stdin: Option<ChildStdin>) -> bool {
    if let Some(mut input) = stdin {
        let _ = input.write_all(b"q\n").await;
        let _ = input.flush().await;
        drop(input);
    }
    match timeout(Duration::from_secs(6), child.wait()).await {
        Ok(Ok(status)) => status.success() || status.code() == Some(255),
        _ => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            false
        }
    }
}

async fn saved_info(path: &Path) -> Result<SavedRecording> {
    let meta = tokio::fs::metadata(path).await?;
    let modified_at = meta.modified().ok().map(DateTime::<Utc>::from);
    Ok(SavedRecording {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        path: path.to_string_lossy().to_string(),
        size_bytes: meta.len(),
        modified_at,
    })
}
