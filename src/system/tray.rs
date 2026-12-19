//! Windows notification-area integration for the wallpaper player.
//!
//! The normal process owns the tray icon and the D3D11 wallpaper window.
//! The editor is launched on demand as a separate process, so its egui,
//! image-preview textures, and file-dialog dependencies are not loaded during
//! normal wallpaper playback.

#![allow(static_mut_refs)]

use std::{
    mem::size_of,
    process::{Child, Command},
};

use windows::{
    core::{Error, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION,
                LoadIconW, MF_SEPARATOR, MF_STRING, PostMessageW,
                SetForegroundWindow, ShowWindow, TrackPopupMenu, TPM_RIGHTBUTTON,
                TPM_RETURNCMD, WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_NULL,
                WM_RBUTTONUP, SW_HIDE, SW_SHOW,
            },
        },
    },
};

pub const CALLBACK_MESSAGE: u32 = WM_APP + 0x31;
pub const PLAYER_CONTROL_MESSAGE: u32 = WM_APP + 0x32;
pub const PLAYER_REFRESH_MESSAGE: u32 = WM_APP + 0x33;
const TRAY_ID: u32 = 1;

const CMD_TOGGLE_PLAYBACK: usize = 1001;
const CMD_OPEN_EDITOR: usize = 1002;
const CMD_EXIT: usize = 1003;

static mut IS_PAUSED: bool = false;
static mut EDITOR_PROCESS: Option<Child> = None;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn notification_data(hwnd: HWND) -> windows::Win32::UI::Shell::NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW::default();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = CALLBACK_MESSAGE;
    data.hIcon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
    let tip = wide("RustWallpaper - 动态壁纸");
    let count = tip.len().min(data.szTip.len());
    data.szTip[..count].copy_from_slice(&tip[..count]);
    data
}

/// Adds the tray icon after the desktop renderer has attached successfully.
pub fn install(hwnd: HWND) -> windows::core::Result<()> {
    let mut data = notification_data(hwnd);
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &mut data) };
    if !added.as_bool() {
        eprintln!("系统托盘图标创建失败。");
        return Err(Error::from_thread());
    }
    println!("System tray icon: CREATED");
    Ok(())
}

/// Removes the notification-area icon when the player exits.
pub fn remove(hwnd: HWND) {
    let mut data = NOTIFYICONDATAW::default();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        if let Some(mut child) = EDITOR_PROCESS.take() {
            let _ = child.try_wait();
        }
    }
}

unsafe fn open_editor() {
    unsafe {
        let editor_is_running = EDITOR_PROCESS
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if editor_is_running {
            eprintln!("编辑器已经打开。");
            return;
        }
        EDITOR_PROCESS = None;

        match std::env::current_exe() {
            // The unified animation editor combines image/layer editing, canvas
            // preview, timeline, keyframes, and animation properties.
            Ok(executable) => match Command::new(executable).arg("--timeline").spawn() {
                Ok(child) => EDITOR_PROCESS = Some(child),
                Err(error) => eprintln!("启动编辑器失败：{error}"),
            },
            Err(error) => eprintln!("无法定位 RustWallpaper.exe：{error}"),
        }
    }
}


unsafe fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let toggle_label = if IS_PAUSED { "继续播放" } else { "暂停壁纸" };
        let toggle = wide(toggle_label);
        let editor = wide("打开动画编辑器");
        let exit = wide("退出 RustWallpaper");

        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_PLAYBACK, PCWSTR(toggle.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_EDITOR, PCWSTR(editor.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, PCWSTR(exit.as_ptr()));

        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));

        match selected.0 as usize {
            CMD_TOGGLE_PLAYBACK => {
                IS_PAUSED = !IS_PAUSED;
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    PLAYER_CONTROL_MESSAGE,
                    WPARAM(if IS_PAUSED { 1 } else { 0 }),
                    LPARAM(0),
                );
                println!(
                    "Wallpaper playback: {}",
                    if IS_PAUSED { "PAUSED" } else { "RESUMED" }
                );
            }
            CMD_OPEN_EDITOR => open_editor(),
            CMD_EXIT => {
                // WM_CLOSE is handled by the renderer window procedure; WM_DESTROY
                // then removes this icon and terminates the message loop.
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            _ => {}
        }
    }
}

/// Handles the callback messages sent by Explorer for this notification icon.
pub fn handle_message(hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    let event = lparam.0 as u32;
    match event {
        WM_RBUTTONUP | WM_CONTEXTMENU => unsafe {
            show_menu(hwnd);
            Some(LRESULT(0))
        },
        WM_LBUTTONDBLCLK => unsafe {
            open_editor();
            Some(LRESULT(0))
        },
        _ => None,
    }
}
