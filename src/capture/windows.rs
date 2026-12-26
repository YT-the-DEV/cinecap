use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, FALSE, HWND, LPARAM, RECT, TRUE};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetShellWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, MONITORINFOF_PRIMARY,
};

use crate::capture::CaptureBackend;
use crate::error::Result;
use crate::types::{Bounds, CaptureTarget, TargetKind};

pub struct WindowsCaptureBackend;

impl CaptureBackend for WindowsCaptureBackend {
    fn list_targets(&self) -> Result<Vec<CaptureTarget>> {
        let mut targets = Vec::new();
        targets.extend(enum_monitors());
        targets.extend(enum_windows());
        Ok(targets)
    }
}

fn enum_monitors() -> Vec<CaptureTarget> {
    let mut monitors: Vec<CaptureTarget> = Vec::new();

    unsafe extern "system" fn callback(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam as *mut Vec<CaptureTarget>);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

        if GetMonitorInfoW(hmonitor, &mut info as *mut MONITORINFOEXW as *mut _) != 0 {
            let r = info.monitorInfo.rcMonitor;
            let width = (r.right - r.left).max(0) as u32;
            let height = (r.bottom - r.top).max(0) as u32;
            let primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let index = list.len();
            let device_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = OsString::from_wide(&info.szDevice[..device_len])
                .to_string_lossy()
                .to_string();

            list.push(CaptureTarget {
                id: format!("display:{index}"),
                kind: TargetKind::Display,
                title: if primary {
                    format!("Primary Display ({device_name})")
                } else {
                    format!("Display {} ({device_name})", index + 1)
                },
                process_name: None,
                pid: None,
                bounds: Bounds {
                    x: r.left,
                    y: r.top,
                    width,
                    height,
                },
                primary,
            });
        }
        TRUE
    }

    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(callback),
            &mut monitors as *mut Vec<CaptureTarget> as LPARAM,
        );
    }

    if monitors.is_empty() {
        monitors.push(CaptureTarget {
            id: "display:0".to_string(),
            kind: TargetKind::Display,
            title: "Primary Display".to_string(),
            process_name: None,
            pid: None,
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
            primary: true,
        });
    }

    monitors
}

fn enum_windows() -> Vec<CaptureTarget> {
    let mut windows: Vec<CaptureTarget> = Vec::new();
    let shell_hwnd = unsafe { GetShellWindow() };

    struct EnumState<'a> {
        list: &'a mut Vec<CaptureTarget>,
        shell_hwnd: HWND,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam as *mut EnumState<'_>);
        if hwnd == state.shell_hwnd || IsWindowVisible(hwnd) == 0 {
            return TRUE;
        }

        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return TRUE;
        }

        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return TRUE;
        }
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        if width < 40 || height < 40 {
            return TRUE;
        }

        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return TRUE;
        }
        let title = OsString::from_wide(&buf[..copied as usize])
            .to_string_lossy()
            .trim()
            .to_string();
        if title.is_empty() {
            return TRUE;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process_name = if pid != 0 {
            query_process_name(pid)
        } else {
            None
        };

        state.list.push(CaptureTarget {
            id: format!("window:{}", hwnd as usize),
            kind: TargetKind::Window,
            title,
            process_name,
            pid: if pid != 0 { Some(pid) } else { None },
            bounds: Bounds {
                x: rect.left,
                y: rect.top,
                width,
                height,
            },
            primary: false,
        });

        TRUE
    }

    let mut state = EnumState {
        list: &mut windows,
        shell_hwnd,
    };

    unsafe {
        let _ = EnumWindows(Some(callback), &mut state as *mut EnumState<'_> as LPARAM);
    }

    let _ = FALSE;
    windows
}

fn query_process_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        let full = OsString::from_wide(&buf[..size as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
    }
}
