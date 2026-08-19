//! Shell icon extraction, for showing real application icons in the launcher.
//!
//! `SHGetFileInfoW` resolves the icon a file would show in Explorer — including
//! the target's icon for a `.lnk` — and the HICON is then blitted into a 32-bit
//! DIB so it can be handed to egui as RGBA.

use windows::core::HSTRING;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Decoded icon, ready for `egui::ColorImage`.
#[derive(Debug, Clone)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Icon for a file, shortcut or executable. `None` when the shell has none.
pub fn for_path(path: &str) -> Option<Icon> {
    let mut info = SHFILEINFOW::default();
    let handle = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(path),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if handle == 0 || info.hIcon.is_invalid() {
        return None;
    }

    let icon = to_rgba(info.hIcon);
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    icon
}

fn to_rgba(handle: HICON) -> Option<Icon> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(handle, &mut info).ok()?;

        // Both bitmaps belong to us now and must be freed on every path.
        let result = read_color_bitmap(info.hbmColor);
        let _ = DeleteObject(info.hbmColor);
        let _ = DeleteObject(info.hbmMask);
        result
    }
}

unsafe fn read_color_bitmap(bitmap: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<Icon> {
    let mut description = BITMAP::default();
    let written = GetObjectW(
        bitmap,
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut description as *mut _ as *mut _),
    );
    if written == 0 || description.bmWidth <= 0 || description.bmHeight <= 0 {
        return None;
    }

    let (width, height) = (description.bmWidth as u32, description.bmHeight as u32);
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height requests a top-down image, so no row flipping.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let dc: HDC = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return None;
    }

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let rows = GetDIBits(
        dc,
        bitmap,
        0,
        height,
        Some(pixels.as_mut_ptr() as *mut _),
        &mut header,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(dc);

    if rows == 0 {
        return None;
    }

    // GDI gives BGRA; egui wants RGBA.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }

    // Icons without an alpha channel come back fully transparent; treat an
    // all-zero alpha plane as opaque rather than drawing nothing.
    if pixels.chunks_exact(4).all(|pixel| pixel[3] == 0) {
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }

    Some(Icon { width, height, rgba: pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against the real shell: a Start Menu shortcut must yield an icon.
    #[test]
    fn extracts_an_icon_for_a_shortcut() {
        unsafe {
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }

        let root = std::env::var("ProgramData").unwrap()
            + r"\Microsoft\Windows\Start Menu\Programs";
        let shortcut = find_shortcut(std::path::Path::new(&root)).expect("a .lnk somewhere");
        println!("shortcut: {shortcut}");

        let icon = for_path(&shortcut);
        println!("icon: {:?}", icon.as_ref().map(|i| (i.width, i.height, i.rgba.len())));
        let icon = icon.expect("shell icon");
        assert!(icon.width > 0 && icon.rgba.len() == (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.iter().any(|byte| *byte != 0), "icon is entirely blank");
    }

    fn find_shortcut(dir: &std::path::Path) -> Option<String> {
        let mut queue = vec![dir.to_path_buf()];
        while let Some(dir) = queue.pop() {
            for item in std::fs::read_dir(&dir).ok()?.flatten() {
                let path = item.path();
                if path.is_dir() {
                    queue.push(path);
                } else if path.extension().is_some_and(|e| e == "lnk") {
                    return Some(path.display().to_string());
                }
            }
        }
        None
    }
}
