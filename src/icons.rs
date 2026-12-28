use crate::{apps::App, dock::Dib, wide};
use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub struct Icon {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

pub fn load(app: &App, size: i32, window: Option<(isize, u32)>) -> Option<Icon> {
    if let Some(path) = app.location()
        && let Some(icon) = shell_image(path, size)
    {
        return Some(icon);
    }
    if let Some((handle, pid)) = window
        && let Some(icon) = window_icon(HWND(handle as *mut _), pid, size)
    {
        return Some(icon);
    }
    if let Some(path) = app.executable().or_else(|| app.location()) {
        if app.location() != Some(path)
            && let Some(icon) = shell_image(path, size)
        {
            return Some(icon);
        }
        let path = wide(path);
        let mut info = SHFILEINFOW::default();
        unsafe {
            if SHGetFileInfoW(
                PCWSTR(path.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            ) != 0
                && !info.hIcon.is_invalid()
            {
                let icon = render_icon(info.hIcon, size);
                let _ = DestroyIcon(info.hIcon);
                if icon.is_some() {
                    return icon;
                }
            }
        }
    }
    None
}

pub fn fallback(size: i32) -> Option<Icon> {
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.ok()?;
    render_icon(icon, size)
}

fn shell_image(path: &str, size: i32) -> Option<Icon> {
    unsafe {
        let text = wide(path);
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(text.as_ptr()), None)
            .ok()
            .or_else(|| {
                crate::apps::with_shell_id(path, |id| SHCreateItemFromIDList(id).ok()).flatten()
            })?;
        let bmp = item
            .GetImage(
                SIZE { cx: size, cy: size },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let icon = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        icon
    }
}

fn window_icon(window: HWND, pid: u32, size: i32) -> Option<Icon> {
    unsafe {
        let mut actual = 0;
        GetWindowThreadProcessId(window, Some(&mut actual));
        if actual != pid {
            return None;
        }
        for slot in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut value = 0usize;
            SendMessageTimeoutW(
                window,
                WM_GETICON,
                WPARAM(slot as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                50,
                Some(&mut value),
            );
            if value != 0
                && let Ok(icon) = CopyIcon(HICON(value as *mut _))
            {
                let bitmap = render_icon(icon, size);
                let _ = DestroyIcon(icon);
                if bitmap.is_some() {
                    return bitmap;
                }
            }
        }
        let value = GetClassLongPtrW(window, GCLP_HICON);
        if value == 0 {
            return None;
        }
        let icon = CopyIcon(HICON(value as *mut _)).ok()?;
        let bitmap = render_icon(icon, size);
        let _ = DestroyIcon(icon);
        bitmap
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Icon> {
    unsafe {
        let mut object = BITMAP::default();
        if GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut object as *mut BITMAP).cast()),
        ) == 0
            || !(1..=512).contains(&object.bmWidth)
            || !(1..=512).contains(&object.bmHeight)
        {
            return None;
        }
        let (width, height) = (object.bmWidth as usize, object.bmHeight as usize);
        let mut pixels = vec![0u32; width * height];
        let mut info = crate::glass::bitmap_info(width as i32, height as i32);
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if rows != height as i32 || pixels.iter().all(|pixel| pixel >> 24 == 0) {
            return None;
        }
        let straight_alpha = pixels.iter().any(|pixel| {
            let alpha = pixel >> 24;
            alpha != 0
                && [0, 8, 16]
                    .into_iter()
                    .any(|shift| (pixel >> shift) & 255 > alpha)
        });
        for pixel in &mut pixels {
            let alpha = *pixel >> 24;
            if alpha == 0 {
                *pixel = 0;
            } else if straight_alpha {
                *pixel = crate::dock::over(0, crate::glass::rgb(*pixel), alpha);
            }
        }
        Some(Icon {
            width,
            height,
            pixels,
        })
    }
}

fn render_icon(icon: HICON, size: i32) -> Option<Icon> {
    let mut dark = Dib::new(size, size).ok()?;
    let mut light = Dib::new(size, size).ok()?;
    dark.pixels().fill(0);
    light.pixels().fill(0x00ffffff);
    // Two draws recover alpha even for classic icons with a separate mask.
    unsafe {
        for dib in [&dark, &light] {
            DrawIconEx(dib.dc, 0, 0, icon, size, size, 0, None, DI_NORMAL).ok()?;
        }
        let _ = GdiFlush();
    }
    let pixels = dark
        .pixels()
        .iter()
        .zip(light.pixels().iter())
        .map(|(&black, &white)| {
            let alpha = 255 - (white & 255).saturating_sub(black & 255);
            (black & 0x00ffffff) | (alpha << 24)
        })
        .collect();
    Some(Icon {
        width: size as usize,
        height: size as usize,
        pixels,
    })
}
