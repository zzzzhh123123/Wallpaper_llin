//! Windows desktop wallpaper window hosting.
//!
//! This uses the conventional Progman/WorkerW shell-window layout used by
//! Windows 10 live-wallpaper applications. The 0x052C message is an
//! undocumented Explorer behavior, so failure is handled by keeping the
//! regular preview window instead of preventing the app from starting.

use windows::{
    core::{BOOL, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, FindWindowExW, FindWindowW, GetParent, GetSystemMetrics,
            SendMessageTimeoutW, SetParent, SetWindowLongPtrW, SetWindowPos,
            SMTO_ABORTIFHUNG, SM_CXSCREEN, SM_CYSCREEN, GWL_STYLE,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
            WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW,
        },
    },
};

// NUL-terminated UTF-16 class names used by Explorer.
static PROGMAN_CLASS: [u16; 8] = [80, 114, 111, 103, 109, 97, 110, 0];
static SHELLDLL_DEFVIEW_CLASS: [u16; 17] = [
    83, 72, 69, 76, 76, 68, 76, 76, 95, 68, 101, 102, 86, 105, 101, 119, 0,
];
static WORKERW_CLASS: [u16; 8] = [87, 111, 114, 107, 101, 114, 87, 0];

// EnumWindows callback: locate the WorkerW sibling immediately following
// the top-level window that contains the desktop icon view.
unsafe extern "system" fn find_wallpaper_worker(top: HWND, data: LPARAM) -> BOOL {
    let output = data.0 as *mut HWND;
    if output.is_null() {
        return BOOL(0);
    }

    let shell_view = unsafe {
        FindWindowExW(
            Some(top),
            None,
            PCWSTR(SHELLDLL_DEFVIEW_CLASS.as_ptr()),
            PCWSTR::null(),
        )
        .unwrap_or_default()
    };

    if shell_view.0 != 0 {
        let worker = unsafe {
            FindWindowExW(
                None,
                Some(top),
                PCWSTR(WORKERW_CLASS.as_ptr()),
                PCWSTR::null(),
            )
            .unwrap_or_default()
        };

        if worker.0 != 0 {
            unsafe {
                *output = worker;
            }
            return BOOL(0);
        }
    }

    BOOL(1)
}

/// Embed the supplied HWND in the WorkerW desktop layer.
///
/// Returns Some((width, height)) when attached. Returns None when the
/// expected Explorer WorkerW layer is unavailable; the caller can then show
/// the original normal preview window.
pub unsafe fn attach_to_desktop(
    hwnd: HWND,
) -> windows::core::Result<Option<(i32, i32)>> {
    unsafe {
        let progman = match FindWindowW(
            PCWSTR(PROGMAN_CLASS.as_ptr()),
            PCWSTR::null(),
        ) {
            Ok(window) if window.0 != 0 => window,
            _ => return Ok(None),
        };

        // Ask Explorer to create the WorkerW layer if it has not already.
        // This message is undocumented; a timeout prevents waiting forever.
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );

        let mut workerw = HWND(0);
        let output_ptr = &mut workerw as *mut HWND;
        EnumWindows(
            Some(find_wallpaper_worker),
            LPARAM(output_ptr as isize),
        )?;

        if workerw.0 == 0 {
            return Ok(None);
        }

        // This initial version targets the primary display. Multi-monitor
        // placement will be added after the first desktop test succeeds.
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0 || height <= 0 {
            return Ok(None);
        }

        // SetParent does not update WS_CHILD/WS_POPUP automatically.
        // Microsoft recommends setting WS_CHILD before assigning a
        // non-null parent. Its return value may be NULL for a top-level
        // window's previous parent, so verify the resulting parent.
        let child_style =
            WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;
        let _ = SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            child_style.0 as isize,
        );
        let _ = SetParent(hwnd, Some(workerw));

        let actual_parent = GetParent(hwnd).unwrap_or_default();
        if actual_parent != workerw {
            // Restore ordinary top-level window style if Explorer rejected
            // the reparent operation.
            let _ = SetParent(hwnd, None);
            let _ = SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                WS_OVERLAPPEDWINDOW.0 as isize,
            );
            return Ok(None);
        }

        // Size the child window without showing it. The main application
        // calls ShowWindow only after the D3D11 image renderer is initialized.
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
        )?;

        Ok(Some((width, height)))
    }
}
