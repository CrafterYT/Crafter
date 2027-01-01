//! What Slint does not tell or do itself: monitors, power, what covers a window, and the
//! dialog that picks a file or folder.

#![allow(unsafe_code)] // Questions to Windows.

use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::Window;
use tokio::sync::oneshot;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
    MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, QUNS_BUSY,
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClientRect, GetForegroundWindow, GetSystemMetrics,
    GetWindowLongPtrW, SM_REMOTESESSION, SW_HIDE, SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WindowFromPoint,
};
use windows::core::HSTRING;

/// A rectangle on the whole desktop, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn new([left, top]: [i32; 2], width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    /// The nearest position at which something of this size fits, `gap` or more from the edges.
    pub fn fit(self, [x, y]: [i32; 2], width: i32, height: i32, gap: i32) -> [i32; 2] {
        // `max` last, so that the start stays visible if it does not fit at all.
        [
            x.min(self.right - width - gap).max(self.left + gap),
            y.min(self.bottom - height - gap).max(self.top + gap),
        ]
    }

    /// Moves something that is close to an edge to that edge.
    pub fn snap(self, at: [i32; 2], width: i32, height: i32, reach: i32) -> [i32; 2] {
        let [mut x, mut y] = self.fit(at, width, height, 0);
        for (value, edge) in [(&mut x, self.left), (&mut y, self.top)] {
            if *value - edge <= reach {
                *value = edge;
            }
        }
        if self.right - width - x <= reach {
            x = self.right - width;
        }
        if self.bottom - height - y <= reach {
            y = self.bottom - height;
        }
        [x, y]
    }
}

impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

/// How the PC is used right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Situation {
    pub on_battery: bool,
    pub remote: bool,
    /// A game, film or presentation fills the screen.
    pub full_screen: bool,
}

pub fn situation() -> Situation {
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: `power` outlives the call; the others only return a number.
    unsafe {
        Situation {
            on_battery: GetSystemPowerStatus(&mut power).is_ok() && power.ACLineStatus == 0,
            remote: GetSystemMetrics(SM_REMOTESESSION) != 0,
            full_screen: SHQueryUserNotificationState().is_ok_and(|state| {
                [
                    QUNS_BUSY,
                    QUNS_RUNNING_D3D_FULL_SCREEN,
                    QUNS_PRESENTATION_MODE,
                ]
                .contains(&state)
            }),
        }
    }
}

fn handle(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Whether other windows hide all of this one. Looks at 48 points, which takes microseconds.
pub fn is_covered(window: &Window) -> bool {
    const COLUMNS: i32 = 8;
    const ROWS: i32 = 6;
    let Some(window) = handle(window) else {
        return false;
    };
    let mut size = RECT::default();
    // SAFETY: Plain questions about a window of this thread; `size` and `point` outlive them.
    unsafe {
        if GetClientRect(window, &mut size).is_err() || size.right < COLUMNS || size.bottom < ROWS {
            return false;
        }
        !(0..COLUMNS * ROWS).any(|index| {
            let mut point = POINT {
                x: size.right * (2 * (index % COLUMNS) + 1) / (2 * COLUMNS),
                y: size.bottom * (2 * (index / COLUMNS) + 1) / (2 * ROWS),
            };
            let _ = ClientToScreen(window, &mut point);
            GetAncestor(WindowFromPoint(point), GA_ROOT) == window
        })
    }
}

/// Whether the user is working in this window.
pub fn is_in_front(window: &Window) -> bool {
    // SAFETY: Only returns a handle.
    handle(window) == Some(unsafe { GetForegroundWindow() })
}

/// Keeps a window out of the taskbar and Alt+Tab, and unless `focusable`, away from the
/// keyboard focus.
pub fn make_quiet(window: &Window, focusable: bool) {
    let Some(window) = handle(window) else { return };
    let quiet = if focusable {
        WS_EX_TOOLWINDOW
    } else {
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
    };
    // SAFETY: Changes the style of a window of this thread.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | quiet.0 as isize);
    }
}

/// Shows or hides a window without taking the focus from the app the user works in.
pub fn show_quietly(window: &Window, show: bool) {
    let Some(window) = handle(window) else { return };
    // SAFETY: A window of this thread.
    unsafe {
        let _ = ShowWindow(window, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub fn mouse_is_down() -> bool {
    // SAFETY: Only returns a number. The highest bit is set while the button is held.
    unsafe { GetAsyncKeyState(VK_LBUTTON.0.into()) < 0 }
}

/// The part of the screen without the taskbar, if anything of `area` is on a screen.
pub fn screen_of(area: Area) -> Option<Area> {
    let area = RECT {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
    };
    // SAFETY: `area` outlives the call.
    work_area(unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONULL) })
}

/// The screen the user is working on.
pub fn active_screen() -> Option<Area> {
    // SAFETY: Both take and return handles only, and any handle is allowed.
    work_area(unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST) })
}

fn work_area(monitor: HMONITOR) -> Option<Area> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` outlives the call and says how large it is.
    let known = unsafe { GetMonitorInfoW(monitor, &mut info) };
    known.as_bool().then(|| info.rcWork.into())
}

/// Asks the user for a file or a folder. `None` if they cancel.
pub async fn pick(folder: bool, title: &str, owner: Option<&Window>) -> Option<String> {
    let title = HSTRING::from(title);
    // A handle may not be sent to another thread, but its number may.
    let owner = owner.and_then(handle).map(|window| window.0 as isize);
    let (done, answer) = oneshot::channel();
    // The dialog runs its own loop, so it gets a thread and the orb keeps moving.
    std::thread::Builder::new()
        .name("crafter-dialog".into())
        .spawn(move || {
            let owner = owner.map(|window| HWND(window as *mut _));
            let _ = done.send(ask(folder, &title, owner).ok());
        })
        .ok()?;
    answer.await.ok().flatten()
}

fn ask(folder: bool, title: &HSTRING, owner: Option<HWND>) -> windows::core::Result<String> {
    // SAFETY: COM is started on this thread before the dialog is made, and stopped after its
    // last use. Windows allocated the path, and it is freed once.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let answer = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let kind = if folder {
                FOS_PICKFOLDERS
            } else {
                Default::default()
            };
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | kind)?;
            dialog.SetTitle(title)?;
            dialog.Show(owner)?;
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = path.to_string();
            CoTaskMemFree(Some(path.0.cast()));
            Ok(text?)
        })();
        CoUninitialize();
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1040,
    };

    #[test]
    fn windows_stay_on_the_screen() {
        assert_eq!(SCREEN.fit([-2500, 1000], 88, 88, 0), [-1920, 952]);
        assert_eq!(SCREEN.fit([-10, -10], 88, 88, 24), [-112, 24]);
        assert_eq!(SCREEN.fit([0, 0], 5000, 88, 0), [-1920, 0]);
    }

    #[test]
    fn close_edges_attract() {
        assert_eq!(SCREEN.snap([-1910, 400], 88, 88, 16), [-1920, 400]);
        assert_eq!(SCREEN.snap([-100, 945], 88, 88, 16), [-88, 952]);
        assert_eq!(SCREEN.snap([-1000, 400], 88, 88, 16), [-1000, 400]);
    }
}
