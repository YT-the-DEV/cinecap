use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CineCapError, Result};
use crate::types::{AudioMode, CaptureBackendKind, EncoderMode, QualityPreset};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
    #[serde(default)]
    pub ffmpeg_path: Option<String>,
    #[serde(default)]
    pub default_preset: QualityPreset,
    #[serde(default)]
    pub default_encoder: EncoderMode,
    #[serde(default)]
    pub default_capture_backend: CaptureBackendKind,
    #[serde(default)]
    pub default_audio: AudioMode,
    #[serde(default)]
    pub default_mic_device: Option<String>,
    #[serde(default)]
    pub default_system_device: Option<String>,
    #[serde(default = "default_true")]
    pub draw_mouse: bool,
    #[serde(default = "default_replay_window_secs")]
    pub replay_window_secs: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            auth_token: None,
            output_dir: default_output_dir(),
            ffmpeg_path: None,
            default_preset: QualityPreset::Low,
            default_encoder: EncoderMode::Auto,
            default_capture_backend: CaptureBackendKind::Auto,
            default_audio: AudioMode::None,
            default_mic_device: None,
            default_system_device: None,
            draw_mouse: true,
            replay_window_secs: default_replay_window_secs(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".cinecap")
            .join("config.toml")
    }

    pub fn load(path: Option<&Path>) -> Result<Self> {
        let target = path.map(PathBuf::from).unwrap_or_else(Self::config_path);
        if !target.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&target)?;
        let cfg: Self = toml::from_str(&raw)
            .map_err(|e| CineCapError::Toml(format!("{}: {e}", target.display())))?;
        Ok(cfg)
    }

    pub fn save(&self, path: Option<&Path>) -> Result<PathBuf> {
        let target = path.map(PathBuf::from).unwrap_or_else(Self::config_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self).map_err(|e| CineCapError::Toml(e.to_string()))?;
        std::fs::write(&target, raw)?;
        Ok(target)
    }

    pub fn resolved_output_dir(&self) -> PathBuf {
        let p = PathBuf::from(&self.output_dir);
        if p.is_absolute() {
            p
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(p)
        }
    }

    pub fn daemon_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    47821
}

fn default_output_dir() -> String {
    dirs::video_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("cinecap")
        .to_string_lossy()
        .to_string()
}

fn default_true() -> bool {
    true
}

fn default_replay_window_secs() -> u32 {
    30
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_low_spec_friendly() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.default_preset, QualityPreset::Low);
        assert_eq!(cfg.default_encoder, EncoderMode::Auto);
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 47821);
        assert_eq!(cfg.default_preset.default_dims(), (1280, 720));
        assert_eq!(cfg.default_preset.default_fps(), 30);
        assert_eq!(cfg.default_preset.x264_preset(), "ultrafast");
    }

    #[test]
    fn config_roundtrip_toml() {
        let cfg = AppConfig::default();
        let encoded = toml::to_string_pretty(&cfg).expect("serialize toml");
        let decoded: AppConfig = toml::from_str(&encoded).expect("deserialize toml");
        assert_eq!(decoded.port, cfg.port);
        assert_eq!(decoded.default_audio, cfg.default_audio);
    }
}
