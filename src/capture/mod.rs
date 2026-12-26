use crate::error::{CineCapError, Result};
use crate::types::CaptureTarget;

#[cfg(not(target_os = "windows"))]
mod unix;
#[cfg(target_os = "windows")]
mod windows;

pub trait CaptureBackend: Send + Sync {
    fn list_targets(&self) -> Result<Vec<CaptureTarget>>;
}

pub fn default_backend() -> Box<dyn CaptureBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsCaptureBackend)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Box::new(unix::UnixCaptureBackend)
    }
}

/// Resolve a user-supplied target string (ID, "desktop", "display:0", or title/process substring).
pub fn resolve_target(
    targets: &[CaptureTarget],
    selector: Option<&str>,
) -> Result<Option<CaptureTarget>> {
    let Some(raw) = selector.map(str::trim).filter(|s| !s.is_empty()) else {
        // Default to primary display.
        return Ok(targets.iter().find(|t| t.primary).cloned().or_else(|| {
            targets
                .iter()
                .find(|t| t.kind == crate::types::TargetKind::Display)
                .cloned()
        }));
    };

    let lower = raw.to_ascii_lowercase();
    if lower == "desktop" || lower == "screen" || lower == "primary" {
        return Ok(targets.iter().find(|t| t.primary).cloned().or_else(|| {
            targets
                .iter()
                .find(|t| t.kind == crate::types::TargetKind::Display)
                .cloned()
        }));
    }

    if let Some(exact) = targets.iter().find(|t| t.id.eq_ignore_ascii_case(raw)) {
        return Ok(Some(exact.clone()));
    }

    if let Some(matched) = targets.iter().find(|t| {
        t.title.to_ascii_lowercase().contains(&lower)
            || t.process_name
                .as_deref()
                .map(|p| p.to_ascii_lowercase().contains(&lower))
                .unwrap_or(false)
    }) {
        return Ok(Some(matched.clone()));
    }

    Err(CineCapError::TargetNotFound(format!(
        "'{raw}'. Run `cinecap targets` or call `cinecap_list_targets` to inspect available targets."
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Bounds, TargetKind};

    fn sample_targets() -> Vec<CaptureTarget> {
        vec![
            CaptureTarget {
                id: "display:0".to_string(),
                kind: TargetKind::Display,
                title: "Primary Display".to_string(),
                process_name: None,
                pid: None,
                bounds: Bounds {
                    x: 0,
                    y: 0,
                    width: 1366,
                    height: 768,
                },
                primary: true,
            },
            CaptureTarget {
                id: "window:101".to_string(),
                kind: TargetKind::Window,
                title: "MyGame - Roblox Studio".to_string(),
                process_name: Some("RobloxStudioBeta.exe".to_string()),
                pid: Some(4242),
                bounds: Bounds {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                },
                primary: false,
            },
        ]
    }

    #[test]
    fn resolves_default_to_primary_display() {
        let targets = sample_targets();
        let resolved = resolve_target(&targets, None).unwrap().unwrap();
        assert_eq!(resolved.id, "display:0");
    }

    #[test]
    fn resolves_by_title_substring_case_insensitive() {
        let targets = sample_targets();
        let resolved = resolve_target(&targets, Some("roblox studio"))
            .unwrap()
            .unwrap();
        assert_eq!(resolved.id, "window:101");
    }

    #[test]
    fn returns_error_on_unknown_target() {
        let targets = sample_targets();
        assert!(resolve_target(&targets, Some("nonexistent-app")).is_err());
    }
}
