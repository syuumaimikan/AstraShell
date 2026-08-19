//! Desktop icon layout: read, restore and tidy the icons on the wallpaper.
//!
//! The desktop is a `SysListView32` owned by Explorer. Its `LVM_*` messages
//! take pointers, and a pointer from our address space means nothing in
//! Explorer's, so buffers are allocated inside Explorer with `VirtualAllocEx`
//! and copied back with `ReadProcessMemory`. This is the standard technique for
//! desktop-icon tools; it only reads and writes icon coordinates.

use std::ffi::c_void;

use windows::core::PCWSTR;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowThreadProcessId, SendMessageW,
};

// LVM_* constants; the windows crate does not expose all of them.
const LVM_FIRST: u32 = 0x1000;
const LVM_GETITEMCOUNT: u32 = LVM_FIRST + 4;
const LVM_GETITEMPOSITION: u32 = LVM_FIRST + 16;
const LVM_SETITEMPOSITION: u32 = LVM_FIRST + 15;
const LVM_GETITEMTEXTW: u32 = LVM_FIRST + 115;

/// One desktop icon and where it sits, in desktop pixels.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DesktopIcon {
    pub name: String,
    pub x: i32,
    pub y: i32,
}

/// Handle of the desktop's list view, or `None` if the shell is not running
/// the classic desktop (for example while Explorer is restarting).
fn desktop_list_view() -> Option<HWND> {
    unsafe {
        // Progman -> SHELLDLL_DefView -> SysListView32, unless a wallpaper tool
        // has reparented the view under a WorkerW window.
        let progman = FindWindowW(&windows::core::HSTRING::from("Progman"), PCWSTR::null()).ok()?;
        if let Ok(view) = FindWindowExW(
            progman,
            HWND::default(),
            &windows::core::HSTRING::from("SHELLDLL_DefView"),
            PCWSTR::null(),
        ) {
            if let Ok(list) = FindWindowExW(
                view,
                HWND::default(),
                &windows::core::HSTRING::from("SysListView32"),
                PCWSTR::null(),
            ) {
                return Some(list);
            }
        }

        let mut worker = HWND::default();
        loop {
            worker = FindWindowExW(None, worker, &windows::core::HSTRING::from("WorkerW"), None)
                .ok()?;
            if let Ok(view) = FindWindowExW(
                worker,
                HWND::default(),
                &windows::core::HSTRING::from("SHELLDLL_DefView"),
                PCWSTR::null(),
            ) {
                return FindWindowExW(
                    view,
                    HWND::default(),
                    &windows::core::HSTRING::from("SysListView32"),
                    PCWSTR::null(),
                )
                .ok();
            }
        }
    }
}

/// Scoped buffer inside Explorer's address space.
struct RemoteBuffer {
    process: HANDLE,
    address: *mut c_void,
}

impl RemoteBuffer {
    fn new(window: HWND, size: usize) -> Option<Self> {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let process = OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                false,
                pid,
            )
            .ok()?;

            let address =
                VirtualAllocEx(process, None, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if address.is_null() {
                let _ = CloseHandle(process);
                return None;
            }
            Some(Self { process, address })
        }
    }

    fn read<T: Copy + Default>(&self, offset: usize) -> Option<T> {
        let mut value = T::default();
        let mut read = 0usize;
        unsafe {
            windows::Win32::System::Diagnostics::Debug::ReadProcessMemory(
                self.process,
                self.address.add(offset),
                &mut value as *mut T as *mut c_void,
                std::mem::size_of::<T>(),
                Some(&mut read),
            )
            .ok()?;
        }
        (read == std::mem::size_of::<T>()).then_some(value)
    }

    fn write_bytes(&self, offset: usize, bytes: &[u8]) -> bool {
        let mut written = 0usize;
        unsafe {
            windows::Win32::System::Diagnostics::Debug::WriteProcessMemory(
                self.process,
                self.address.add(offset),
                bytes.as_ptr() as *const c_void,
                bytes.len(),
                Some(&mut written),
            )
            .is_ok()
                && written == bytes.len()
        }
    }
}

impl Drop for RemoteBuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFreeEx(self.process, self.address, 0, MEM_RELEASE);
            let _ = CloseHandle(self.process);
        }
    }
}

/// Every desktop icon with its current position.
pub fn icons() -> Vec<DesktopIcon> {
    let Some(list) = desktop_list_view() else { return Vec::new() };
    let count = unsafe { SendMessageW(list, LVM_GETITEMCOUNT, WPARAM(0), LPARAM(0)) }.0 as i32;
    if count <= 0 {
        return Vec::new();
    }

    // One buffer serves both the POINT and the LVITEMW plus its text.
    const TEXT_OFFSET: usize = 256;
    const BUFFER: usize = TEXT_OFFSET + 520;
    let Some(remote) = RemoteBuffer::new(list, BUFFER) else { return Vec::new() };

    (0..count)
        .filter_map(|index| {
            let position = read_position(list, &remote, index)?;
            Some(DesktopIcon {
                name: read_text(list, &remote, index, TEXT_OFFSET).unwrap_or_default(),
                x: position.x,
                y: position.y,
            })
        })
        .collect()
}

fn read_position(list: HWND, remote: &RemoteBuffer, index: i32) -> Option<POINT> {
    let ok = unsafe {
        SendMessageW(
            list,
            LVM_GETITEMPOSITION,
            WPARAM(index as usize),
            LPARAM(remote.address as isize),
        )
    };
    (ok.0 != 0).then(|| remote.read::<POINT>(0))?
}

/// `LVM_GETITEMTEXTW` needs an `LVITEMW` in the target process whose `pszText`
/// points at another buffer in that same process.
fn read_text(list: HWND, remote: &RemoteBuffer, index: i32, text_offset: usize) -> Option<String> {
    const MAX_CHARS: usize = 260;

    // Lay out LVITEMW by hand: only mask, iSubItem, pszText and cchTextMax
    // matter here, and the struct layout is stable.
    let text_address = unsafe { remote.address.add(text_offset) } as usize;
    let mut item = [0u8; 88];
    item[0..4].copy_from_slice(&0x0001u32.to_le_bytes()); // LVIF_TEXT
    item[8..12].copy_from_slice(&0i32.to_le_bytes()); // iSubItem
    item[24..32].copy_from_slice(&(text_address as u64).to_le_bytes()); // pszText
    item[32..36].copy_from_slice(&(MAX_CHARS as i32).to_le_bytes()); // cchTextMax

    if !remote.write_bytes(0, &item) {
        return None;
    }

    let length = unsafe {
        SendMessageW(
            list,
            LVM_GETITEMTEXTW,
            WPARAM(index as usize),
            LPARAM(remote.address as isize),
        )
    }
    .0;
    if length <= 0 {
        return None;
    }

    let mut utf16 = vec![0u16; length as usize];
    let mut read = 0usize;
    unsafe {
        windows::Win32::System::Diagnostics::Debug::ReadProcessMemory(
            remote.process,
            remote.address.add(text_offset),
            utf16.as_mut_ptr() as *mut c_void,
            utf16.len() * 2,
            Some(&mut read),
        )
        .ok()?;
    }
    Some(String::from_utf16_lossy(&utf16))
}

/// Move icons back to remembered positions, matching them up by name.
pub fn restore(saved: &[DesktopIcon]) -> usize {
    let current = icons();
    let Some(list) = desktop_list_view() else { return 0 };

    let mut moved = 0;
    for (index, icon) in current.iter().enumerate() {
        let Some(target) = saved.iter().find(|entry| entry.name == icon.name) else { continue };
        if target.x == icon.x && target.y == icon.y {
            continue;
        }
        set_position(list, index as i32, target.x, target.y);
        moved += 1;
    }
    moved
}

/// Pack every icon into a column-major grid, like Explorer's "align to grid"
/// but starting from the top-left with no gaps.
pub fn arrange_grid(cell_width: i32, cell_height: i32, rows: i32) -> usize {
    let current = icons();
    let Some(list) = desktop_list_view() else { return 0 };
    let rows = rows.max(1);

    for (index, _) in current.iter().enumerate() {
        let slot = index as i32;
        let x = (slot / rows) * cell_width;
        let y = (slot % rows) * cell_height;
        set_position(list, slot, x, y);
    }
    current.len()
}

fn set_position(list: HWND, index: i32, x: i32, y: i32) {
    // LVM_SETITEMPOSITION packs the coordinates into lParam, so no remote
    // buffer is needed for the write path.
    let packed = ((y as u32 as isize) << 16) | (x as u32 as isize & 0xffff);
    unsafe {
        SendMessageW(list, LVM_SETITEMPOSITION, WPARAM(index as usize), LPARAM(packed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against the live desktop: reading must find the list view and
    /// return named icons. Nothing is moved.
    #[test]
    fn reads_desktop_icons() {
        let found = icons();
        println!("desktop icons: {}", found.len());
        for icon in found.iter().take(5) {
            println!("  {:?} at {},{}", icon.name, icon.x, icon.y);
        }
        assert!(!found.is_empty(), "the desktop list view returned no icons");
        assert!(found.iter().any(|icon| !icon.name.is_empty()), "no icon names were read");
    }

    /// Restoring the layout that is already on screen must move nothing.
    #[test]
    fn restoring_the_current_layout_is_a_no_op() {
        let current = icons();
        assert_eq!(restore(&current), 0);
    }
}
