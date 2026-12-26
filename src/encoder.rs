use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{CineCapError, Result};
use crate::types::{
    AudioDevice, AudioDeviceKind, AudioMode, CaptureBackendKind, CaptureTarget, EncoderInfo,
    EncoderMode, QualityPreset, TargetKind,
};

#[derive(Debug, Clone)]
pub struct ResolvedEncoder {
    pub ffmpeg_name: String,
    pub mode: EncoderMode,
}

#[derive(Debug, Clone)]
pub struct VideoSpec {
    pub target: Option<CaptureTarget>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub crf: u32,
    pub preset: QualityPreset,
    pub draw_mouse: bool,
    pub backend: CaptureBackendKind,
    pub encoder: ResolvedEncoder,
    pub mic_device: Option<String>,
    pub system_device: Option<String>,
    pub duration_secs: Option<f64>,
    pub output_path: PathBuf,
}

pub fn find_ffmpeg(configured: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(p);
        if candidate.exists() {
            return Some(candidate);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["ffmpeg.exe", "ffmpeg"] {
                let beside = dir.join(name);
                if beside.exists() {
                    return Some(beside);
                }
            }
        }
    }

    let candidate_cmd = if cfg!(target_os = "windows") {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let check = Command::new(candidate_cmd).arg("-version").output();
    if let Ok(out) = check {
        if out.status.success() {
            return Some(PathBuf::from(candidate_cmd));
        }
    }

    None
}

pub fn ffmpeg_version(ffmpeg: &Path) -> Option<String> {
    let out = Command::new(ffmpeg).arg("-version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_string())
}

pub fn list_encoders(ffmpeg: Option<&Path>) -> Vec<EncoderInfo> {
    let raw = ffmpeg
        .and_then(|bin| {
            Command::new(bin)
                .args(["-hide_banner", "-encoders"])
                .output()
                .ok()
        })
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    let candidates = [
        (
            "h264_qsv",
            EncoderMode::Qsv,
            true,
            "Intel Quick Sync Video hardware H.264 encoder",
        ),
        (
            "h264_amf",
            EncoderMode::Amf,
            true,
            "AMD AMF hardware H.264 encoder",
        ),
        (
            "h264_nvenc",
            EncoderMode::Nvenc,
            true,
            "NVIDIA NVENC hardware H.264 encoder",
        ),
        (
            "libx264",
            EncoderMode::X264,
            false,
            "Software H.264 encoder (ultrafast low-CPU fallback)",
        ),
    ];

    candidates
        .into_iter()
        .map(|(name, mode, hardware, description)| EncoderInfo {
            name: name.to_string(),
            mode,
            hardware,
            available: raw.contains(name),
            description: description.to_string(),
        })
        .collect()
}

pub fn resolve_encoder(ffmpeg: &Path, requested: EncoderMode) -> ResolvedEncoder {
    let available = list_encoders(Some(ffmpeg));
    let can_use = |name: &str| {
        available.iter().any(|e| e.name == name && e.available)
            && probe_encoder_runtime(ffmpeg, name)
    };

    match requested {
        EncoderMode::Qsv => ResolvedEncoder {
            ffmpeg_name: "h264_qsv".to_string(),
            mode: EncoderMode::Qsv,
        },
        EncoderMode::Amf => ResolvedEncoder {
            ffmpeg_name: "h264_amf".to_string(),
            mode: EncoderMode::Amf,
        },
        EncoderMode::Nvenc => ResolvedEncoder {
            ffmpeg_name: "h264_nvenc".to_string(),
            mode: EncoderMode::Nvenc,
        },
        EncoderMode::X264 => ResolvedEncoder {
            ffmpeg_name: "libx264".to_string(),
            mode: EncoderMode::X264,
        },
        EncoderMode::Auto => {
            // Prefer hardware encoders that actually initialize on this machine.
            for (name, mode) in [
                ("h264_qsv", EncoderMode::Qsv),
                ("h264_amf", EncoderMode::Amf),
                ("h264_nvenc", EncoderMode::Nvenc),
            ] {
                if can_use(name) {
                    return ResolvedEncoder {
                        ffmpeg_name: name.to_string(),
                        mode,
                    };
                }
            }
            ResolvedEncoder {
                ffmpeg_name: "libx264".to_string(),
                mode: EncoderMode::X264,
            }
        }
    }
}

/// Quick synthetic encode probe so we never fail mid-recording on an unavailable hardware encoder.
fn probe_encoder_runtime(ffmpeg: &Path, encoder_name: &str) -> bool {
    let out = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x144:r=15",
            "-frames:v",
            "1",
            "-c:v",
            encoder_name,
            "-f",
            "null",
            "-",
        ])
        .output();
    matches!(out, Ok(o) if o.status.success())
}

pub fn list_audio_devices(ffmpeg: Option<&Path>) -> Vec<AudioDevice> {
    if cfg!(target_os = "windows") {
        let Some(bin) = ffmpeg else {
            return Vec::new();
        };
        let output = Command::new(bin)
            .args([
                "-hide_banner",
                "-list_devices",
                "true",
                "-f",
                "dshow",
                "-i",
                "dummy",
            ])
            .output();
        let Ok(out) = output else {
            return Vec::new();
        };
        let stderr = String::from_utf8_lossy(&out.stderr);
        parse_dshow_audio_devices(&stderr)
    } else if cfg!(target_os = "macos") {
        let Some(bin) = ffmpeg else {
            return Vec::new();
        };
        let output = Command::new(bin)
            .args([
                "-hide_banner",
                "-f",
                "avfoundation",
                "-list_devices",
                "true",
                "-i",
                "",
            ])
            .output();
        let Ok(out) = output else {
            return Vec::new();
        };
        let stderr = String::from_utf8_lossy(&out.stderr);
        parse_avfoundation_audio_devices(&stderr)
    } else {
        list_linux_audio_devices()
    }
}

pub fn parse_dshow_audio_devices(stderr: &str) -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    let mut in_audio_section = false;

    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed.contains("DirectShow video devices") {
            in_audio_section = false;
            continue;
        }
        if trimmed.contains("DirectShow audio devices") {
            in_audio_section = true;
            continue;
        }
        if trimmed.contains("Alternative name") {
            continue;
        }

        let is_audio_tagged = trimmed.ends_with("(audio)");
        if !in_audio_section && !is_audio_tagged {
            continue;
        }

        if let Some(name) = extract_quoted(trimmed) {
            if !devices.iter().any(|d: &AudioDevice| d.name == name) {
                devices.push(AudioDevice {
                    id: name.clone(),
                    kind: classify_audio_name(&name),
                    name,
                    backend: "dshow".to_string(),
                });
            }
        }
    }

    devices
}

fn parse_avfoundation_audio_devices(stderr: &str) -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    let mut in_audio = false;
    for line in stderr.lines() {
        if line.contains("AVFoundation audio devices:") {
            in_audio = true;
            continue;
        }
        if in_audio {
            if let Some(pos) = line.rfind(']') {
                let tail = line[pos + 1..].trim();
                if let Some(idx_start) = line[..pos].rfind('[') {
                    let idx = line[idx_start + 1..pos].trim();
                    if !tail.is_empty() && idx.chars().all(|c| c.is_ascii_digit()) {
                        devices.push(AudioDevice {
                            id: format!(":{idx}"),
                            kind: classify_audio_name(tail),
                            name: tail.to_string(),
                            backend: "avfoundation".to_string(),
                        });
                    }
                }
            }
        }
    }
    devices
}

fn list_linux_audio_devices() -> Vec<AudioDevice> {
    let mut devices = Vec::new();
    if let Ok(out) = Command::new("pactl")
        .args(["list", "short", "sources"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 2 {
                    let name = cols[1].to_string();
                    let kind = if name.contains(".monitor") {
                        AudioDeviceKind::System
                    } else {
                        classify_audio_name(&name)
                    };
                    devices.push(AudioDevice {
                        id: name.clone(),
                        name,
                        kind,
                        backend: "pulse".to_string(),
                    });
                }
            }
        }
    }
    devices
}

fn extract_quoted(line: &str) -> Option<String> {
    let first = line.find('"')?;
    let rest = &line[first + 1..];
    let second = rest.find('"')?;
    let val = rest[..second].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

pub fn classify_audio_name(name: &str) -> AudioDeviceKind {
    let lower = name.to_ascii_lowercase();
    let loopback_markers = [
        "stereo mix",
        "loopback",
        "what u hear",
        "cable output",
        "vb-audio",
        "virtual audio",
        "wave out",
        ".monitor",
        "blackhole",
    ];
    if loopback_markers.iter().any(|m| lower.contains(m)) {
        AudioDeviceKind::System
    } else {
        AudioDeviceKind::Mic
    }
}

pub fn resolve_audio_selection(
    mode: AudioMode,
    mic_override: Option<&str>,
    system_override: Option<&str>,
    devices: &[AudioDevice],
) -> Result<(Option<String>, Option<String>)> {
    let pick_mic = || -> Option<String> {
        if let Some(m) = mic_override.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(m.to_string());
        }
        devices
            .iter()
            .find(|d| d.kind == AudioDeviceKind::Mic)
            .map(|d| d.id.clone())
    };
    let pick_sys = || -> Option<String> {
        if let Some(s) = system_override.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        devices
            .iter()
            .find(|d| d.kind == AudioDeviceKind::System)
            .map(|d| d.id.clone())
    };

    match mode {
        AudioMode::None => Ok((None, None)),
        AudioMode::Mic => {
            let mic = pick_mic().ok_or_else(|| CineCapError::AudioDeviceMissing {
                mode: "mic".to_string(),
                hint: "Connect a microphone or specify `mic_device`. Run `cinecap audio` to list devices."
                    .to_string(),
            })?;
            Ok((Some(mic), None))
        }
        AudioMode::System => {
            let sys = pick_sys().ok_or_else(|| CineCapError::AudioDeviceMissing {
                mode: "system".to_string(),
                hint: "Enable 'Stereo Mix' (Windows Sound settings) or install a virtual loopback cable (e.g., VB-Cable), or pass `system_device`. Run `cinecap audio` to list devices."
                    .to_string(),
            })?;
            Ok((None, Some(sys)))
        }
        AudioMode::Both => {
            let mic = pick_mic().ok_or_else(|| CineCapError::AudioDeviceMissing {
                mode: "both".to_string(),
                hint: "No microphone found. Pass `mic_device` or switch audio mode to `system`/`none`."
                    .to_string(),
            })?;
            let sys = pick_sys().ok_or_else(|| CineCapError::AudioDeviceMissing {
                mode: "both".to_string(),
                hint: "No system loopback device found (enable 'Stereo Mix' or VB-Cable), or switch audio mode to `mic`/`none`."
                    .to_string(),
            })?;
            Ok((Some(mic), Some(sys)))
        }
    }
}

pub fn effective_backend(requested: CaptureBackendKind) -> CaptureBackendKind {
    match requested {
        CaptureBackendKind::Auto => {
            if cfg!(target_os = "windows") {
                CaptureBackendKind::Gdigrab
            } else if cfg!(target_os = "macos") {
                CaptureBackendKind::Avfoundation
            } else {
                CaptureBackendKind::X11grab
            }
        }
        other => other,
    }
}

pub fn backend_name(kind: CaptureBackendKind) -> &'static str {
    match effective_backend(kind) {
        CaptureBackendKind::Gdigrab => "gdigrab",
        CaptureBackendKind::Ddagrab => "ddagrab",
        CaptureBackendKind::X11grab => "x11grab",
        CaptureBackendKind::Avfoundation => "avfoundation",
        CaptureBackendKind::Auto => "auto",
    }
}

pub fn even(v: u32) -> u32 {
    (v.max(2)) & !1
}

pub fn build_video_input_args(
    backend: CaptureBackendKind,
    target: Option<&CaptureTarget>,
    fps: u32,
    draw_mouse: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    match effective_backend(backend) {
        CaptureBackendKind::Gdigrab => {
            args.extend(["-f".into(), "gdigrab".into()]);
            args.extend(["-framerate".into(), fps.to_string()]);
            args.extend([
                "-draw_mouse".into(),
                if draw_mouse { "1" } else { "0" }.into(),
            ]);
            if let Some(t) = target {
                if t.kind == TargetKind::Window {
                    args.extend(["-i".into(), format!("title={}", t.title)]);
                } else {
                    if t.bounds.width > 0 && t.bounds.height > 0 {
                        args.extend(["-offset_x".into(), t.bounds.x.to_string()]);
                        args.extend(["-offset_y".into(), t.bounds.y.to_string()]);
                        args.extend([
                            "-video_size".into(),
                            format!("{}x{}", even(t.bounds.width), even(t.bounds.height)),
                        ]);
                    }
                    args.extend(["-i".into(), "desktop".into()]);
                }
            } else {
                args.extend(["-i".into(), "desktop".into()]);
            }
        }
        CaptureBackendKind::Ddagrab => {
            let filter = format!("ddagrab=framerate={fps},hwdownload,format=bgra");
            args.extend(["-f".into(), "lavfi".into(), "-i".into(), filter]);
        }
        CaptureBackendKind::Avfoundation => {
            args.extend(["-f".into(), "avfoundation".into()]);
            args.extend(["-framerate".into(), fps.to_string()]);
            args.extend([
                "-capture_cursor".into(),
                if draw_mouse { "1" } else { "0" }.into(),
            ]);
            args.extend(["-i".into(), "1:none".into()]);
        }
        CaptureBackendKind::X11grab | CaptureBackendKind::Auto => {
            let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0.0".to_string());
            args.extend(["-f".into(), "x11grab".into()]);
            args.extend(["-framerate".into(), fps.to_string()]);
            args.extend([
                "-draw_mouse".into(),
                if draw_mouse { "1" } else { "0" }.into(),
            ]);
            if let Some(t) = target {
                if t.bounds.width > 0 && t.bounds.height > 0 {
                    args.extend([
                        "-video_size".into(),
                        format!("{}x{}", even(t.bounds.width), even(t.bounds.height)),
                    ]);
                    args.extend([
                        "-i".into(),
                        format!("{display}+{},{}", t.bounds.x, t.bounds.y),
                    ]);
                } else {
                    args.extend(["-i".into(), display]);
                }
            } else {
                args.extend(["-i".into(), display]);
            }
        }
    }
    args
}

pub fn build_audio_input_args(device_id: &str) -> Vec<String> {
    if cfg!(target_os = "windows") {
        vec![
            "-f".into(),
            "dshow".into(),
            "-thread_queue_size".into(),
            "512".into(),
            "-i".into(),
            format!("audio={device_id}"),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "-f".into(),
            "avfoundation".into(),
            "-i".into(),
            device_id.into(),
        ]
    } else {
        vec!["-f".into(), "pulse".into(), "-i".into(), device_id.into()]
    }
}

pub fn build_codec_args(spec: &VideoSpec) -> Vec<String> {
    let mut args = vec!["-c:v".into(), spec.encoder.ffmpeg_name.clone()];
    match spec.encoder.mode {
        EncoderMode::X264 | EncoderMode::Auto => {
            args.extend([
                "-preset".into(),
                spec.preset.x264_preset().into(),
                "-tune".into(),
                "zerolatency".into(),
                "-crf".into(),
                spec.crf.to_string(),
            ]);
        }
        EncoderMode::Nvenc => {
            let p = match spec.preset {
                QualityPreset::Low => "p1",
                QualityPreset::Balanced => "p3",
                QualityPreset::High => "p5",
            };
            args.extend([
                "-preset".into(),
                p.into(),
                "-cq".into(),
                spec.crf.to_string(),
            ]);
        }
        EncoderMode::Qsv => {
            args.extend([
                "-preset".into(),
                "veryfast".into(),
                "-global_quality".into(),
                spec.crf.to_string(),
            ]);
        }
        EncoderMode::Amf => {
            args.extend([
                "-quality".into(),
                "speed".into(),
                "-qp_i".into(),
                spec.crf.to_string(),
                "-qp_p".into(),
                spec.crf.to_string(),
            ]);
        }
    }
    args.extend(["-pix_fmt".into(), "yuv420p".into()]);
    args
}

pub fn build_record_args(spec: &VideoSpec) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-fflags".into(),
        "+nobuffer".into(),
        "-thread_queue_size".into(),
        "512".into(),
    ];

    args.extend(build_video_input_args(
        spec.backend,
        spec.target.as_ref(),
        spec.fps,
        spec.draw_mouse,
    ));

    let mut audio_inputs = 0usize;
    if let Some(ref sys) = spec.system_device {
        args.extend(build_audio_input_args(sys));
        audio_inputs += 1;
    }
    if let Some(ref mic) = spec.mic_device {
        args.extend(build_audio_input_args(mic));
        audio_inputs += 1;
    }

    if let Some(dur) = spec.duration_secs {
        args.extend(["-t".into(), format!("{dur:.3}")]);
    }

    let scale_filter = format!(
        "scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2",
        even(spec.width),
        even(spec.height),
        even(spec.width),
        even(spec.height)
    );
    args.extend(["-vf".into(), scale_filter]);

    if audio_inputs == 2 {
        args.extend([
            "-filter_complex".into(),
            "[1:a][2:a]amix=inputs=2:duration=first:dropout_transition=2[aout]".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "[aout]".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
        ]);
    } else if audio_inputs == 1 {
        args.extend([
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
        ]);
    } else {
        args.push("-an".into());
    }

    args.extend(build_codec_args(spec));
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        "-flush_packets".into(),
        "1".into(),
        spec.output_path.to_string_lossy().to_string(),
    ]);
    args
}

pub fn build_frame_args(
    backend: CaptureBackendKind,
    target: Option<&CaptureTarget>,
    width: Option<u32>,
    output_path: &Path,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
    ];
    args.extend(build_video_input_args(backend, target, 15, true));
    if let Some(w) = width {
        args.extend(["-vf".into(), format!("scale={}:-2", even(w))]);
    }
    args.extend([
        "-frames:v".into(),
        "1".into(),
        output_path.to_string_lossy().to_string(),
    ]);
    args
}

pub fn build_replay_args(
    spec: &VideoSpec,
    segment_secs: u32,
    max_segments: u32,
    segment_pattern: &Path,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "warning".into(),
        "-fflags".into(),
        "+nobuffer".into(),
        "-thread_queue_size".into(),
        "512".into(),
    ];

    args.extend(build_video_input_args(
        spec.backend,
        spec.target.as_ref(),
        spec.fps,
        spec.draw_mouse,
    ));

    let mut audio_inputs = 0usize;
    if let Some(ref sys) = spec.system_device {
        args.extend(build_audio_input_args(sys));
        audio_inputs += 1;
    }
    if let Some(ref mic) = spec.mic_device {
        args.extend(build_audio_input_args(mic));
        audio_inputs += 1;
    }

    let scale_filter = format!(
        "scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2",
        even(spec.width),
        even(spec.height),
        even(spec.width),
        even(spec.height)
    );
    args.extend(["-vf".into(), scale_filter]);

    if audio_inputs == 2 {
        args.extend([
            "-filter_complex".into(),
            "[1:a][2:a]amix=inputs=2:duration=first:dropout_transition=2[aout]".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "[aout]".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
        ]);
    } else if audio_inputs == 1 {
        args.extend([
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
        ]);
    } else {
        args.push("-an".into());
    }

    args.extend(build_codec_args(spec));
    let gop = (spec.fps * segment_secs.max(1)).to_string();
    args.extend([
        "-g".into(),
        gop,
        "-keyint_min".into(),
        spec.fps.to_string(),
        "-sc_threshold".into(),
        "0".into(),
        "-f".into(),
        "segment".into(),
        "-segment_time".into(),
        segment_secs.max(1).to_string(),
        "-segment_wrap".into(),
        max_segments.max(2).to_string(),
        "-reset_timestamps".into(),
        "1".into(),
        segment_pattern.to_string_lossy().to_string(),
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Bounds;

    #[test]
    fn parses_dshow_audio_devices_old_and_new_formats() {
        let sample = r#"
[dshow @ 000] DirectShow video devices (some may be both video and audio devices)
[dshow @ 000]  "Integrated Webcam"
[dshow @ 000]     Alternative name "@device_pnp_..."
[dshow @ 000] DirectShow audio devices
[dshow @ 000]  "Microphone Array (Realtek)"
[dshow @ 000]     Alternative name "@device_cm_..."
[dshow @ 000]  "Stereo Mix (Realtek)"
[dshow @ 000] "CABLE Output (VB-Audio Virtual Cable)" (audio)
"#;
        let devs = parse_dshow_audio_devices(sample);
        assert_eq!(devs.len(), 3);
        assert_eq!(devs[0].kind, AudioDeviceKind::Mic);
        assert_eq!(devs[1].kind, AudioDeviceKind::System);
        assert_eq!(devs[2].kind, AudioDeviceKind::System);
    }

    #[test]
    fn resolves_selectable_audio_modes() {
        let devs = vec![
            AudioDevice {
                id: "Mic 1".into(),
                name: "Mic 1".into(),
                kind: AudioDeviceKind::Mic,
                backend: "dshow".into(),
            },
            AudioDevice {
                id: "Stereo Mix".into(),
                name: "Stereo Mix".into(),
                kind: AudioDeviceKind::System,
                backend: "dshow".into(),
            },
        ];
        assert_eq!(
            resolve_audio_selection(AudioMode::None, None, None, &devs).unwrap(),
            (None, None)
        );
        assert_eq!(
            resolve_audio_selection(AudioMode::Mic, None, None, &devs).unwrap(),
            (Some("Mic 1".into()), None)
        );
        assert_eq!(
            resolve_audio_selection(AudioMode::System, None, None, &devs).unwrap(),
            (None, Some("Stereo Mix".into()))
        );
        assert_eq!(
            resolve_audio_selection(AudioMode::Both, None, None, &devs).unwrap(),
            (Some("Mic 1".into()), Some("Stereo Mix".into()))
        );
    }

    #[test]
    fn record_args_include_amix_when_both_audio_enabled() {
        let spec = VideoSpec {
            target: Some(CaptureTarget {
                id: "window:1".into(),
                kind: TargetKind::Window,
                title: "Roblox Studio".into(),
                process_name: None,
                pid: None,
                bounds: Bounds {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                },
                primary: false,
            }),
            width: 1281,
            height: 721,
            fps: 30,
            crf: 28,
            preset: QualityPreset::Low,
            draw_mouse: true,
            backend: CaptureBackendKind::Gdigrab,
            encoder: ResolvedEncoder {
                ffmpeg_name: "libx264".into(),
                mode: EncoderMode::X264,
            },
            mic_device: Some("Mic".into()),
            system_device: Some("Stereo Mix".into()),
            duration_secs: Some(5.0),
            output_path: PathBuf::from("out.mp4"),
        };
        let args = build_record_args(&spec);
        assert!(args.iter().any(|a| a.contains("amix=inputs=2")));
        assert!(args.iter().any(|a| a.contains("1280:720")));
        assert!(args.iter().any(|a| a == "ultrafast"));
        assert!(args.iter().any(|a| a == "title=Roblox Studio"));
    }
}
