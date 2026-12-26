use thiserror::Error;

#[derive(Debug, Error)]
pub enum CineCapError {
    #[error("FFmpeg not found. Install FFmpeg (on Windows: `winget install Gyan.FFmpeg`) or place `ffmpeg.exe` next to `cinecap.exe`.")]
    FfmpegNotFound,

    #[error("A recording is already active (id: {0}). Stop it before starting a new one.")]
    AlreadyRecording(String),

    #[error("No recording is currently active.")]
    NotRecording,

    #[error("Replay buffer is already active.")]
    ReplayAlreadyRunning,

    #[error("Replay buffer is not currently active.")]
    ReplayNotRunning,

    #[error("Capture target not found: {0}")]
    TargetNotFound(String),

    #[error("Audio device required for mode '{mode}' was not found. {hint}")]
    AudioDeviceMissing { mode: String, hint: String },

    #[error("Invalid request: {0}")]
    InvalidInput(String),

    #[error("No compatible bridge client connected{0}")]
    BridgeDisconnected(String),

    #[error("Process error: {0}")]
    Process(String),

    #[error("Daemon error: {0}")]
    Daemon(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("TOML error: {0}")]
    Toml(String),
}

impl CineCapError {
    pub fn status_code(&self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self {
            Self::AlreadyRecording(_) | Self::ReplayAlreadyRunning => StatusCode::CONFLICT,
            Self::NotRecording | Self::ReplayNotRunning | Self::TargetNotFound(_) => {
                StatusCode::NOT_FOUND
            }
            Self::InvalidInput(_) | Self::AudioDeviceMissing { .. } => StatusCode::BAD_REQUEST,
            Self::BridgeDisconnected(_) | Self::FfmpegNotFound => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

pub type Result<T> = std::result::Result<T, CineCapError>;
