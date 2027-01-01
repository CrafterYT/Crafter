#![allow(unsafe_code)] // Plain questions to Windows.

use windows::Win32::Foundation::POINT;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Now {
    Free,
    /// An app fills the whole screen.
    FullScreen,
    Locked,
}

pub fn now() -> Now {
    // SAFETY: takes nothing.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE) => Now::FullScreen,
        Ok(QUNS_NOT_PRESENT) => Now::Locked,
        _ => Now::Free,
    }
}

/// Percent, if this PC has a battery.
pub fn battery() -> Option<u8> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the structure is ours.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent)
}

/// The last input and where the mouse was then, to see whether the user took over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserInput {
    tick: u32,
    mouse: (i32, i32),
}

/// A nudge of the table is not a sign.
const FAR: i32 = 50;

impl UserInput {
    pub fn look() -> Self {
        let mut last = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let mut point = POINT::default();
        // SAFETY: both structures are ours, and the first knows its size.
        unsafe {
            let _ = GetLastInputInfo(&mut last);
            let _ = GetCursorPos(&mut point);
        }
        Self {
            tick: last.dwTime,
            mouse: (point.x, point.y),
        }
    }

    /// Whether the user pressed a key or moved the mouse far since `before`.
    pub fn is_active_since(self, before: Self) -> bool {
        let far = (self.mouse.0 - before.mouse.0)
            .abs()
            .max((self.mouse.1 - before.mouse.1).abs());
        self.tick != before.tick && (far == 0 || far > FAR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_is_not_the_user_taking_over() {
        let at = |tick, x| UserInput {
            tick,
            mouse: (x, 0),
        };
        assert!(!at(1, 0).is_active_since(at(1, 0)));
        assert!(!at(2, 30).is_active_since(at(1, 0)));
        assert!(at(2, 60).is_active_since(at(1, 0)));
        // A key: nothing moved.
        assert!(at(2, 0).is_active_since(at(1, 0)));
    }
}
