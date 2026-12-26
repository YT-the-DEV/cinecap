use chrono::{DateTime, Utc};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum QualityPreset {
    /// Tuned for low-spec devices: 720p @ 30fps, ultrafast encoding, minimal memory overhead.
    #[default]
    Low,
    /// 720p @ 60fps or 1080p @ 30fps balanced quality.
    Balanced,
    /// 1080p @ 60fps higher bitrate.
    High,
}

impl QualityPreset {
    pub fn default_dims(&self) -> (u32, u32) {
        match self {
            Self::Low => (1280, 720),
            Self::Balanced => (1280, 720),
            Self::High => (1920, 1080),
        }
    }

    pub fn default_fps(&self) -> u32 {
        match self {
            Self::Low => 30,
            Self::Balanced => 60,
            Self::High => 60,
        }
    }

    pub fn default_crf(&self) -> u32 {
        match self {
            Self::Low => 28,
            Self::Balanced => 23,
            Self::High => 20,
        }
    }

    pub fn x264_preset(&self) -> &'static str {
        match self {
            Self::Low => "ultrafast",
            Self::Balanced => "veryfast",
            Self::High => "faster",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioMode {
    #[default]
    None,
    System,
    Mic,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum EncoderMode {
    #[default]
    Auto,
    Qsv,
    Amf,
    Nvenc,
    X264,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum CaptureBackendKind {
    #[default]
    Auto,
    Gdigrab,
    Ddagrab,
    X11grab,
    Avfoundation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Display,
    Window,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureTarget {
    pub id: String,
    pub kind: TargetKind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub bounds: Bounds,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioDeviceKind {
    Mic,
    System,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub kind: AudioDeviceKind,
    pub backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderInfo {
    pub name: String,
    pub mode: EncoderMode,
    pub hardware: bool,
    pub available: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecordingRequest {
    /// Target ID, window title substring, or "desktop"/"display:0".
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub preset: Option<QualityPreset>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub crf: Option<u32>,
    #[serde(default)]
    pub audio: Option<AudioMode>,
    #[serde(default)]
    pub mic_device: Option<String>,
    #[serde(default)]
    pub system_device: Option<String>,
    #[serde(default)]
    pub encoder: Option<EncoderMode>,
    #[serde(default)]
    pub capture_backend: Option<CaptureBackendKind>,
    #[serde(default)]
    pub draw_mouse: Option<bool>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveRecordingInfo {
    pub id: String,
    pub output_path: String,
    pub target: String,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub audio: AudioMode,
    pub encoder: String,
    pub backend: String,
    pub started_at: DateTime<Utc>,
    pub elapsed_secs: f64,
    pub pid: Option<u32>,
    pub last_logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayStatus {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffer_dir: Option<String>,
    pub segment_secs: u32,
    pub max_segments: u32,
    pub approx_window_secs: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingStatus {
    pub recording: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<ActiveRecordingInfo>,
    pub replay: ReplayStatus,
    pub output_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StopRecordingResult {
    pub id: String,
    pub output_path: String,
    pub duration_secs: f64,
    pub file_size_bytes: u64,
    pub encoder: String,
    pub clean_exit: bool,
    pub last_logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FrameRequest {
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub include_base64: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameResult {
    pub output_path: String,
    pub mime_type: String,
    pub file_size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayStartRequest {
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub preset: Option<QualityPreset>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub audio: Option<AudioMode>,
    #[serde(default)]
    pub mic_device: Option<String>,
    #[serde(default)]
    pub system_device: Option<String>,
    #[serde(default)]
    pub encoder: Option<EncoderMode>,
    /// Seconds to keep in the rolling disk-backed buffer (low RAM usage).
    #[serde(default)]
    pub window_secs: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplaySaveRequest {
    #[serde(default)]
    pub last_secs: Option<u32>,
    #[serde(default)]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrimRequest {
    pub input: String,
    pub start_secs: f64,
    #[serde(default)]
    pub end_secs: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub output: Option<String>,
    /// Attempt fast stream copy first (zero re-encode overhead on low-spec devices).
    #[serde(default = "default_true")]
    pub stream_copy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcatRequest {
    pub inputs: Vec<String>,
    #[serde(default)]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedRequest {
    pub input: String,
    pub factor: f64,
    #[serde(default)]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedRecording {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub os: String,
    pub arch: String,
    pub ffmpeg_found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_version: Option<String>,
    pub default_encoder: String,
    pub encoders: Vec<EncoderInfo>,
    pub audio_devices_count: usize,
    pub has_loopback_audio: bool,
    pub has_mic_audio: bool,
    pub targets_count: usize,
    pub notes: Vec<String>,
}

// --- Cinematic Camera Bridge types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeRegisterRequest {
    pub client_id: Option<String>,
    pub app: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeClientInfo {
    pub client_id: String,
    pub app: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub last_seen_at: DateTime<Utc>,
    #[serde(default)]
    pub last_camera: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraShotCommand {
    pub command_id: String,
    pub action: String,
    #[serde(default)]
    pub params: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraShotRequest {
    /// Optional target bridge client_id; defaults to most recently active client.
    #[serde(default)]
    pub client_id: Option<String>,
    /// Action: orbit, dolly, keyframes, set_camera, set_fov, set_dof, hide_ui, restore_ui, get_camera, stop.
    pub action: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeEventRequest {
    pub client_id: String,
    pub event: String,
    #[serde(default)]
    pub command_id: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinematicRecordRequest {
    #[serde(default)]
    pub recording: RecordingRequest,
    pub shot: CameraShotRequest,
    /// Seconds to wait after starting recording before moving the camera.
    #[serde(default = "default_preroll")]
    pub pre_roll_secs: f64,
    /// Seconds to hold the final frame after the shot finishes before stopping recording.
    #[serde(default = "default_postroll")]
    pub post_roll_secs: f64,
    /// Fallback duration in seconds if the bridge client does not emit `shot_completed`.
    #[serde(default = "default_shot_timeout")]
    pub max_wait_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinematicRecordResult {
    pub command_id: String,
    pub client_id: String,
    pub shot_completed: bool,
    pub recording: StopRecordingResult,
}

fn default_true() -> bool {
    true
}

fn default_preroll() -> f64 {
    0.35
}

fn default_postroll() -> f64 {
    0.5
}

fn default_shot_timeout() -> f64 {
    12.0
}
