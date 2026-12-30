//! Copies the words out of a picture with the text reader that comes with
//! Windows, so nothing leaves the computer. Follows Smooth
//! (https://github.com/fursonek/smooth, GPL-3.0-only).

use std::time::Duration;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat};
use windows::Media::Ocr::OcrEngine;
use windows::Win32::Foundation::{CloseHandle, E_OUTOFMEMORY, HGLOBAL, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::WinRT::{BSOS_DEFAULT, CreateRandomAccessStreamOverStream};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SHCreateMemStream,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{Error, PWSTR, Result, w};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const MOST: usize = 64 * 1024 * 1024;

/// Turns the picture on the clipboard into the contents of a BMP file.
fn bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let header = word(0)? as usize;
    let depth = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let colors = match word(32)? as usize {
        0 if depth <= 8 => 1 << depth,
        used => used.min(256),
    };
    // A plain header keeps the masks of 16 and 32 bit pictures behind it.
    let masks = if header == 40 && word(16)? == 3 {
        12
    } else {
        0
    };
    let pixels = 14 + header + masks + colors * 4;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&u32::try_from(14 + dib.len()).ok()?.to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&u32::try_from(pixels).ok()?.to_le_bytes());
    file.extend_from_slice(dib);
    Some(file)
}

/// The picture on the clipboard, as after Win+Shift+S.
pub fn clipboard_picture(owner: HWND) -> Option<Vec<u8>> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let picture = GetClipboardData(CF_DIB).ok().and_then(|handle| {
            let block = HGLOBAL(handle.0);
            let size = GlobalSize(block);
            let start = GlobalLock(block) as *const u8;
            if start.is_null() {
                return None;
            }
            let file = (size <= MOST)
                .then(|| std::slice::from_raw_parts(start, size))
                .and_then(bmp);
            let _ = GlobalUnlock(block);
            file
        });
        let _ = CloseClipboard();
        picture
    }
}

/// Whether the window in front belongs to the Windows snipping overlay.
fn snipping_in_front() -> bool {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) else {
            return false;
        };
        let mut name = [0u16; 520];
        let mut length = name.len() as u32;
        let found = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        found.is_ok() && is_snipper(&String::from_utf16_lossy(&name[..length as usize]))
    }
}

fn is_snipper(path: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or(path);
    [
        "SnippingTool.exe",
        "ScreenClippingHost.exe",
        "ScreenSketch.exe",
    ]
    .iter()
    .any(|snipper| file.eq_ignore_ascii_case(snipper))
}

/// Opens the Windows snipping overlay and waits for what is selected in it.
/// `None` if nothing was: the overlay was closed, something else was copied, or
/// a minute passed. Call it from a thread of its own.
pub fn snip() -> Option<Vec<u8>> {
    const STEP: Duration = Duration::from_millis(200);
    let before = unsafe { GetClipboardSequenceNumber() };
    // Time for the search box to leave the screen.
    std::thread::sleep(STEP);
    // Started like any other app, which sets up what Windows needs for it.
    let overlay = crate::apps::action("Snipping overlay", "ms-screenclip:");
    if crate::apps::launch(&overlay).is_err() {
        crate::notices::say("Windows could not open the snipping overlay".to_owned());
        return None;
    }
    let (mut seen, mut gone) = (false, 0);
    for _ in 0..300 {
        std::thread::sleep(STEP);
        if unsafe { GetClipboardSequenceNumber() } != before {
            if let Some(picture) = clipboard_picture(HWND::default()) {
                return Some(picture);
            }
            // Words were copied meanwhile, so no picture is on its way.
            if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_ok() {
                return None;
            }
        }
        if snipping_in_front() {
            (seen, gone) = (true, 0);
        } else if seen {
            gone += 1;
            // The picture arrives shortly after the overlay has closed.
            if gone > 15 {
                return None;
            }
        }
    }
    None
}

/// Asks for a picture file. `None` if none was chosen.
pub fn choose_picture(owner: HWND) -> Result<Option<Vec<u8>>> {
    let path = unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("Choose a picture to copy the words from"))?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Pictures"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff"),
        }])?;
        if dialog.Show(Some(owner)).is_err() {
            return Ok(None);
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        path.map_err(|_| Error::from(windows::Win32::Foundation::E_FAIL))?
    };
    // Huge files are not read.
    match std::fs::metadata(&path) {
        Ok(found) if found.len() <= MOST as u64 => Ok(std::fs::read(&path).ok()),
        _ => Err(Error::from(E_OUTOFMEMORY)),
    }
}

/// Puts the words of a picture on the clipboard and says how that went: of the
/// one given, or else of what is selected in the snipping overlay. The notice
/// must be ready, see [`crate::notices::prepare`].
pub fn copy_words(owner: HWND, picture: Option<Vec<u8>>) {
    let owner = owner.0 as isize;
    std::thread::spawn(move || {
        let Some(picture) = picture.or_else(snip) else {
            return;
        };
        let said = match read(&picture) {
            Ok(text) if text.is_empty() => "No words found in the picture".to_owned(),
            Ok(text) if crate::clipboard::write_text(HWND(owner as *mut _), &text) => {
                "Text copied from the picture".to_owned()
            }
            _ => "Windows could not read the picture".to_owned(),
        };
        crate::notices::say(said);
    });
}

/// The words in a picture, a line for each line. Takes a while.
pub fn read(picture: &[u8]) -> Result<String> {
    let stream: windows::Storage::Streams::IRandomAccessStream = unsafe {
        let memory = SHCreateMemStream(Some(picture)).ok_or(Error::from(E_OUTOFMEMORY))?;
        CreateRandomAccessStreamOverStream(&memory, BSOS_DEFAULT)?
    };
    let image = BitmapDecoder::CreateAsync(&stream)?
        .get()?
        .GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)?
        .get()?;
    let found = OcrEngine::TryCreateFromUserProfileLanguages()?
        .RecognizeAsync(&image)?
        .get()?;
    let lines: Vec<String> = found
        .Lines()?
        .into_iter()
        .filter_map(|line| line.Text().ok())
        .map(|text| text.to_string())
        .collect();
    Ok(lines.join("\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_snipping_overlay_is_waited_for() {
        assert!(is_snipper(r"C:\Apps\SnippingTool\snippingtool.exe"));
        assert!(!is_snipper(r"C:\Windows\explorer.exe"));
    }

    #[test]
    fn a_clipboard_picture_becomes_a_file() {
        let mut dib = vec![0; 40 + 4];
        dib[0] = 40;
        dib[14] = 32;
        let file = bmp(&dib).unwrap();
        assert_eq!(&file[..2], b"BM");
        assert_eq!(file[10], 54);
        assert!(bmp(&[0; 3]).is_none());
    }
}
