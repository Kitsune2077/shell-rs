//! Windows: a native modal dialog (the system's file picker) disables the
//! window it belongs to while it is up. If it ends up behind that window,
//! hidden, or on a monitor that is gone, the window takes no click and its
//! close button does nothing: ShellRS looks frozen. Watch for that state
//! and put the dialog back where the user can see and answer it.
//!
//! Only Windows needs this: its pickers are native modal windows. The
//! dialogs drawn inside the window never disable it.

use std::time::Duration;

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
        MonitorFromRect, MonitorFromWindow,
    },
    UI::WindowsAndMessaging::{
        BringWindowToTop, GWL_STYLE, GetForegroundWindow, GetLastActivePopup, GetWindowLongW,
        GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE,
        SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos, ShowWindow,
        WS_DISABLED,
    },
};

/// How often the owner is looked at. A dialog left behind is noticed long
/// before anyone calls the window frozen.
const LOOK_EVERY: Duration = Duration::from_millis(750);

/// Start watching the main window for a native modal dialog that left the
/// window disabled where the user cannot answer it.
pub fn watch_modal_dialogs(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    // A raw `HWND` is not `Send`; the number is, and the thread turns it
    // back into the handle it belongs to.
    let owner = handle.hwnd.get();
    // One main window per process: the thread ends with it, or with the
    // process if the handle is reused by another one.
    let _ = std::thread::Builder::new()
        .name("shellrs-window-health".into())
        .spawn(move || {
            let owner = owner as HWND;
            loop {
                std::thread::sleep(LOOK_EVERY);
                if !mine(owner) {
                    break;
                }
                let Some(popup) = blocked_by(owner) else {
                    continue;
                };
                // SAFETY: `popup` is a live window of this thread's process,
                // found by `blocked_by`; the calls only show and move it.
                unsafe {
                    if IsWindowVisible(popup) == 0 {
                        ShowWindow(popup, SW_SHOW);
                    }
                    if IsIconic(popup) != 0 {
                        ShowWindow(popup, SW_RESTORE);
                    }
                    move_onto_screen(popup, owner);
                    // The user may already be typing in it: only bring it
                    // forward when it is not the one in front.
                    if GetForegroundWindow() != popup {
                        BringWindowToTop(popup);
                        SetForegroundWindow(popup);
                    }
                }
            }
        });
}

/// How the owner and its modal dialog stand, as the watchdog decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Standing {
    owner_enabled: bool,
    owner_in_front: bool,
    popup_exists: bool,
    popup_in_front: bool,
}

/// Whether a dialog should be brought forward: the owner is disabled by
/// one, and the user is at the owner or at that dialog. Another app in
/// front is left alone; a dialog behind it is not worth stealing the focus
/// back for.
fn needs_attention(standing: Standing) -> bool {
    standing.popup_exists
        && !standing.owner_enabled
        && (standing.owner_in_front || standing.popup_in_front)
}

/// The dialog that disabled `owner`, when the user is back at it: the one
/// Windows keeps as its last active popup. `None` when the owner is not
/// disabled, the popup is gone, or neither the owner nor the popup is in
/// front.
fn blocked_by(owner: HWND) -> Option<HWND> {
    // SAFETY: `owner` is checked to be a live window of ours by the caller.
    unsafe {
        let popup = GetLastActivePopup(owner);
        let popup_exists = !popup.is_null() && popup != owner && IsWindow(popup) != 0;
        let foreground = GetForegroundWindow();
        // A disabled window carries `WS_DISABLED`; `IsWindowEnabled` lives in
        // a module this build does not pull in.
        let disabled = GetWindowLongW(owner, GWL_STYLE) as u32 & WS_DISABLED != 0;
        needs_attention(Standing {
            owner_enabled: !disabled,
            owner_in_front: foreground == owner,
            popup_exists,
            popup_in_front: popup_exists && foreground == popup,
        })
        .then_some(popup)
    }
}

/// Whether `hwnd` is still this process's window: a closed window's handle
/// may be given to another one, and that one is not ours to move.
fn mine(hwnd: HWND) -> bool {
    // SAFETY: `HWND` is only a handle; `IsWindow` and
    // `GetWindowThreadProcessId` accept a stale one.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        let mut process = 0u32;
        GetWindowThreadProcessId(hwnd, &mut process);
        process == std::process::id()
    }
}

/// Bring a dialog that sits entirely off every monitor back to the middle
/// of the monitor the main window is on (a monitor unplugged while the
/// picker was up, a saved position on a screen that is gone).
///
/// # Safety
///
/// `popup` and `owner` must be live windows.
unsafe fn move_onto_screen(popup: HWND, owner: HWND) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the caller says both handles are live.
    unsafe {
        if GetWindowRect(popup, &mut rect) == 0 {
            return;
        }
        if !MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null() {
            return;
        }
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let work = info.rcWork;
        let x = work.left + ((work.right - work.left) - width) / 2;
        let y = work.top + ((work.bottom - work.top) - height) / 2;
        SetWindowPos(
            popup,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disabled_owner_gets_its_dialog_back_only_when_the_user_is_there() {
        let base = Standing {
            owner_enabled: false,
            owner_in_front: true,
            popup_exists: true,
            popup_in_front: false,
        };
        assert!(needs_attention(base));
        assert!(needs_attention(Standing {
            owner_in_front: false,
            popup_in_front: true,
            ..base
        }));
        // The owner is not disabled: no native dialog is blocking it.
        assert!(!needs_attention(Standing {
            owner_enabled: true,
            ..base
        }));
        // Another application is in front: do not steal the focus back.
        assert!(!needs_attention(Standing {
            owner_in_front: false,
            popup_in_front: false,
            ..base
        }));
        // No dialog to bring forward.
        assert!(!needs_attention(Standing {
            popup_exists: false,
            ..base
        }));
    }

    #[test]
    fn a_dialog_off_every_monitor_is_moved_back_onto_one() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };

        fn wide(text: &str) -> Vec<u16> {
            text.encode_utf16().chain(Some(0)).collect()
        }

        // SAFETY: the test owns the window it creates and destroys, on the
        // thread that made it.
        unsafe {
            let class = wide("STATIC");
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                200,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null(), "no test window");
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                -10_000,
                -10_000,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let mut off = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            assert!(GetWindowRect(window, &mut off) != 0);
            assert!(
                MonitorFromRect(&off, MONITOR_DEFAULTTONULL).is_null(),
                "the test window starts off every monitor"
            );

            move_onto_screen(window, window);

            let mut back = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            assert!(GetWindowRect(window, &mut back) != 0);
            assert!(
                !MonitorFromRect(&back, MONITOR_DEFAULTTONULL).is_null(),
                "the dialog was not moved onto a monitor"
            );
            DestroyWindow(window);
        }
    }
}
