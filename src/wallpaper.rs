use crate::{apps, wide};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, *};
use windows::core::{BOOL, Error, PCWSTR, Result, w};

pub fn choose(owner: HWND, position: DESKTOP_WALLPAPER_POSITION) -> Result<bool> {
    // The modal picker and shell wallpaper interface run on the window's STA.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("Choose a photo for the primary display"))?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Wallpaper images"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff"),
        }])?;
        if let Err(error) = dialog.Show(Some(owner)) {
            return if error.code() == ERROR_CANCELLED.to_hresult() {
                Ok(false)
            } else {
                Err(error)
            };
        }
        let item = dialog.GetResult()?;
        let photo = apps::shell_string(item.GetDisplayName(SIGDN_FILESYSPATH)?);
        apply(&photo, position)?;
        Ok(true)
    }
}

pub fn supports_photo(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| {
            ["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff"]
                .iter()
                .any(|format| extension.eq_ignore_ascii_case(format))
        })
}

pub fn apply(photo: &str, position: DESKTOP_WALLPAPER_POSITION) -> Result<()> {
    apply_on_monitor(photo, position, Some(RECT::default()))
}

/// Applies `photo` to all active monitors via `IDesktopWallpaper::SetWallpaper(NULL, photo)`.
pub fn apply_all(photo: &str, position: DESKTOP_WALLPAPER_POSITION) -> Result<()> {
    apply_on_monitor(photo, position, None)
}

/// Applies `photo` to all monitors (`target == None`), the primary display
/// (`target == Some(RECT { left: 0, top: 0, right: 0, bottom: 0 })`), or the
/// specific monitor whose rect matches `target`.
pub fn apply_on_monitor(
    photo: &str,
    position: DESKTOP_WALLPAPER_POSITION,
    target: Option<RECT>,
) -> Result<()> {
    unsafe {
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let previous = desktop.GetPosition()?;
        desktop.SetPosition(position)?;
        let wide_photo = wide(photo);
        let Some(target_rect) = target else {
            return desktop
                .SetWallpaper(PCWSTR::null(), PCWSTR(wide_photo.as_ptr()))
                .inspect_err(|_| {
                    let _ = desktop.SetPosition(previous);
                });
        };
        let match_primary =
            target_rect.right <= target_rect.left || target_rect.bottom <= target_rect.top;
        let count = desktop.GetMonitorDevicePathCount()?;
        for index in 0..count {
            let id = apps::shell_string(desktop.GetMonitorDevicePathAt(index)?);
            let id = wide(&id);
            let monitor = PCWSTR(id.as_ptr());
            let rect = desktop.GetMonitorRECT(monitor)?;
            let matched = if match_primary {
                rect.left == 0 && rect.top == 0 && rect.right > 0 && rect.bottom > 0
            } else {
                rect == target_rect
            };
            if !matched {
                continue;
            }
            return desktop
                .SetWallpaper(monitor, PCWSTR(wide_photo.as_ptr()))
                .inspect_err(|_| {
                    let _ = desktop.SetPosition(previous);
                });
        }
        let _ = desktop.SetPosition(previous);
        Err(Error::new(
            windows::core::HRESULT(0x80004005u32 as i32),
            "The target display could not be found.",
        ))
    }
}

/// Returns the `(width, height)` of the user's largest connected monitor,
/// defaulting to `(1920, 1080)` if monitor enumeration yields none.
pub fn largest_monitor_size() -> (u32, u32) {
    unsafe extern "system" fn collect(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> BOOL {
        if let (Some(rect), Some(best)) = (unsafe { rect.as_ref() }, unsafe {
            (data.0 as *mut (u32, u32)).as_mut()
        }) {
            let w = (rect.right - rect.left).max(0) as u32;
            let h = (rect.bottom - rect.top).max(0) as u32;
            if u64::from(w) * u64::from(h) > u64::from(best.0) * u64::from(best.1) {
                *best = (w, h);
            }
        }
        BOOL(1)
    }

    let mut best = (0u32, 0u32);
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&mut best as *mut (u32, u32)) as isize),
        );
    }
    if best.0 >= 640 && best.1 >= 480 {
        best
    } else {
        (1920, 1080)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_photo_accepts_known_image_extensions_case_insensitively() {
        for valid in [
            r"C:\Users\Me\Pictures\photo.jpg",
            r"C:\Users\Me\My Pictures\sunset view.JPEG",
            r"C:\Wallpapers\glass.Png",
            r"C:\Wallpapers\retro.BMP",
            r"C:\Wallpapers\anim.gif",
            r"C:\Wallpapers\scan.tif",
            r"C:\Wallpapers\scan.backup.TIFF",
        ] {
            assert!(supports_photo(valid), "expected supported: {valid}");
        }
    }

    #[test]
    fn supports_photo_rejects_non_image_and_extensionless_paths() {
        for invalid in [
            "",
            r"C:\Users\Me\Pictures\wallpaper",
            r"C:\Users\Me\Pictures\",
            r"C:\Users\Me\Videos\loop.mp4",
            r"C:\Users\Me\Pictures\vector.svg",
            r"C:\Users\Me\Pictures\modern.webp",
            r"C:\Windows\notepad.exe",
        ] {
            assert!(!supports_photo(invalid), "expected unsupported: {invalid}");
        }
    }
}
