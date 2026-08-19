//! Thin, safe-ish wrappers over the Win32 calls AstraShell needs.
//!
//! Window handles cross thread boundaries as `isize` so the rest of the shell
//! never touches raw pointers.

pub mod appbar;
pub mod audio;
pub mod desktop_icons;
pub mod icons;

use std::ffi::c_void;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    IsZoomed, SW_HIDE, SW_RESTORE, SW_SHOWNA, SW_SHOWMAXIMIZED, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

/// Screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn inset(self, amount: i32) -> Self {
        Self {
            x: self.x + amount,
            y: self.y + amount,
            width: (self.width - amount * 2).max(1),
            height: (self.height - amount * 2).max(1),
        }
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top }
    }
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub handle: isize,
    pub title: String,
    pub process: String,
    pub minimized: bool,
    /// True for AstraShell's own surfaces, which must never be managed.
    pub own: bool,
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut c_void)
}

/// Every top-level window that is a candidate for management.
pub fn enumerate_windows() -> Vec<WindowInfo> {
    let mut handles: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    handles.into_iter().filter_map(describe_window).collect()
}

unsafe extern "system" fn collect(window: HWND, lparam: LPARAM) -> windows::Win32::Foundation::BOOL {
    let handles = &mut *(lparam.0 as *mut Vec<isize>);
    handles.push(window.0 as isize);
    TRUE
}

/// Filters out invisible, cloaked and tool windows the way a tiling WM must.
fn describe_window(handle: isize) -> Option<WindowInfo> {
    let window = hwnd(handle);
    unsafe {
        if !IsWindowVisible(window).as_bool() {
            return None;
        }
        if GetWindowTextLengthW(window) == 0 {
            return None;
        }

        let ex_style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        if ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return None;
        }
        if is_shell_window(handle) {
            return None;
        }
        if is_cloaked(window) {
            return None;
        }

        let mut buffer = [0u16; 512];
        let len = GetWindowTextW(window, &mut buffer) as usize;
        let title = String::from_utf16_lossy(&buffer[..len]);

        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));

        Some(WindowInfo {
            handle,
            title,
            process: process_name_of_pid(pid).unwrap_or_default(),
            minimized: IsIconic(window).as_bool(),
            own: pid == GetCurrentProcessId(),
        })
    }
}

/// UWP windows stay "visible" while suspended; DWM reports them as cloaked.
fn is_cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let size = std::mem::size_of::<u32>() as u32;
    unsafe {
        DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, size)
            .is_ok()
            && cloaked != 0
    }
}

/// Executable file name for a process id, e.g. `firefox.exe`.
pub fn process_name_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;

        let mut buffer = [0u16; MAX_PATH as usize];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;

        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        Some(path.rsplit('\\').next().unwrap_or(&path).to_owned())
    }
}

pub fn move_window(handle: isize, rect: Rect) {
    unsafe {
        let window = hwnd(handle);
        // A minimized or maximized window ignores SetWindowPos geometry, so it
        // has to be returned to the restored state before it can be tiled.
        if IsIconic(window).as_bool() || IsZoomed(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetWindowPos(
            window,
            HWND_NOTOPMOST,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

pub fn focus_window(handle: isize) {
    unsafe {
        let window = hwnd(handle);
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

pub fn foreground_window() -> Option<isize> {
    let window = unsafe { GetForegroundWindow() };
    (!window.0.is_null()).then(|| window.0 as isize)
}

pub fn is_maximized(handle: isize) -> bool {
    unsafe { IsZoomed(hwnd(handle)).as_bool() }
}

pub fn maximize_window(handle: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(handle), SW_SHOWMAXIMIZED);
    }
}

/// Workspace switching hides windows rather than moving them off-screen, which
/// keeps them out of the alt-tab list too.
pub fn set_window_hidden(handle: isize, hidden: bool) {
    unsafe {
        let _ = ShowWindow(hwnd(handle), if hidden { SW_HIDE } else { SW_SHOWNA });
    }
}

/// Usable area of the monitor a window sits on, excluding the taskbar.
pub fn work_area(handle: isize) -> Rect {
    unsafe {
        let monitor: HMONITOR = MonitorFromWindow(hwnd(handle), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork.into()
        } else {
            Rect { x: 0, y: 0, width: 1920, height: 1080 }
        }
    }
}

pub fn primary_work_area() -> Rect {
    work_area(foreground_window().unwrap_or(0))
}

/// Per-window alpha, used to dim unfocused windows.
pub fn set_window_opacity(handle: isize, opacity: f32) {
    unsafe {
        let window = hwnd(handle);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
        let _ = SetLayeredWindowAttributes(window, windows::Win32::Foundation::COLORREF(0), alpha, LWA_ALPHA);
    }
}

/// `DWMWA_WINDOW_CORNER_PREFERENCE`: 0 default, 1 none, 2 round, 3 round-small.
pub fn set_rounded_corners(handle: isize, rounded: bool) {
    let value: u32 = if rounded { 2 } else { 1 };
    set_dwm_attribute(handle, DWMWA_WINDOW_CORNER_PREFERENCE, value);
}

/// `DWMWA_SYSTEMBACKDROP_TYPE`: 1 none, 2 mica, 3 acrylic, 4 tabbed.
/// Requires Windows 11 22H2 or newer; older builds simply ignore it.
pub fn set_backdrop_blur(handle: isize, blur: bool) {
    let value: u32 = if blur { 3 } else { 1 };
    set_dwm_attribute(handle, DWMWA_SYSTEMBACKDROP_TYPE, value);
}

fn set_dwm_attribute(handle: isize, attribute: DWMWINDOWATTRIBUTE, value: u32) {
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd(handle),
            attribute,
            &value as *const _ as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Launch a file, shortcut, URL or command through the shell.
pub fn shell_execute(target: &str) -> bool {
    let verb = HSTRING::from("open");
    let file = HSTRING::from(target);
    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            &verb,
            &file,
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a pseudo-HINSTANCE; values above 32 mean success.
    result.0 as isize > 32
}


// --- Clipboard -------------------------------------------------------------

use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::Foundation::HANDLE;

const CF_UNICODETEXT: u32 = 13;

/// Cheap change detector: the sequence number bumps on every clipboard write.
pub fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(HWND::default()).ok()?;
        let text = read_clipboard_text();
        let _ = CloseClipboard();
        text
    }
}

unsafe fn read_clipboard_text() -> Option<String> {
    let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
    let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(handle.0)) as *const u16;
    if ptr.is_null() {
        return None;
    }

    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
    let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(handle.0));
    Some(text)
}

pub fn set_clipboard_text(text: &str) -> bool {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);

    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let result = write_clipboard_text(&utf16);
        let _ = CloseClipboard();
        result
    }
}

unsafe fn write_clipboard_text(utf16: &[u16]) -> bool {
    let bytes = std::mem::size_of_val(utf16);
    let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, bytes) else { return false };

    let ptr = GlobalLock(global) as *mut u16;
    if ptr.is_null() {
        return false;
    }
    std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
    let _ = GlobalUnlock(global);

    let _ = EmptyClipboard();
    // Ownership of the memory transfers to the clipboard on success.
    SetClipboardData(CF_UNICODETEXT, HANDLE(global.0)).is_ok()
}

// --- Time ------------------------------------------------------------------

use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Debug, Clone, Copy)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    /// 0 = Sunday.
    pub weekday: u16,
}

/// Wall-clock time in the user's timezone, without pulling in a date library.
pub fn local_time() -> LocalTime {
    let t = unsafe { GetLocalTime() };
    LocalTime {
        year: t.wYear,
        month: t.wMonth,
        day: t.wDay,
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
        weekday: t.wDayOfWeek,
    }
}

// --- Own windows -----------------------------------------------------------

use windows::Win32::System::Threading::GetCurrentProcessId;

/// Top-level windows belonging to this process, as (handle, title).
///
/// egui does not expose a native handle per viewport, so shell surfaces are
/// located by walking our own windows and matching on title.
pub fn own_windows() -> Vec<(isize, String)> {
    let mut handles: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }

    let own_pid = unsafe { GetCurrentProcessId() };
    handles
        .into_iter()
        .filter_map(|handle| {
            let window = hwnd(handle);
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            if pid != own_pid {
                return None;
            }
            let mut buffer = [0u16; 256];
            let len = unsafe { GetWindowTextW(window, &mut buffer) } as usize;
            Some((handle, String::from_utf16_lossy(&buffer[..len])))
        })
        .collect()
}

// --- Monitors --------------------------------------------------------------

/// One display, identified by its handle so it survives resolution changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitor {
    pub handle: isize,
    /// Full bounds, used for fullscreen detection.
    pub bounds: Rect,
    /// Usable area, excluding the taskbar.
    pub work_area: Rect,
    pub primary: bool,
}

/// All active displays, primary first, then left to right.
pub fn monitors() -> Vec<Monitor> {
    let mut found: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut found as *mut _ as isize),
        );
    }

    if found.is_empty() {
        // No display information: fall back to a single virtual screen so the
        // tiler still has somewhere to put windows.
        let area = primary_work_area();
        return vec![Monitor { handle: 0, bounds: area, work_area: area, primary: true }];
    }

    found.sort_by_key(|m| (!m.primary, m.bounds.x, m.bounds.y));
    found
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> windows::Win32::Foundation::BOOL {
    let found = &mut *(lparam.0 as *mut Vec<Monitor>);
    if let Some(info) = monitor_info(monitor) {
        found.push(info);
    }
    TRUE
}

fn monitor_info(monitor: HMONITOR) -> Option<Monitor> {
    let mut info =
        MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
    }
    Some(Monitor {
        handle: monitor.0 as isize,
        bounds: info.rcMonitor.into(),
        work_area: info.rcWork.into(),
        // MONITORINFOF_PRIMARY
        primary: info.dwFlags & 1 != 0,
    })
}

/// Handle of the display a window mostly sits on.
pub fn monitor_of_window(handle: isize) -> isize {
    unsafe { MonitorFromWindow(hwnd(handle), MONITOR_DEFAULTTONEAREST).0 as isize }
}

/// True when the window covers its whole display, i.e. borderless or exclusive
/// fullscreen. Shell surfaces must get out of the way of these.
pub fn is_fullscreen(handle: isize) -> bool {
    // The desktop and the taskbar cover the screen by definition; calling them
    // fullscreen would hide the bar and raise the wallpaper over every window.
    if is_shell_window(handle) {
        return false;
    }
    let Some(rect) = window_rect(handle) else { return false };
    let monitor = unsafe { MonitorFromWindow(hwnd(handle), MONITOR_DEFAULTTONEAREST) };
    let Some(info) = monitor_info(monitor) else { return false };

    // Allow a pixel of slack: some players size themselves fractionally off.
    let bounds = info.bounds;
    rect.x <= bounds.x + 1
        && rect.y <= bounds.y + 1
        && rect.x + rect.width >= bounds.x + bounds.width - 1
        && rect.y + rect.height >= bounds.y + bounds.height - 1
}

pub fn window_rect(handle: isize) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd(handle), &mut rect).ok()? };
    Some(rect.into())
}

/// Keep a shell surface pinned: it must never take focus or be dragged.
pub fn pin_surface(handle: isize) {
    unsafe {
        let window = hwnd(handle);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(
            window,
            GWL_EXSTYLE,
            style | WS_EX_NOACTIVATE.0 as isize | WS_EX_TOOLWINDOW.0 as isize,
        );
    }
}

/// Push a window to the bottom of the z-order without activating it, so a
/// desktop widget stays behind ordinary windows.
pub fn send_to_bottom(handle: isize) {
    unsafe {
        let _ = SetWindowPos(
            hwnd(handle),
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Raise a window to the top of the z-order without activating it.
pub fn raise_window(handle: isize) {
    unsafe {
        let _ = SetWindowPos(
            hwnd(handle),
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// The display Windows treats as primary.
pub fn primary_monitor() -> Monitor {
    let list = monitors();
    list.iter().find(|m| m.primary).copied().unwrap_or(list[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against the real desktop: enumeration must always yield at least
    /// one usable display whose work area sits inside its bounds.
    #[test]
    fn monitors_are_enumerated_coherently() {
        let list = monitors();
        assert!(!list.is_empty());
        assert_eq!(list.iter().filter(|m| m.primary).count(), 1);

        for monitor in &list {
            assert!(monitor.work_area.width > 0 && monitor.work_area.height > 0);
            assert!(monitor.work_area.x >= monitor.bounds.x);
            assert!(monitor.work_area.y >= monitor.bounds.y);
            assert!(
                monitor.work_area.x + monitor.work_area.width
                    <= monitor.bounds.x + monitor.bounds.width
            );
        }
    }

    /// A zero handle is not a window, so it cannot be fullscreen.
    #[test]
    fn fullscreen_detection_rejects_invalid_handles() {
        assert!(!is_fullscreen(0));
    }
}

// --- Power -----------------------------------------------------------------

use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// `None` on desktops, which report no battery.
pub fn battery() -> Option<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status).ok()? };

    // 255 means "unknown", which is what a machine without a battery reports.
    (status.BatteryLifePercent != 255).then_some(Battery {
        percent: status.BatteryLifePercent,
        charging: status.ACLineStatus == 1,
    })
}

// --- Desktop ---------------------------------------------------------------

use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SPI_SETDESKWALLPAPER,
};

/// Replace the desktop wallpaper. The change is written to the user profile so
/// it survives a sign-out.
pub fn set_wallpaper(path: &str) -> bool {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_ok()
    }
}

/// Windows' own taskbar, so AstraShell's bar can replace it.
pub fn set_taskbar_visible(visible: bool) {
    for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let name = HSTRING::from(class);
        unsafe {
            if let Ok(window) = FindWindowW(&name, None) {
                let _ = ShowWindow(window, if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }
}

pub fn taskbar_visible() -> bool {
    let name = HSTRING::from("Shell_TrayWnd");
    unsafe {
        FindWindowW(&name, None)
            .map(|window| IsWindowVisible(window).as_bool())
            .unwrap_or(true)
    }
}

// --- Synthetic input -------------------------------------------------------

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_V,
};

/// Send Ctrl+V to whatever window has the focus.
///
/// This is what makes a clipboard manager feel like Clibor: pick an entry and it
/// lands in the document you were typing in, rather than only sitting on the
/// clipboard waiting for you to paste it yourself.
pub fn send_paste() -> bool {
    let key = |code: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let sequence = [
        key(VK_CONTROL, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL, true),
    ];
    // SendInput returns how many events reached the input stream; anything
    // less means another process is blocking injection.
    let sent = unsafe { SendInput(&sequence, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != sequence.len() {
        tracing::warn!(sent, expected = sequence.len(), "paste keystrokes were blocked");
        return false;
    }
    true
}

/// Give the keyboard focus back to a window we noted earlier.
pub fn restore_foreground(handle: isize) {
    if handle != 0 {
        focus_window(handle);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;

    /// The paste keystrokes must actually reach the input stream. This types
    /// into whatever has the focus, so it only asserts the injection count.
    #[test]
    fn paste_keystrokes_are_injected() {
        assert!(send_paste(), "SendInput did not accept the full key sequence");
    }
}

// --- Pointer ---------------------------------------------------------------

use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, WindowFromPoint, GA_ROOT};

/// Top-level window under the mouse pointer, for focus-follows-mouse.
pub fn window_under_cursor() -> Option<isize> {
    unsafe {
        let mut point = windows::Win32::Foundation::POINT::default();
        GetCursorPos(&mut point).ok()?;

        let child = WindowFromPoint(point);
        if child.0.is_null() {
            return None;
        }
        // The hit test lands on a control; walk up to the window that owns it.
        let root = GetAncestor(child, GA_ROOT);
        (!root.0.is_null()).then(|| root.0 as isize)
    }
}

// --- Single instance -------------------------------------------------------

use windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows::Win32::System::Threading::CreateMutexW;

/// Handle kept alive for the process lifetime; dropping it frees the name.
pub struct InstanceLock(HANDLE);

/// Claim the single-instance mutex. `None` means AstraShell is already running,
/// which matters because a second copy would put a second bar on every screen.
pub fn claim_single_instance() -> Option<InstanceLock> {
    let name = HSTRING::from(r"Local\AstraShell.SingleInstance");
    unsafe {
        let handle = CreateMutexW(None, true, &name).ok()?;
        if windows::Win32::Foundation::GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(InstanceLock(handle))
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// --- Autostart -------------------------------------------------------------

use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "AstraShell";

fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    let mut key = HKEY::default();
    let path = HSTRING::from(RUN_KEY);
    unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, &path, 0, access, &mut key).ok().ok()?;
    }
    Some(key)
}

/// Whether AstraShell is registered to start with Windows.
pub fn autostart_enabled() -> bool {
    let Some(key) = open_run_key(KEY_READ) else { return false };
    let name = HSTRING::from(RUN_VALUE);

    let mut size = 0u32;
    let present = unsafe {
        RegQueryValueExW(key, &name, None, None, None, Some(&mut size)).is_ok()
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    present
}

/// Add or remove the login entry. The current executable path is used, so a
/// portable copy registers itself rather than a stale location.
pub fn set_autostart(enabled: bool) -> bool {
    let Some(key) = open_run_key(KEY_WRITE) else { return false };
    let name = HSTRING::from(RUN_VALUE);

    let result = unsafe {
        if enabled {
            let Ok(exe) = std::env::current_exe() else {
                let _ = RegCloseKey(key);
                return false;
            };
            let command = HSTRING::from(format!("\"{}\"", exe.display()));
            let bytes = std::slice::from_raw_parts(
                command.as_ptr() as *const u8,
                (command.len() + 1) * 2,
            );
            RegSetValueExW(key, &name, 0, REG_SZ, Some(bytes)).is_ok()
        } else {
            // Removing an entry that is not there is success, not failure.
            RegDeleteValueW(key, &name).is_ok() || !autostart_enabled()
        }
    };

    unsafe {
        let _ = RegCloseKey(key);
    }
    result
}

#[cfg(test)]
mod autostart_tests {
    use super::*;

    /// Round-trips the login entry and leaves the registry as it was found.
    #[test]
    fn autostart_can_be_enabled_and_removed() {
        let original = autostart_enabled();

        assert!(set_autostart(true));
        assert!(autostart_enabled(), "the Run entry was not written");

        assert!(set_autostart(false));
        assert!(!autostart_enabled(), "the Run entry was not removed");

        if original {
            set_autostart(true);
        }
    }
}

// --- Window classes --------------------------------------------------------

use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

/// Win32 class name, used to recognise the shell's own windows.
pub fn window_class(handle: isize) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd(handle), &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// The desktop, the taskbar and their helpers. These cover the whole screen or
/// sit on top of it by design; treating one as an ordinary window makes the
/// tiler fight the shell — raising the desktop hides every other window.
pub fn is_shell_window(handle: isize) -> bool {
    matches!(
        window_class(handle).as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "SysListView32"
            | "DV2ControlHost"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationManager_DesktopShellWindow"
    )
}

#[cfg(test)]
mod shell_window_tests {
    use super::*;

    /// The desktop must be recognised, or clicking the wallpaper looks like a
    /// fullscreen window to the tiler and every other window gets buried.
    #[test]
    fn the_desktop_is_a_shell_window() {
        let name = windows::core::HSTRING::from("Progman");
        let progman = unsafe {
            windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                &name,
                windows::core::PCWSTR::null(),
            )
        }
        .expect("Progman exists on a running desktop");

        let handle = progman.0 as isize;
        println!("Progman class: {:?}", window_class(handle));
        assert!(is_shell_window(handle));
        assert!(!is_shell_window(0));
    }
}

/// Warp the pointer, for `mouse_follows_focus`.
pub fn set_cursor_position(x: i32, y: i32) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
    }
}
