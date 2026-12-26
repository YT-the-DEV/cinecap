use std::process::Command;

use crate::capture::CaptureBackend;
use crate::error::Result;
use crate::types::{Bounds, CaptureTarget, TargetKind};

pub struct UnixCaptureBackend;

impl CaptureBackend for UnixCaptureBackend {
    fn list_targets(&self) -> Result<Vec<CaptureTarget>> {
        let mut targets = vec![CaptureTarget {
            id: "display:0".to_string(),
            kind: TargetKind::Display,
            title: "Primary Display".to_string(),
            process_name: None,
            pid: None,
            bounds: detect_primary_bounds().unwrap_or(Bounds {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            }),
            primary: true,
        }];

        // Best-effort X11 window listing via `wmctrl` when available.
        if let Ok(output) = Command::new("wmctrl").arg("-lpG").output() {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                for line in text.lines() {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    if parts.len() >= 9 {
                        let win_id = parts[0];
                        let pid = parts[2].parse::<u32>().ok();
                        let x = parts[3].parse::<i32>().unwrap_or(0);
                        let y = parts[4].parse::<i32>().unwrap_or(0);
                        let width = parts[5].parse::<u32>().unwrap_or(0);
                        let height = parts[6].parse::<u32>().unwrap_or(0);
                        let title = parts[8..].join(" ");
                        if width >= 40 && height >= 40 && !title.is_empty() {
                            targets.push(CaptureTarget {
                                id: format!("window:{win_id}"),
                                kind: TargetKind::Window,
                                title,
                                process_name: None,
                                pid,
                                bounds: Bounds {
                                    x,
                                    y,
                                    width,
                                    height,
                                },
                                primary: false,
                            });
                        }
                    }
                }
            }
        }

        Ok(targets)
    }
}

fn detect_primary_bounds() -> Option<Bounds> {
    let output = Command::new("xrandr").arg("--current").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if line.contains(" connected") && line.contains("primary") {
            for token in line.split_whitespace() {
                if let Some((wh, _rest)) = token.split_once('+') {
                    if let Some((w, h)) = wh.split_once('x') {
                        if let (Ok(width), Ok(height)) = (w.parse::<u32>(), h.parse::<u32>()) {
                            return Some(Bounds {
                                x: 0,
                                y: 0,
                                width,
                                height,
                            });
                        }
                    }
                }
            }
        }
    }
    None
}
