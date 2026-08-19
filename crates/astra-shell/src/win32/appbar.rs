//! Registers the status bar as a Windows AppBar.
//!
//! Reserving space by hand is not enough: a window that maximizes goes to the
//! monitor's *work area*, and only the shell knows what that is. Registering as
//! an AppBar makes Windows shrink the work area itself, so maximizing stops
//! below the bar, `GetMonitorInfo` reports the reduced area, and every other
//! application respects it too.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    APPBARDATA,
};

use super::Rect;

/// Which screen edge the bar occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

impl Edge {
    fn value(self) -> u32 {
        match self {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
        }
    }
}

fn data(handle: HWND, edge: Edge, rect: Rect) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: handle,
        uCallbackMessage: 0,
        uEdge: edge.value(),
        rc: RECT {
            left: rect.x,
            top: rect.y,
            right: rect.x + rect.width,
            bottom: rect.y + rect.height,
        },
        lParam: windows::Win32::Foundation::LPARAM(0),
    }
}

/// Claim the strip. Returns false if the shell refused the registration, in
/// which case the caller should fall back to reserving space itself.
pub fn register(handle: isize, edge: Edge, rect: Rect) -> bool {
    let window = HWND(handle as *mut c_void);
    let mut appbar = data(window, edge, rect);

    unsafe {
        if SHAppBarMessage(ABM_NEW, &mut appbar) == 0 {
            return false;
        }
        // The shell may move the strip, for example around the taskbar, so ask
        // where it will actually go before committing to it.
        SHAppBarMessage(ABM_QUERYPOS, &mut appbar);
        SHAppBarMessage(ABM_SETPOS, &mut appbar);
    }
    true
}

/// Update the strip after a resolution or bar-height change.
pub fn set_position(handle: isize, edge: Edge, rect: Rect) {
    let window = HWND(handle as *mut c_void);
    let mut appbar = data(window, edge, rect);
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut appbar);
        SHAppBarMessage(ABM_SETPOS, &mut appbar);
    }
}

/// Give the space back. Leaving a registration behind would shrink the desktop
/// until the next sign-in.
pub fn unregister(handle: isize) {
    let window = HWND(handle as *mut c_void);
    let mut appbar = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: window,
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_REMOVE, &mut appbar);
    }
}
