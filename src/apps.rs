//! Window eligibility checks adapted from Smooth (GPL-3.0-only).
//! This file has been modified for GlassDrift. See THIRD_PARTY_NOTICES.md.

use crate::wide;
use serde::{Deserialize, Serialize};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND, LPARAM, PROPERTYKEY, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, Interface, PCWSTR, PWSTR};

const APPS_FOLDER: &str = "shell:AppsFolder";
const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

#[derive(Clone, Deserialize, Serialize)]
pub struct App {
    pub name: String,
    pub target: Target,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct LaunchCommand {
    pub file: String,
    pub arguments: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub enum Target {
    Shell {
        parsing: String,
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        executable: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<LaunchCommand>,
    },
    Path {
        file: String,
        executable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<LaunchCommand>,
    },
    Action(String),
}

#[derive(Clone)]
pub struct OpenWindow {
    pub handle: isize,
    pub pid: u32,
    pub title: String,
    id: Option<String>,
    image: Option<String>,
    explorer: bool,
}

#[cfg(test)]
impl OpenWindow {
    /// A made-up window for the README's pictures.
    pub(crate) fn sample(handle: isize, title: &str) -> Self {
        Self {
            handle,
            pid: 0,
            title: title.to_owned(),
            id: None,
            image: None,
            explorer: false,
        }
    }
}

impl App {
    pub fn key(&self) -> String {
        match &self.target {
            Target::Shell { id: Some(id), .. } | Target::Path { id: Some(id), .. } => {
                format!("id:{}", id.to_lowercase())
            }
            Target::Shell {
                parsing, id: None, ..
            } => format!("shell:{}", parsing.to_lowercase()),
            Target::Path { file, .. } => format!("path:{}", file.to_lowercase()),
            Target::Action(uri) => format!("action:{uri}"),
        }
    }

    pub fn parse_path(path: &str) -> Option<Self> {
        let path = Path::new(path);
        if !path.is_absolute() {
            return None;
        }
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        let executable = extension.eq_ignore_ascii_case("exe");
        let shortcut = extension.eq_ignore_ascii_case("lnk");
        // Avoid probing the filesystem on every keystroke, including for UNC paths.
        let label = if !executable && !shortcut {
            path.file_name()
        } else {
            path.file_stem()
        }
        .unwrap_or(path.as_os_str());
        Some(Self {
            name: label.to_string_lossy().into_owned(),
            target: Target::Path {
                file: path.to_string_lossy().into_owned(),
                executable,
                id: None,
                command: None,
            },
        })
    }

    fn launch_command(&self) -> Option<(&str, &str)> {
        match &self.target {
            Target::Shell {
                command: Some(command),
                ..
            }
            | Target::Path {
                command: Some(command),
                ..
            } => Some((&command.file, &command.arguments)),
            Target::Path {
                file,
                executable: true,
                ..
            } => Some((file, "")),
            _ => None,
        }
    }

    pub fn same_destination(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (self.app_id(), other.app_id()) {
            if a.eq_ignore_ascii_case(b) && a.contains('!') {
                return true;
            }
            if !a.eq_ignore_ascii_case(b) && (a.contains('!') || b.contains('!')) {
                return false;
            }
            if !a.eq_ignore_ascii_case(b)
                && (chromium_app(a) || chromium_app(b))
                && !self.name.eq_ignore_ascii_case(&other.name)
            {
                return false;
            }
        }
        let left = self.launch_command();
        let right = other.launch_command();
        if let (Some((a, arg_a)), Some((b, arg_b))) = (left, right) {
            return same_image(a, b) && launch_mode(a, arg_a) == launch_mode(b, arg_b);
        }
        if self.key() != other.key() {
            return false;
        }
        let has_known_arguments = left.or(right).is_some_and(|(_, args)| !args.is_empty());
        !has_known_arguments || self.name.eq_ignore_ascii_case(&other.name)
    }

    pub fn app_id(&self) -> Option<&str> {
        match &self.target {
            Target::Path { id, .. } | Target::Shell { id, .. } => id.as_deref(),
            Target::Action(_) => None,
        }
    }

    pub fn with_known_command(&self, catalog: &[App]) -> Self {
        let mut item = self.clone();
        let (Target::Shell {
            command: slot @ None,
            ..
        }
        | Target::Path {
            command: slot @ None,
            executable: false,
            ..
        }) = &mut item.target
        else {
            return item;
        };
        let key = self.key();
        let known = catalog
            .iter()
            .find(|app| {
                app.key() == key
                    && app.name.eq_ignore_ascii_case(&self.name)
                    && app.launch_command().is_some()
            })
            .or_else(|| {
                // Old saved desktop AppIDs may remain when AppsFolder cannot enumerate
                // the app. A single matching Start shortcut can still identify the launch.
                let Target::Shell { id: Some(id), .. } = &self.target else {
                    return None;
                };
                if id.contains('!')
                    || catalog.iter().any(|app| {
                        matches!(app.target, Target::Shell { .. })
                            && app.name.eq_ignore_ascii_case(&self.name)
                            && app.key() != key
                    })
                {
                    return None;
                }
                matching_shortcut(&self.name, catalog)
            });
        if let Some((file, arguments)) = known.and_then(App::launch_command) {
            *slot = Some(LaunchCommand {
                file: file.into(),
                arguments: arguments.into(),
            });
        }
        item
    }

    pub fn matches(&self, window: &OpenWindow) -> bool {
        if let (Some(a), Some(b)) = (self.app_id(), window.id.as_deref())
            && a.eq_ignore_ascii_case(b)
        {
            return true;
        }
        if [self.app_id(), window.id.as_deref()]
            .into_iter()
            .flatten()
            .any(|id| id.contains('!') || chromium_app(id))
        {
            return false;
        }
        let Some((file, args)) = self.launch_command() else {
            return false;
        };
        launch_mode(file, args).is_empty()
            && (!file_name(file).eq_ignore_ascii_case("explorer.exe") || window.explorer)
            && window
                .image
                .as_deref()
                .is_some_and(|image| same_image(file, image))
    }

    pub fn installed_alias<'a>(&'a self, catalog: &'a [App]) -> &'a App {
        catalog
            .iter()
            .filter(|app| self.same_destination(app))
            .min_by_key(|app| app.search_priority())
            .unwrap_or(self)
    }

    fn search_priority(&self) -> u8 {
        match &self.target {
            Target::Path {
                command: Some(_),
                executable: false,
                ..
            } => 0,
            Target::Shell { .. } => 1,
            Target::Path {
                executable: true, ..
            } => 2,
            _ => 0,
        }
    }

    pub fn is_action(&self) -> bool {
        matches!(self.target, Target::Action(_))
    }

    pub fn location(&self) -> Option<&str> {
        match &self.target {
            Target::Shell { parsing, .. } => Some(parsing),
            Target::Path { file, .. } => Some(file),
            Target::Action(_) => None,
        }
    }

    pub fn executable(&self) -> Option<&str> {
        match &self.target {
            Target::Shell { executable, .. } => executable.as_deref(),
            Target::Path {
                file,
                executable: true,
                ..
            } => Some(file),
            _ => None,
        }
    }

    pub fn is_app(&self) -> bool {
        matches!(self.target, Target::Shell { .. }) || self.launch_command().is_some()
    }

    pub fn is_document(&self) -> bool {
        let Target::Path {
            file,
            executable: false,
            ..
        } = &self.target
        else {
            return false;
        };
        let path = Path::new(file);
        path.extension()
            .is_some_and(|ext| !ext.eq_ignore_ascii_case("lnk"))
    }

    pub fn resolve_shortcut_identity(&mut self) {
        let Target::Path {
            file,
            executable: false,
            id,
            ..
        } = &mut self.target
        else {
            return;
        };
        if id.is_some()
            || !Path::new(file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            return;
        }
        let file = wide(file);
        // The caller has a COM apartment. Match only explicit shortcut identities.
        unsafe {
            *id = SHCreateItemFromParsingName::<_, _, IShellItem2>(PCWSTR(file.as_ptr()), None)
                .ok()
                .and_then(|item| item.GetString(&APP_ID).ok())
                .map(|id| shell_string(id))
                .filter(|id| !id.is_empty());
        }
    }

    pub fn resolve_desktop_shortcut(&mut self) {
        self.resolve_shortcut_identity();
        if let Target::Path {
            file,
            executable: false,
            command,
            ..
        } = &mut self.target
            && Path::new(file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Some((file, arguments)) = crate::destinations::read_shortcut(Path::new(file))
            && file_name(&file).to_ascii_lowercase().ends_with(".exe")
        {
            *command = Some(LaunchCommand { file, arguments });
        }
    }
}

pub fn default_pins() -> Vec<App> {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut pins = vec![
        App {
            name: "File Explorer".into(),
            target: Target::Path {
                file: format!(r"{system}\explorer.exe"),
                executable: true,
                id: None,
                command: None,
            },
        },
        packaged("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
        packaged("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"),
    ];
    pins.push(crate::widgets::Widget::SystemMonitor.item());
    pins.push(crate::widgets::Widget::AiLimits.item());
    pins.push(crate::widgets::Widget::QuickToggles.item());
    pins
}

fn packaged(name: &str, id: &str) -> App {
    App {
        name: name.into(),
        target: Target::Shell {
            parsing: format!(r"{APPS_FOLDER}\{id}"),
            id: Some(id.into()),
            executable: None,
            command: None,
        },
    }
}

pub fn action(name: &str, uri: &str) -> App {
    App {
        name: name.into(),
        target: Target::Action(uri.into()),
    }
}

pub fn actions() -> [App; 11] {
    [
        action("Windows Settings", "ms-settings:"),
        action("Windows volume mixer", "ms-settings:apps-volume"),
        action("Windows Search settings", "ms-settings:search"),
        action("Control Panel", "control.exe"),
        action("GlassDrift Settings", "glassdrift:settings"),
        action("Widgets", "glassdrift:widget-picker"),
        action("Calendar", "glassdrift:calendar"),
        action("Set photo wallpaper", "glassdrift:photo-wallpaper"),
        action("Copy text from picture", "glassdrift:ocr"),
        action("Copy text from image file", "glassdrift:ocr-file"),
        action("Refresh app index", "glassdrift:refresh-apps"),
    ]
}

pub fn search<'a>(
    query: &str,
    index: &'a [App],
    pins: &'a [App],
    actions: &'a [App],
    recent: &[String],
) -> Vec<App> {
    let query = query.trim().to_lowercase();
    let mut ranked = Vec::new();
    let sources = pins
        .iter()
        .chain(actions)
        .chain(index.iter().filter(|_| !query.is_empty()));
    for app in sources {
        let name = app.name.to_lowercase();
        let rank = if name == query {
            0
        } else if name.starts_with(&query) {
            1
        } else if name.split_whitespace().any(|word| word.starts_with(&query)) {
            2
        } else if name.contains(&query) {
            3
        } else {
            continue;
        };
        let last_used = recent
            .iter()
            .position(|key| *key == app.key())
            .unwrap_or(usize::MAX);
        ranked.push(((rank, last_used, app.search_priority()), app));
    }
    // Stable ordering keeps pinned items in dock order when no query or history is supplied.
    ranked.sort_by_key(|(rank, _)| *rank);
    let mut matches: Vec<App> = Vec::new();
    for (_, app) in ranked {
        let app = app.with_known_command(index);
        let app = app.installed_alias(index);
        if !matches.iter().any(|other| app.same_destination(other)) {
            matches.push(app.clone());
            if matches.len() == 9 {
                break;
            }
        }
    }
    matches
}

fn same_path(a: &str, b: &str) -> bool {
    let a = a.strip_prefix(r"\\?\").unwrap_or(a);
    let b = b.strip_prefix(r"\\?\").unwrap_or(b);
    a.bytes()
        .map(|ch| {
            if ch == b'/' {
                b'\\'
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .eq(b.bytes().map(|ch| {
            if ch == b'/' {
                b'\\'
            } else {
                ch.to_ascii_lowercase()
            }
        }))
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn parent_path(path: &str) -> Option<&str> {
    path.rsplit_once(['\\', '/']).map(|(parent, _)| parent)
}

// Squirrel can run the same app from its launcher directory or an app-<version> child.
fn squirrel_root(path: &str) -> Option<&str> {
    let executable = file_name(path);
    let stem = executable.get(..executable.len().checked_sub(4)?)?;
    if !executable.get(stem.len()..)?.eq_ignore_ascii_case(".exe") {
        return None;
    }
    let directory = parent_path(path)?;
    if file_name(directory).eq_ignore_ascii_case(stem) {
        return Some(directory);
    }
    let version = file_name(directory).strip_prefix("app-")?;
    let root = parent_path(directory)?;
    (version.contains('.')
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && file_name(root).eq_ignore_ascii_case(stem))
    .then_some(root)
}

fn same_image(a: &str, b: &str) -> bool {
    same_path(a, b)
        || squirrel_root(a)
            .zip(squirrel_root(b))
            .is_some_and(|(a, b)| same_path(a, b))
}

fn launch_mode<'a>(file: &str, arguments: &'a str) -> &'a str {
    let arguments = arguments.trim();
    if arguments == "--source-shortcut-location=start-menu"
        || (squirrel_root(file).is_some()
            && arguments
                .strip_prefix("--processStart ")
                .is_some_and(|target| {
                    target
                        .trim_matches('"')
                        .eq_ignore_ascii_case(file_name(file))
                }))
    {
        ""
    } else {
        arguments
    }
}

fn chromium_app(id: &str) -> bool {
    id.contains("._crx_")
}

fn matching_shortcut<'a>(name: &str, shortcuts: &'a [App]) -> Option<&'a App> {
    let mut candidates = shortcuts.iter().filter(|app| {
        app.name.eq_ignore_ascii_case(name)
            && matches!(
                app.target,
                Target::Path {
                    command: Some(_),
                    ..
                }
            )
    });
    let first = candidates.next()?;
    candidates
        .all(|other| first.same_destination(other))
        .then_some(first)
}

pub struct Apartment;

impl Apartment {
    pub fn enter() -> windows::core::Result<Self> {
        // Each instance balances one successful initialization on the calling thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

// Shell strings returned by these APIs use the COM task allocator.
pub(crate) unsafe fn shell_string(text: PWSTR) -> String {
    let string = unsafe { text.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    string
}

pub fn discover() -> windows::core::Result<Vec<App>> {
    let _apartment = Apartment::enter()?;
    let shell = shell_apps();
    let mut shortcuts = Vec::new();
    for folder in [FOLDERID_Programs, FOLDERID_CommonPrograms] {
        // These known folder paths use the COM task allocator.
        if let Ok(path) = unsafe { SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None) } {
            let path = unsafe { shell_string(path) };
            if !path.is_empty() {
                collect_shortcuts(Path::new(&path), &mut shortcuts);
            }
        }
    }
    let mut apps = match shell {
        Ok(apps) => apps,
        Err(error) if shortcuts.is_empty() => return Err(error),
        Err(_) => Vec::new(),
    };
    let mut shell_names = std::collections::HashMap::new();
    for app in &apps {
        *shell_names.entry(app.name.to_lowercase()).or_insert(0) += 1;
    }
    for app in &mut apps {
        if shell_names[&app.name.to_lowercase()] != 1 {
            continue;
        }
        let Some(candidate) = matching_shortcut(&app.name, &shortcuts) else {
            continue;
        };
        // A matching Start shortcut supplies the launch arguments that AppsFolder omits.
        if let Target::Shell { command, .. } = &mut app.target
            && let Target::Path {
                command: Some(resolved),
                ..
            } = &candidate.target
        {
            *command = Some(resolved.clone());
        }
    }
    apps.extend(shortcuts);
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    Ok(apps)
}

fn shell_apps() -> windows::core::Result<Vec<App>> {
    let mut apps = Vec::new();
    // The interfaces and strings never leave this COM apartment.
    unsafe {
        let folder: IShellItem =
            SHCreateItemFromParsingName(windows::core::w!("shell:AppsFolder"), None)?;
        let children: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut item = [None];
        while children.Next(&mut item, None).is_ok() {
            let Some(item) = item[0].take() else { break };
            let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let name = shell_string(name);
            let Ok(path) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) else {
                continue;
            };
            let parsing = shell_string(path);
            if name.is_empty() || parsing.is_empty() {
                continue;
            }
            let id = item
                .cast::<IShellItem2>()
                .ok()
                .and_then(|item| item.GetString(&APP_ID).ok())
                .map(|id| shell_string(id))
                .filter(|id| !id.is_empty())
                .or_else(|| {
                    parsing
                        .rsplit('\\')
                        .next()
                        .filter(|suffix| suffix.contains('!'))
                        .map(str::to_owned)
                });
            apps.push(App {
                name,
                target: Target::Shell {
                    parsing,
                    id,
                    executable: None,
                    command: None,
                },
            });
        }
    }
    Ok(apps)
}

fn collect_shortcuts(directory: &Path, apps: &mut Vec<App>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        // Keep the index inside the Start menu trees, including on volumes with junctions.
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            continue;
        }
        let path = entry.path();
        if metadata.is_dir() {
            collect_shortcuts(&path, apps);
        } else if metadata.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Some(mut app) = App::parse_path(&path.to_string_lossy())
        {
            if let Some((file, arguments)) = crate::destinations::read_shortcut(&path)
                && Path::new(&file)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && let Target::Path { command, .. } = &mut app.target
            {
                *command = Some(LaunchCommand { file, arguments });
            }
            apps.push(app);
        }
    }
}

/// Raises this thread for work someone is waiting on: a little ahead of normal,
/// and at full processor speed. Failing only means the usual speed.
pub fn hurry() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, SetThreadPriority,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_ABOVE_NORMAL, ThreadPowerThrottling,
    };
    // Naming the control while leaving its state clear asks for no throttling.
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL);
        let _ = SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            (&raw const state).cast(),
            std::mem::size_of_val(&state) as u32,
        );
    }
}

/// Whether dropping these on an app should open them in it: programs and
/// shortcuts are pinned instead.
pub fn opens_in_app(paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|path| {
            !Path::new(path).extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("exe") || extension.eq_ignore_ascii_case("lnk")
            })
        })
}

/// What a program can be started from with arguments or rights of its own.
fn program(app: &App) -> Option<&str> {
    match &app.target {
        Target::Path { file, .. } => Some(file),
        Target::Shell {
            executable: Some(executable),
            ..
        } => Some(executable),
        Target::Shell { parsing, .. } if Path::new(parsing).is_file() => Some(parsing),
        _ => None,
    }
}

fn execute_with(verb: PCWSTR, file: &str, arguments: &str) -> windows::core::Result<()> {
    let (file, arguments) = (wide(file), wide(arguments));
    let mut execute = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // Both strings live until the call returns.
    unsafe { ShellExecuteExW(&mut execute) }
}

fn unsupported(message: &str) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(0x80004001u32 as i32), message)
}

/// Opens files in an app, as when they are dropped on it.
pub fn open_with(app: &App, files: &[String]) -> windows::core::Result<()> {
    let _apartment = Apartment::enter()?;
    if let Target::Shell { id: Some(id), .. } = &app.target
        && id.contains('!')
    {
        let mut ids = Vec::new();
        for file in files {
            let file = wide(file);
            let mut item = std::ptr::null_mut();
            unsafe { SHParseDisplayName(PCWSTR(file.as_ptr()), None, &mut item, 0, None) }?;
            ids.push(item.cast_const());
        }
        let id = wide(id);
        let result = unsafe {
            use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
            SHCreateShellItemArrayFromIDLists(&ids).and_then(|items| {
                let manager: IApplicationActivationManager =
                    CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
                manager
                    .ActivateForFile(PCWSTR(id.as_ptr()), &items, windows::core::w!("open"))
                    .map(|_| ())
            })
        };
        for item in ids {
            unsafe { CoTaskMemFree(Some(item.cast())) };
        }
        return result;
    }
    let program = program(app).ok_or_else(|| unsupported("This app cannot be given a file."))?;
    let arguments: Vec<String> = files.iter().map(|file| format!("\"{file}\"")).collect();
    execute_with(PCWSTR::null(), program, &arguments.join(" "))
}

/// Starts a program with administrator rights, after Windows has asked.
pub fn run_as_admin(app: &App) -> windows::core::Result<()> {
    let _apartment = Apartment::enter()?;
    let program = program(app)
        .ok_or_else(|| unsupported("Store apps cannot be started as administrator."))?;
    execute_with(windows::core::w!("runas"), program, "")
}

pub fn launch(app: &App) -> windows::core::Result<()> {
    let _apartment = Apartment::enter()?;
    if let Target::Shell {
        parsing,
        id,
        executable,
        ..
    } = &app.target
    {
        let mut result = if let Some(id) = id.as_deref().filter(|id| id.contains('!')) {
            let wide_id = wide(id);
            unsafe {
                use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
                CoCreateInstance::<_, IApplicationActivationManager>(
                    &ApplicationActivationManager,
                    None,
                    CLSCTX_LOCAL_SERVER,
                )
                .and_then(|manager| {
                    manager.ActivateApplication(PCWSTR(wide_id.as_ptr()), PCWSTR::null(), AO_NONE)
                })
                .map(|_| ())
            }
        } else {
            execute_shell(parsing, true)
        };
        if result.is_err() && id.as_deref().is_some_and(|id| id.contains('!')) {
            result = execute_shell(parsing, true);
        }
        if result.is_err()
            && let Some(executable) = executable
        {
            result = execute_shell(executable, false);
        }
        if result.is_err()
            && let Ok(index) = discover()
        {
            let mut shortcuts = index.iter().filter(|candidate| {
                candidate.name.eq_ignore_ascii_case(&app.name)
                    && matches!(candidate.target, Target::Path { .. })
            });
            if let (Some(shortcut), None) = (shortcuts.next(), shortcuts.next())
                && let Some(path) = shortcut.location()
            {
                result = execute_shell(path, false);
            }
        }
        return result;
    }
    let target = match &app.target {
        Target::Shell { .. } => unreachable!("handled above"),
        Target::Path { file, .. } => file,
        Target::Action(uri) => uri,
    };
    if matches!(app.target, Target::Path { .. }) && !Path::new(target).exists() {
        return Err(windows::core::Error::new(
            windows::core::HRESULT(0x80070002u32 as i32),
            "This item could not be found. Check whether its file or shortcut was moved.",
        ));
    }
    execute_shell(target, false)
}

pub fn with_shell_id<T>(
    path: &str,
    use_id: impl FnOnce(*mut Common::ITEMIDLIST) -> T,
) -> Option<T> {
    let app_id = path.strip_prefix("shell:AppsFolder\\").or_else(|| {
        // AppsFolder lists most apps by a bare ID. For desktop programs it holds
        // backslashes, as in `{known folder}\Vendor\app.exe`, but no drive.
        (!path.is_empty() && !path.starts_with('\\') && !path.contains([':', '/'])).then_some(path)
    });
    // The namespace spelling is not understood by every build of Windows, and
    // the `shell:` one not for every ID, so both are tried.
    let targets = match app_id {
        Some(item) => vec![
            format!(r"shell:AppsFolder\{item}"),
            format!(r"::{{4234d49b-0245-4df3-b780-3893943456e1}}\{item}"),
        ],
        None => vec![path.to_owned()],
    };
    let pidl = targets.iter().find_map(|target| {
        let target = wide(target);
        let mut pidl = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(target.as_ptr()), None, &mut pidl, 0, None) }.ok()?;
        (!pidl.is_null()).then_some(pidl)
    })?;
    let result = use_id(pidl);
    unsafe { CoTaskMemFree(Some(pidl.cast())) };
    Some(result)
}

fn execute_shell(target: &str, as_item: bool) -> windows::core::Result<()> {
    let text = wide(target);
    let mut execute = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(text.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if as_item
        && let Some(result) = with_shell_id(target, |id| {
            execute.fMask |= SEE_MASK_IDLIST;
            execute.lpIDList = id.cast();
            execute.lpFile = PCWSTR::null();
            unsafe { ShellExecuteExW(&mut execute) }
        })
    {
        return result;
    }
    // The shell call stays in the worker apartment and the path lives through it.
    unsafe { ShellExecuteExW(&mut execute) }
}

pub fn windows() -> Vec<OpenWindow> {
    let mut scan = WindowScan::default();
    // EnumWindows is synchronous. The callback uses this stack slot only during enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(collect_window),
            LPARAM((&mut scan as *mut WindowScan) as isize),
        );
    }
    scan.windows
}

#[derive(Default)]
struct WindowScan {
    windows: Vec<OpenWindow>,
    processes: std::collections::HashMap<u32, (Option<String>, Option<String>)>,
}

// Adapted from Smooth's click-through window filter. Both flags are required.
pub(crate) fn is_click_through(styles: WINDOW_EX_STYLE) -> bool {
    styles.contains(WS_EX_LAYERED | WS_EX_TRANSPARENT)
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let styles = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if !IsWindowVisible(hwnd).as_bool()
            || is_click_through(styles)
            || !GetPropW(hwnd, windows::core::w!("ITaskList_Deleted")).is_invalid()
            || styles.0 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
            || (!styles.contains(WS_EX_APPWINDOW)
                && GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid()))
        {
            return BOOL(1);
        }
        if !IsIconic(hwnd).as_bool() {
            let mut rect = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err()
                || rect.right - rect.left < 96
                || rect.bottom - rect.top < 48
            {
                return BOOL(1);
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 && !(cloaked == 2 && hwnd == GetForegroundWindow()) {
            return BOOL(1);
        }
        let mut title = [0; 512];
        let length = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        if length == 0 {
            return BOOL(1);
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return BOOL(1);
        }
        let scan = &mut *(data.0 as *mut WindowScan);
        let mut id = window_app_id(hwnd);
        let (process_id, mut image) = scan
            .processes
            .entry(pid)
            .or_insert_with(|| process_identity(pid))
            .clone();
        id = id.or(process_id);
        let mut class = [0; 32];
        let length_class = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..length_class]);
        let explorer = class == "CabinetWClass";
        if id.is_none() && class == "ApplicationFrameWindow" {
            let mut content = FrameContent {
                host: pid,
                identity: None,
            };
            let _ = EnumChildWindows(
                Some(hwnd),
                Some(frame_content),
                LPARAM((&mut content as *mut FrameContent) as isize),
            );
            let Some((package, process_image)) = content.identity else {
                return BOOL(1);
            };
            id = Some(package);
            image = process_image;
        }
        if matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "CoreWindow"
                | "Windows.UI.Core.CoreWindow"
        ) || (!explorer
            && image
                .as_deref()
                .is_some_and(|path| path.to_ascii_lowercase().ends_with("\\explorer.exe")))
        {
            return BOOL(1);
        }
        scan.windows.push(OpenWindow {
            handle: hwnd.0 as isize,
            pid,
            title: String::from_utf16_lossy(&title[..length]),
            id,
            image,
            explorer,
        });
        BOOL(1)
    }
}

struct FrameContent {
    host: u32,
    identity: Option<(String, Option<String>)>,
}

unsafe extern "system" fn frame_content(hwnd: HWND, data: LPARAM) -> BOOL {
    // EnumChildWindows uses this stack slot only during the synchronous call.
    unsafe {
        let content = &mut *(data.0 as *mut FrameContent);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && pid != content.host {
            let (package, image) = process_identity(pid);
            if let Some(package) = package {
                content.identity = Some((package, image));
                return BOOL(0);
            }
        }
        BOOL(1)
    }
}

impl OpenWindow {
    pub fn normalize_browser_id(&mut self, catalog: &[App]) {
        if let Some(id) = self.id.as_deref()
            && let Some((browser, _)) = id.split_once("._crx_")
            && !catalog.iter().any(|app| {
                app.app_id()
                    .is_some_and(|known| known.eq_ignore_ascii_case(id))
            })
        {
            // Browser-owned extension windows can carry IDs that have no installed launcher.
            self.id = Some(browser.to_owned());
        }
    }

    pub fn application(&self, index: &[App], explorer: &App) -> Option<App> {
        if self.explorer {
            return Some(explorer.clone());
        }
        let indexed = index.iter().find(|app| app.matches(self));
        if let Some(id) = self.id.as_deref()
            && id.contains('!')
        {
            let family = id.split(['_', '!']).next().unwrap_or(id);
            let name = family.rsplit('.').next().unwrap_or(family);
            let mut app = packaged(indexed.map_or(name, |item| &item.name), id);
            if let Target::Shell { executable, .. } = &mut app.target {
                executable.clone_from(&self.image);
            }
            return Some(app);
        }
        let mut app = App::parse_path(self.image.as_deref()?)?;
        if let Some(indexed) = indexed {
            app.name.clone_from(&indexed.name);
        }
        if let Target::Path { id, .. } = &mut app.target {
            *id = self.id.clone();
        }
        Some(app)
    }
}

unsafe fn window_app_id(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let mut value = store.GetValue(&APP_ID).ok()?;
        let id = PropVariantToStringAlloc(&value)
            .ok()
            .map(|text| shell_string(text));
        let _ = PropVariantClear(&mut value);
        id.filter(|id| !id.is_empty())
    }
}

pub(crate) unsafe fn process_identity(pid: u32) -> (Option<String>, Option<String>) {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (None, None);
        };
        let mut length = 0;
        let mut id = None;
        if GetApplicationUserModelId(handle, &mut length, None) == ERROR_INSUFFICIENT_BUFFER {
            let mut buffer = vec![0; length as usize];
            if GetApplicationUserModelId(handle, &mut length, Some(PWSTR(buffer.as_mut_ptr())))
                == ERROR_SUCCESS
            {
                id = Some(String::from_utf16_lossy(
                    &buffer[..length.saturating_sub(1) as usize],
                ));
            }
        }
        let mut path = vec![0; 1024];
        let mut size = path.len() as u32;
        let image = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )
        .ok()
        .map(|()| String::from_utf16_lossy(&path[..size as usize]));
        let _ = CloseHandle(handle);
        (id, image)
    }
}

/// Asks a window to close, as its own close button would, so it can still offer
/// to save.
pub fn close(window: &OpenWindow) {
    let handle = HWND(window.handle as *mut _);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(handle, Some(&mut pid));
        // The handle may since belong to someone else's window.
        if pid == window.pid {
            let _ = PostMessageW(
                Some(handle),
                WM_SYSCOMMAND,
                WPARAM(SC_CLOSE as usize),
                LPARAM(0),
            );
        }
    }
}

pub fn activate(window: &OpenWindow, minimize_active: bool) -> bool {
    let hwnd = HWND(window.handle as *mut _);
    let mut current_pid = 0;
    // A closed window handle can be recycled. Confirm the process before using it.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut current_pid));
        if current_pid != window.pid {
            return false;
        }
        if minimize_active && hwnd == GetForegroundWindow() && !IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
            return true;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() == hwnd || SetForegroundWindow(hwnd).as_bool() {
            return true;
        }
        let _ = FlashWindowEx(&FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY,
            uCount: 3,
            ..Default::default()
        });
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layered_windows_are_ignored_only_when_also_click_through() {
        use super::*;
        assert!(is_click_through(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST
        ));
        assert!(!is_click_through(WS_EX_LAYERED));
        assert!(!is_click_through(WS_EX_TRANSPARENT));
    }

    use super::*;

    fn firefox_shortcut(name: &str, link: &str, args: &str) -> App {
        App {
            name: name.into(),
            target: Target::Path {
                file: link.into(),
                executable: false,
                id: None,
                command: Some(LaunchCommand {
                    file: r"c:\Program Files\Mozilla Firefox\firefox.exe".into(),
                    arguments: args.into(),
                }),
            },
        }
    }

    #[test]
    fn search_merges_saved_shell_entry_with_start_shortcut_and_executable() {
        let mut known = packaged("Firefox", "308046B0AF4A39CB");
        let old_pin = known.clone();
        let Target::Shell { command, .. } = &mut known.target else {
            unreachable!()
        };
        *command = Some(LaunchCommand {
            file: "C:/Program Files/Mozilla Firefox/firefox.exe".into(),
            arguments: String::new(),
        });
        let shortcut = firefox_shortcut("Firefox", r"C:\Start\Firefox.lnk", "");
        let mut running = App::parse_path(r"C:\Program Files\Mozilla Firefox\firefox.exe").unwrap();
        running.name = "Firefox".into();
        let private = firefox_shortcut(
            "Firefox Private Browsing",
            r"C:\Start\Firefox Private.lnk",
            "-private-window",
        );
        let list = search(
            "firefox",
            &[known, shortcut, running, private],
            &[old_pin],
            &[],
            &[],
        );
        assert_eq!(
            list.iter().map(|app| app.name.as_str()).collect::<Vec<_>>(),
            ["Firefox", "Firefox Private Browsing"]
        );
    }

    #[test]
    fn same_display_name_does_not_merge_different_shortcut_arguments() {
        let first = firefox_shortcut("Firefox", r"C:\Start\Work.lnk", "-P Work");
        let second = firefox_shortcut("Firefox", r"C:\Start\Home.lnk", "-P Home");
        assert_eq!(search("firefox", &[first, second], &[], &[], &[]).len(), 2);
    }

    #[test]
    fn legacy_app_id_still_merges_when_only_the_start_shortcut_is_indexed() {
        let pin = packaged("Firefox", "308046B0AF4A39CB");
        let shortcut = firefox_shortcut("Firefox", r"C:\Start\Firefox.lnk", "");
        assert_eq!(search("firefox", &[shortcut], &[pin], &[], &[]).len(), 1);
    }

    #[test]
    fn brave_start_shortcut_and_extension_history_merge_with_the_browser() {
        let mut shortcut = App::parse_path(r"C:\Start\Brave.lnk").unwrap();
        let file = r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe";
        let Target::Path { command, .. } = &mut shortcut.target else {
            unreachable!()
        };
        *command = Some(LaunchCommand {
            file: file.into(),
            arguments: "--source-shortcut-location=start-menu".into(),
        });
        let mut extension = App::parse_path(file).unwrap();
        let Target::Path { id, .. } = &mut extension.target else {
            unreachable!()
        };
        *id = Some("Brave._crx_extension".into());
        let index = [shortcut.clone(), extension];
        let rows = search("brave", &index, &[], &[], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Brave");
        let mut window = OpenWindow {
            handle: 0,
            pid: 0,
            title: String::new(),
            id: Some("Brave._crx_extension".into()),
            image: Some(file.into()),
            explorer: false,
        };
        window.normalize_browser_id(&index[..1]);
        assert!(shortcut.matches(&window));
    }

    #[test]
    fn discord_launcher_matches_running_and_old_squirrel_versions() {
        let launcher = r"C:\Local\Discord\Discord.exe";
        let mut shortcut = App::parse_path(r"C:\Start\Discord.lnk").unwrap();
        let Target::Path { command, .. } = &mut shortcut.target else {
            unreachable!()
        };
        *command = Some(LaunchCommand {
            file: launcher.into(),
            arguments: "--processStart Discord.exe".into(),
        });
        let old = App::parse_path(r"C:\Local\Discord\app-1.0.9270\Discord.exe").unwrap();
        let current = App::parse_path(r"C:\Local\Discord\app-1.0.9271\Discord.exe").unwrap();
        assert!(old.same_destination(&current));
        assert!(shortcut.same_destination(&current));
        let index = [old, current, shortcut.clone()];
        let rows = search("discord", &index, &[], &[], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].location(), shortcut.location());
    }

    #[test]
    fn search_ranks_exact_before_prefix_word_prefix_and_substring() {
        let index = [
            packaged("Decode", "App.Decode"),
            packaged("My Code Editor", "App.MyCode"),
            packaged("Code Studio", "App.CodeStudio"),
            packaged("Code", "App.Code"),
            packaged("Unrelated", "App.Other"),
        ];
        let rows = search("code", &index, &[], &[], &[]);
        let names: Vec<_> = rows.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Code", "Code Studio", "My Code Editor", "Decode"]);
    }

    #[test]
    fn search_ignores_case_and_surrounding_whitespace() {
        let index = [
            packaged("XNotepadY", "App.Sub"),
            packaged("My Notepad", "App.Word"),
            packaged("Notepad++", "App.Prefix"),
            packaged("Notepad", "App.Exact"),
        ];
        let rows = search("  NoTePaD  ", &index, &[], &[], &[]);
        let names: Vec<_> = rows.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Notepad", "Notepad++", "My Notepad", "XNotepadY"]);
    }

    #[test]
    fn search_respects_nine_result_limit() {
        let index: Vec<_> = (1..=15)
            .map(|n| packaged(&format!("Tool {n:02}"), &format!("App.Tool{n:02}")))
            .collect();
        let rows = search("tool", &index, &[], &[], &[]);
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[0].name, "Tool 01");
        assert_eq!(rows[8].name, "Tool 09");
    }

    #[test]
    fn search_empty_query_excludes_index_and_prioritizes_recent() {
        let first = packaged("Alpha", "App.Alpha");
        let second = packaged("Beta", "App.Beta");
        let unpinned = packaged("Gamma", "App.Gamma");
        let recent = [second.key()];
        let rows = search("", &[unpinned], &[first, second], &[], &recent);
        let names: Vec<_> = rows.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Beta", "Alpha"]);
    }

    #[test]
    fn parse_path_handles_executables_shortcuts_documents_spaces_and_relative_paths() {
        assert!(App::parse_path("relative.txt").is_none());
        assert!(App::parse_path(r"folder\app.exe").is_none());

        let exe = App::parse_path(r"C:\Program Files\My App\My App.exe").unwrap();
        assert_eq!(exe.name, "My App");
        assert!(exe.is_app());
        assert!(!exe.is_document());

        let link = App::parse_path(r"C:\Users\Public\Desktop\Code Editor.LNK").unwrap();
        assert_eq!(link.name, "Code Editor");
        assert!(!link.is_document());

        let doc = App::parse_path(r"C:\Users\Me\My Docs\Q4 Budget.pdf").unwrap();
        assert_eq!(doc.name, "Q4 Budget.pdf");
        assert!(doc.is_document());
        assert!(!doc.is_app());

        let unc = App::parse_path(r"\\fileserver\share\Team Notes.docx").unwrap();
        assert_eq!(unc.name, "Team Notes.docx");
        assert!(unc.is_document());
    }

    #[test]
    fn path_comparison_squirrel_and_launch_mode_handle_quotes_casing_and_duplicates() {
        assert!(same_path(
            r"\\?\C:\Program Files\App\App.exe",
            "c:/program files/app/app.exe"
        ));
        assert!(!same_path(r"C:\App\a.exe", r"C:\App\b.exe"));

        assert_eq!(
            squirrel_root(r"C:\Users\Me\AppData\Local\Slack\app-4.38.125\Slack.exe"),
            Some(r"C:\Users\Me\AppData\Local\Slack")
        );
        assert_eq!(
            squirrel_root(r"C:\Users\Me\AppData\Local\Slack\Slack.exe"),
            Some(r"C:\Users\Me\AppData\Local\Slack")
        );
        assert_eq!(
            squirrel_root(r"C:\Users\Me\AppData\Local\Slack\app-beta\Slack.exe"),
            None
        );
        assert_eq!(squirrel_root(r"C:\Program Files\App\Other.exe"), None);

        assert_eq!(
            launch_mode(
                r"C:\Local\Discord\Discord.exe",
                r#"  --processStart "Discord.exe"  "#
            ),
            ""
        );
        assert_eq!(
            launch_mode(
                r"C:\Program Files\App\app.exe",
                "--source-shortcut-location=start-menu"
            ),
            ""
        );
        assert_eq!(
            launch_mode(
                r"C:\Program Files\App\app.exe",
                r#"  --profile "Work Profile"  "#
            ),
            r#"--profile "Work Profile""#
        );

        let a = App::parse_path(r"\\?\C:\Program Files\My App\Tool.exe").unwrap();
        let b = App::parse_path("c:/program files/my app/tool.exe").unwrap();
        assert!(a.same_destination(&b));

        let uwp_a = packaged("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App");
        let uwp_b = packaged("Notepad", "microsoft.windowsnotepad_8wekyb3d8bbwe!app");
        let uwp_other = packaged("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App");
        assert!(uwp_a.same_destination(&uwp_b));
        assert!(!uwp_a.same_destination(&uwp_other));
    }

    #[test]
    fn default_pins_uses_system_root_for_explorer() {
        let pins = default_pins();
        let expected_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        assert_eq!(pins[0].name, "File Explorer");
        assert_eq!(
            pins[0].location(),
            Some(format!(r"{expected_root}\explorer.exe").as_str())
        );
    }

    #[test]
    fn first_run_pins_resource_and_ai_limits_widgets() {
        let pins = default_pins();
        assert!(
            pins.iter().any(|app| crate::widgets::Widget::of(app)
                == Some(crate::widgets::Widget::SystemMonitor))
        );
        assert!(
            pins.iter().any(
                |app| crate::widgets::Widget::of(app) == Some(crate::widgets::Widget::AiLimits)
            )
        );
        assert!(pins.iter().any(
            |app| crate::widgets::Widget::of(app) == Some(crate::widgets::Widget::QuickToggles)
        ));
    }
}
