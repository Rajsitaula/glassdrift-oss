use crate::{
    apps::{Apartment, App},
    wide,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, Interface, PCWSTR};

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let value = crate::apps::shell_string(path);
        (!value.is_empty()).then(|| PathBuf::from(value))
    }
}

pub fn documents() -> Option<App> {
    let path = known_folder(&FOLDERID_Documents)?;
    let mut item = App::parse_path(&path.to_string_lossy())?;
    item.name = "Documents".into();
    Some(item)
}

pub fn recent_documents() -> Vec<App> {
    let Ok(_apartment) = Apartment::enter() else {
        return Vec::new();
    };
    let Some(folder) = known_folder(&FOLDERID_Recent) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut links: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let modified = entry.metadata().ok()?.modified().ok()?;
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                .then_some((modified, path))
        })
        .collect();
    links.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    filter_recent_paths(
        links
            .into_iter()
            .take(100)
            .filter_map(|(_, path)| read_shortcut(&path).map(|(target, _)| target)),
        Path::is_file,
    )
}

fn filter_recent_paths(
    paths: impl IntoIterator<Item = String>,
    is_file: impl Fn(&Path) -> bool,
) -> Vec<App> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter_map(|path| {
            if path.starts_with("\\\\") || !is_file(Path::new(&path)) {
                return None;
            }
            let item = App::parse_path(&path)?;
            (item.is_document() && seen.insert(item.key())).then_some(item)
        })
        .take(20)
        .collect()
}

pub fn read_shortcut(path: &Path) -> Option<(String, String)> {
    let path = wide(&path.to_string_lossy());
    let mut target = vec![0; 2048];
    let mut arguments = vec![0; 4096];
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shell.cast().ok()?;
        file.Load(PCWSTR(path.as_ptr()), STGM_READ).ok()?;
        // Read persisted metadata without asking Windows to resolve a broken shortcut.
        shell.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
        shell.GetArguments(&mut arguments).ok()?;
    }
    decode_shortcut_fields(&target, &arguments)
}

fn decode_shortcut_fields(target: &[u16], arguments: &[u16]) -> Option<(String, String)> {
    let end = target.iter().position(|&value| value == 0)?;
    let args_end = arguments.iter().position(|&value| value == 0)?;
    let target = String::from_utf16_lossy(&target[..end]);
    let arguments = String::from_utf16_lossy(&arguments[..args_end]);
    (!target.is_empty()).then_some((target, arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_shortcut_fields_preserves_spaces_quotes_and_rejects_empty_target() {
        let target = wide(r"C:\Program Files\My App\app.exe");
        let args = wide(r#"--open "C:\Users\Me\My Docs\Plan 2026.md""#);
        assert_eq!(
            decode_shortcut_fields(&target, &args),
            Some((
                r"C:\Program Files\My App\app.exe".into(),
                r#"--open "C:\Users\Me\My Docs\Plan 2026.md""#.into(),
            ))
        );
        assert_eq!(decode_shortcut_fields(&wide(""), &wide("--flag")), None);
        assert_eq!(decode_shortcut_fields(&[b'A' as u16], &wide("")), None);
    }

    #[test]
    fn filter_recent_paths_skips_unc_non_documents_duplicates_and_caps_at_twenty() {
        let mut inputs = vec![
            r"\\server\share\budget.xlsx".to_string(),
            r"C:\Users\Me\My Docs\Report.pdf".to_string(),
            r"c:\users\me\my docs\report.pdf".to_string(),
            r"C:\Program Files\App\tool.exe".to_string(),
            r"C:\Users\Me\Desktop\Shortcut.lnk".to_string(),
            r"C:\Users\Me\missing.txt".to_string(),
        ];
        for i in 1..=25 {
            inputs.push(format!(r"C:\Users\Me\Docs\file {i:02}.txt"));
        }

        let items = filter_recent_paths(inputs, |path| {
            !path.to_string_lossy().ends_with("missing.txt")
        });
        assert_eq!(items.len(), 20);
        assert_eq!(items[0].name, "Report.pdf");
        assert_eq!(items[1].name, "file 01.txt");
        assert_eq!(items[19].name, "file 19.txt");
    }
}
