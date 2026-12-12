//! Windows desktop wallpaper host discovery and window attachment.
//!
//! The WorkerW discovery message (0x052C) is an undocumented Explorer behavior.
//! This module uses a timeout and fails clearly if the expected desktop host is absent.

use std::{thread, time::Duration};

use windows::{
    core::{BOOL, PCWSTR},
    Win32::Foundation::HWND,
};

const WM_SPAWN_WORKER: u32 = 0x052C;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

const GWL_STYLE: i32 = -16;
const WS_CHILD: isize = 0x4000_0000;
const WS_POPUP: isize = 0x8000_0000_u32 as isize;
const WS_OVERLAPPEDWINDOW: isize = 0x00CF_0000;
const WS_VISIBLE: isize = 0x1000_0000;

const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class_name: PCWSTR, window_name: PCWSTR) -> HWND;
    fn FindWindowExW(
        parent: HWND,
        child_after: HWND,
        class_name: PCWSTR,
        window_name: PCWSTR,
    ) -> HWND;
    fn SendMessageTimeoutW(
        hwnd: HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout_ms: u32,
        result: *mut usize,
    ) -> isize;
    fn SetParent(child: HWND, new_parent: HWND) -> HWND;
    fn GetParent(hwnd: HWND) -> HWND;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> BOOL;
    fn GetSystemMetrics(index: i32) -> i32;
}

/// Returns the primary display dimensions in physical pixels.
pub fn primary_screen_size() -> (i32, i32) {
    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;

    unsafe {
        (
            GetSystemMetrics(SM_CXSCREEN).max(1),
            GetSystemMetrics(SM_CYSCREEN).max(1),
        )
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

/// Finds the WorkerW sibling that sits behind the desktop icon view.
unsafe fn find_wallpaper_worker(progman: HWND) -> Option<HWND> {
    let worker_class = wide("WorkerW");
    let def_view_class = wide("SHELLDLL_DefView");
    let null = HWND::default();

    // Windows 10 commonly places SHELLDLL_DefView directly under Progman.
    // The wallpaper WorkerW is the next top-level WorkerW sibling after Progman.
    let progman_def_view = unsafe {
        FindWindowExW(
            progman,
            null,
            PCWSTR(def_view_class.as_ptr()),
            PCWSTR::null(),
        )
    };

    if progman_def_view.0 != std::ptr::null_mut() {
        let sibling_worker = unsafe {
            FindWindowExW(
                null,
                progman,
                PCWSTR(worker_class.as_ptr()),
                PCWSTR::null(),
            )
        };

        if sibling_worker.0 != std::ptr::null_mut() {
            return Some(sibling_worker);
        }
    }

    // Fallback for shell layouts where SHELLDLL_DefView is hosted by a
    // WorkerW window rather than directly by Progman.
    let mut current = unsafe {
        FindWindowExW(
            null,
            null,
            PCWSTR(worker_class.as_ptr()),
            PCWSTR::null(),
        )
    };

    while current.0 != std::ptr::null_mut() {
        let def_view = unsafe {
            FindWindowExW(
                current,
                null,
                PCWSTR(def_view_class.as_ptr()),
                PCWSTR::null(),
            )
        };

        if def_view.0 != std::ptr::null_mut() {
            let wallpaper_worker = unsafe {
                FindWindowExW(
                    null,
                    current,
                    PCWSTR(worker_class.as_ptr()),
                    PCWSTR::null(),
                )
            };

            if wallpaper_worker.0 != std::ptr::null_mut() {
                return Some(wallpaper_worker);
            }
        }

        current = unsafe {
            FindWindowExW(
                null,
                current,
                PCWSTR(worker_class.as_ptr()),
                PCWSTR::null(),
            )
        };
    }

    // Newer shell layouts may expose a WorkerW directly below Progman.
    let child_worker = unsafe {
        FindWindowExW(
            progman,
            null,
            PCWSTR(worker_class.as_ptr()),
            PCWSTR::null(),
        )
    };

    if child_worker.0 != std::ptr::null_mut() {
        return Some(child_worker);
    }

    None
}

/// Attaches the renderer window to the desktop's wallpaper WorkerW.
pub fn attach_to_desktop(hwnd: HWND, width: i32, height: i32) -> windows::core::Result<()> {
    let progman_class = wide("Progman");
    let progman = unsafe {
        FindWindowW(PCWSTR(progman_class.as_ptr()), PCWSTR::null())
    };

    if progman.0 == std::ptr::null_mut() {
        eprintln!("无法找到 Windows 桌面管理窗口 Progman。");
        return Err(windows::core::Error::from_thread());
    }

    // Ask Explorer to create the wallpaper WorkerW. This shell message is undocumented.
    // On some Windows 10 shell builds, (wParam=0, lParam=0) does not create
    // the wallpaper host. The 0xD/0x1 sequence is used by current wallpaper
    // implementations; send both variants for compatibility.
    let mut shell_result = 0usize;
    let first_message = unsafe {
        SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKER,
            0xD,
            0,
            SMTO_ABORTIFHUNG,
            1500,
            &mut shell_result,
        )
    };
    let second_message = unsafe {
        SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKER,
            0xD,
            1,
            SMTO_ABORTIFHUNG,
            1500,
            &mut shell_result,
        )
    };

    if first_message == 0 && second_message == 0 {
        eprintln!("通知 Windows 桌面创建 WorkerW 未得到响应；继续尝试查找现有桌面宿主。");
    }

    let mut wallpaper_worker = None;
    for _ in 0..10 {
        wallpaper_worker = unsafe { find_wallpaper_worker(progman) };
        if wallpaper_worker.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let wallpaper_worker = wallpaper_worker.ok_or_else(|| {
        eprintln!("无法找到位于桌面图标后方的 WorkerW 窗口。");
        windows::core::Error::from_thread()
    })?;

    // SetParent does not update window styles automatically. Convert the preview
    // window into a child window before positioning it inside WorkerW.
    let old_style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    let new_style =
        (old_style & !(WS_POPUP | WS_OVERLAPPEDWINDOW)) | WS_CHILD | WS_VISIBLE;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
        SetParent(hwnd, wallpaper_worker);
    }

    let actual_parent = unsafe { GetParent(hwnd) };
    if actual_parent != wallpaper_worker {
        eprintln!("将渲染窗口挂载到 WorkerW 失败。");
        return Err(windows::core::Error::from_thread());
    }

    let positioned = unsafe {
        SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    };

    if positioned.0 == 0 {
        eprintln!("无法将壁纸窗口调整为主显示器尺寸。");
        return Err(windows::core::Error::from_thread());
    }

    println!("Desktop WorkerW: FOUND");
    println!("Desktop Attachment: SUCCESS");
    Ok(())
}
