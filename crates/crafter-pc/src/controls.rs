//! The controls of a window, through UI Automation, which screen readers use too.

#![allow(unsafe_code)] // UI Automation is a COM interface.

use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationValuePattern,
    TreeScope_Descendants, UIA_BoundingRectanglePropertyId, UIA_CONTROLTYPE_ID,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_InvokePatternId, UIA_IsEnabledPropertyId,
    UIA_IsPasswordPropertyId, UIA_NamePropertyId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
    UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
use windows::core::BSTR;

use crate::windows_list::{existing, focus, handle, is_front};
use crate::{failed, input};

const MOST: i32 = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub name: String,
    pub role: &'static str,
    pub enabled: bool,
    pub password: bool,
    /// Left, top, width and height on the screen.
    pub area: (i32, i32, i32, i32),
}

/// COM for as long as this lives, on this thread.
struct Com;

impl Com {
    fn start() -> Self {
        // SAFETY: balanced by `drop` on the same thread, because `Com` never leaves it.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: see `start`.
        unsafe { CoUninitialize() };
    }
}

/// The names of the control types, which count up from 50000.
const ROLES: [&str; 41] = [
    "button",
    "calendar",
    "check box",
    "combo box",
    "edit",
    "link",
    "image",
    "list item",
    "list",
    "menu",
    "menu bar",
    "menu item",
    "progress bar",
    "radio button",
    "scroll bar",
    "slider",
    "spinner",
    "status bar",
    "tab",
    "tab item",
    "text",
    "tool bar",
    "tool tip",
    "tree",
    "tree item",
    "custom",
    "group",
    "thumb",
    "data grid",
    "data item",
    "document",
    "split button",
    "window",
    "pane",
    "header",
    "header item",
    "table",
    "title bar",
    "separator",
    "semantic zoom",
    "app bar",
];

fn role(kind: UIA_CONTROLTYPE_ID) -> &'static str {
    let index = usize::try_from(kind.0 - 50_000).ok();
    index
        .and_then(|at| ROLES.get(at))
        .copied()
        .unwrap_or("control")
}

fn walk<T>(
    id: isize,
    mut see: impl FnMut(usize, &IUIAutomationElement, Control) -> Option<Result<T>>,
) -> Result<Option<T>> {
    existing(id)?;
    let gone = failed("The controls of this window cannot be read.");
    // SAFETY: the interfaces are counted by the crate, and COM is on.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(&gone)?;
        let window = automation.ElementFromHandle(handle(id)).map_err(&gone)?;
        let wanted = automation.CreateCacheRequest().map_err(&gone)?;
        for property in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsPasswordPropertyId,
            UIA_BoundingRectanglePropertyId,
        ] {
            wanted.AddProperty(property).map_err(&gone)?;
        }
        let condition = automation.ControlViewCondition().map_err(&gone)?;
        let all = window
            .FindAllBuildCache(TreeScope_Descendants, &condition, &wanted)
            .map_err(&gone)?;
        for index in 0..all.Length().map_err(&gone)?.min(MOST) {
            let Ok(element) = all.GetElement(index) else {
                continue;
            };
            let area = element.CachedBoundingRectangle().unwrap_or_default();
            let control = Control {
                name: element.CachedName().unwrap_or_default().to_string(),
                role: element.CachedControlType().map_or("control", role),
                enabled: element.CachedIsEnabled().is_ok_and(|is| is.as_bool()),
                // What cannot be asked is treated as one.
                password: element.CachedIsPassword().map_or(true, |is| is.as_bool()),
                area: (
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                ),
            };
            if let Some(done) = see(index as usize, &element, control) {
                return done.map(Some);
            }
        }
    }
    Ok(None)
}

pub fn controls(id: isize) -> Result<Vec<Control>> {
    let _com = Com::start();
    let mut found = Vec::new();
    walk::<()>(id, |_, _, control| {
        found.push(control);
        None
    })?;
    Ok(found)
}

/// Does something with a control that was listed before, if it is still the same one.
fn with(
    id: isize,
    index: usize,
    known: &Control,
    act: impl Fn(&IUIAutomationElement) -> Result<()>,
) -> Result<()> {
    let _com = Com::start();
    let done = walk(id, |at, element, control| {
        if at != index {
            return None;
        }
        if (&control.name, control.role, control.password)
            != (&known.name, known.role, known.password)
        {
            return None;
        }
        if !control.enabled {
            return Some(Err(CrafterError::app("This control is switched off now.")));
        }
        Some(act(element))
    })?;
    done.ok_or_else(|| CrafterError::app("The window has changed. Look at its controls again."))
}

pub fn click(id: isize, index: usize, known: &Control) -> Result<()> {
    with(id, index, known, |element| {
        // SAFETY: see `walk`.
        unsafe {
            if let Ok(pattern) =
                element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            {
                return pattern.Invoke().map_err(failed("The click did not work."));
            }
            if let Ok(pattern) =
                element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            {
                return pattern.Toggle().map_err(failed("The click did not work."));
            }
            if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                UIA_SelectionItemPatternId,
            ) {
                return pattern.Select().map_err(failed("The click did not work."));
            }
            // Only the mouse is left.
            focus(id)?;
            let mut point = POINT::default();
            let has_point = element.GetClickablePoint(&mut point);
            let top = GetAncestor(WindowFromPoint(point), GA_ROOT);
            if !has_point.is_ok_and(|has| has.as_bool()) || top != handle(id) {
                return Err(CrafterError::app("Something covers this control."));
            }
            input::click(point.x, point.y)
        }
    })
}

/// Does something with the field where one writes a message, and with what is in it. It is the
/// lowest one of the window. `None` if there is no field now.
pub(crate) fn message_box<T>(
    id: isize,
    act: impl FnOnce(&IUIAutomationElement, String) -> Result<T>,
) -> Result<Option<T>> {
    let window = existing(id)?;
    let _com = Com::start();
    let gone = failed("The controls of this window cannot be read.");
    // SAFETY: see `walk`.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(&gone)?;
        let element = automation.ElementFromHandle(handle(id)).map_err(&gone)?;
        let edit = VARIANT::from(UIA_EditControlTypeId.0);
        let is_edit = automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &edit)
            .map_err(&gone)?;
        let all = element
            .FindAll(TreeScope_Descendants, &is_edit)
            .map_err(&gone)?;
        let mut lowest: Option<(i32, IUIAutomationElement, String)> = None;
        for index in 0..all.Length().map_err(&gone)? {
            let Ok(field) = all.GetElement(index) else {
                continue;
            };
            let value = field.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId);
            let Ok(value) = value else { continue };
            let can_write = value.CurrentIsReadOnly().is_ok_and(|is| !is.as_bool())
                && field.CurrentIsEnabled().is_ok_and(|is| is.as_bool())
                && field.CurrentIsPassword().is_ok_and(|is| !is.as_bool());
            let bottom = field
                .CurrentBoundingRectangle()
                .map_or(0, |area| area.bottom);
            if can_write && lowest.as_ref().is_none_or(|(other, ..)| *other < bottom) {
                let text = value.CurrentValue().unwrap_or_default().to_string();
                lowest = Some((bottom, field, text));
            }
        }
        tracing::debug!(app = window.app, found = lowest.is_some(), "message box");
        lowest.map(|(_, field, text)| act(&field, text)).transpose()
    }
}

/// Replaces what is in a field.
pub fn type_text(id: isize, index: usize, known: &Control, text: &str) -> Result<()> {
    with(id, index, known, |element| {
        // SAFETY: see `walk`.
        unsafe {
            // Asked once more, at the last moment.
            if element.CurrentIsPassword().map_or(true, |is| is.as_bool()) {
                return Err(CrafterError::app("Passwords are typed by the user."));
            }
            if let Ok(pattern) =
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                && pattern.CurrentIsReadOnly().is_ok_and(|is| !is.as_bool())
                && pattern.SetValue(&BSTR::from(text)).is_ok()
            {
                return Ok(());
            }
            focus(id)?;
            element
                .SetFocus()
                .map_err(failed("Nothing can be typed here."))?;
            is_front(id)?;
        }
        input::text(text)
    })
}
