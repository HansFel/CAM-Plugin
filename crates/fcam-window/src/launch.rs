//! Starting SolidCraft from the window when none is running. The app is started as from its own
//! shortcut, without `--control`: its channel opens as the user's setting says (on by default),
//! and the window finds it the same way as an app started by hand.
//!
//! Which program: `SOLIDCRAFT_EXE` when set; else the newest SolidCraft the system knows. On
//! Windows that is every `solidcraft.exe` Windows has recorded as started (portable ones too),
//! installed (Uninstall, App Paths) or registered for `.sc` designs, plus the usual install
//! folders, one beside FCam-Window, one on `PATH` and the one last chosen with "…". Of those
//! still there, the highest file version wins, then the newest file; copies in the temp folder
//! (a zip opened in Explorer) are left out.

use crate::t;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The settings key that keeps the SolidCraft program last chosen with "…".
pub const SETTING: &str = "solidcraft";

/// The settings key that keeps the folder the last design was opened from.
pub const DESIGN_DIR: &str = "design_folder";

/// The program's file name on this system.
const EXE: &str = if cfg!(windows) { "solidcraft.exe" } else { "solidcraft" };

/// A SolidCraft program found on this system.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// Its file version (Windows), as `0.63.0`.
    pub version: Option<String>,
}

/// The SolidCraft to start: `SOLIDCRAFT_EXE`, else the newest of [`candidates`].
pub fn find() -> Option<Found> {
    if let Some(exe) = std::env::var_os("SOLIDCRAFT_EXE").map(PathBuf::from).filter(|p| p.is_file()) {
        let version = file_version(&exe).map(|v| version_text(&v));
        return Some(Found { path: exe, version });
    }
    newest(candidates(), &std::env::temp_dir())
}

/// Of `paths`, the program with the highest file version, then the newest file; paths that are
/// gone, named twice or under `temp` are left out.
fn newest(paths: Vec<PathBuf>, temp: &Path) -> Option<Found> {
    let temp = temp.to_string_lossy().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter(|p| {
            let key = p.to_string_lossy().to_lowercase();
            !(temp.len() > 3 && key.starts_with(&temp)) && seen.insert(key)
        })
        .filter(|p| p.is_file())
        .map(|p| {
            let version = file_version(&p);
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (version, modified, p)
        })
        .max_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)))
        .map(|(version, _, path)| Found { path, version: version.map(|v| version_text(&v)) })
}

/// `[0, 63, 0, 0]` as `0.63.0` (a fourth part only when it is not 0).
fn version_text(v: &[u16; 4]) -> String {
    if v[3] == 0 { format!("{}.{}.{}", v[0], v[1], v[2]) } else { format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]) }
}

/// Where SolidCraft may be.
fn candidates() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut out = Vec::new();
    out.extend(crate::i18n::saved_setting(SETTING).filter(|s| !s.trim().is_empty()).map(PathBuf::from));
    out.extend(registry::programs());
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        out.push(dir.join(EXE));
    }
    out.extend(install_folders(var("ProgramFiles"), var("LOCALAPPDATA")).into_iter().map(|d| d.join(EXE)));
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/Applications/SolidCraft.app/Contents/MacOS/solidcraft"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        out.extend(std::env::split_paths(&path).map(|d| d.join(EXE)));
    }
    out
}

/// The folders an installer puts SolidCraft in on Windows: for all users, then for one.
fn install_folders(program_files: Option<PathBuf>, local: Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    out.extend(program_files.map(|d| d.join("SolidCraft")));
    out.extend(local.map(|d| d.join("Programs").join("SolidCraft")));
    out
}

/// Whether `path` names a SolidCraft program file.
fn is_solidcraft(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(EXE))
}

/// The program a shell command starts: `"C:\a b\x.exe" "%1"` or `C:\x.exe %1`.
fn program_of_command(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command.split_whitespace().next()?,
    };
    (!program.is_empty()).then(|| PathBuf::from(program))
}

/// An icon reference `C:\x\solidcraft.exe,0` (quoted or not) as its file.
fn program_of_icon(icon: &str) -> PathBuf {
    let icon = icon.trim().trim_matches('"');
    let file = icon.rsplit_once(',').filter(|(_, n)| n.trim().parse::<i32>().is_ok()).map_or(icon, |(f, _)| f);
    PathBuf::from(file.trim_matches('"'))
}

/// The file version a Windows program carries (`VS_FIXEDFILEINFO` in its `.rsrc` section), read
/// without loading the program: the headers, then that section only.
pub fn file_version(path: &Path) -> Option<[u16; 4]> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let pe = u64::from(u32::from_le_bytes(dos[0x3c..0x40].try_into().ok()?));
    let mut header = [0u8; 24];
    file.seek(SeekFrom::Start(pe)).ok()?;
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    let sections = usize::from(u16::from_le_bytes([header[6], header[7]]));
    let optional = u64::from(u16::from_le_bytes([header[20], header[21]]));
    let mut table = vec![0u8; sections.min(96) * 40];
    file.seek(SeekFrom::Start(pe + 24 + optional)).ok()?;
    file.read_exact(&mut table).ok()?;
    let rsrc = table.as_chunks::<40>().0.iter().find(|s| s.starts_with(b".rsrc"))?;
    let size = u32::from_le_bytes(rsrc[16..20].try_into().ok()?).min(64 << 20) as usize;
    let at = u64::from(u32::from_le_bytes(rsrc[20..24].try_into().ok()?));
    let mut data = vec![0u8; size];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut data).ok()?;
    fixed_version(&data)
}

/// The file version in resource data: after the signature `0xFEEF04BD` and the structure's own
/// version, the version's high and low words.
fn fixed_version(data: &[u8]) -> Option<[u16; 4]> {
    const SIGNATURE: [u8; 4] = 0xFEEF_04BDu32.to_le_bytes();
    let at = (0..data.len().saturating_sub(16)).step_by(4).find(|&i| data[i..i + 4] == SIGNATURE)?;
    let word = |i: usize| u32::from_le_bytes(data[at + i..at + i + 4].try_into().unwrap_or_default());
    let (ms, ls) = (word(8), word(12));
    Some([(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16])
}

#[cfg(windows)]
mod registry {
    //! The `solidcraft.exe` files Windows' registry names.
    use super::{EXE, is_solidcraft, program_of_command, program_of_icon};
    use std::path::PathBuf;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\solidcraft.exe";
    /// Programs started from Explorer, with their display names (`<path>.FriendlyAppName`).
    const MUI_CACHE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
    /// Programs Windows' compatibility assistant has seen start.
    const COMPAT_STORE: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store";

    pub fn programs() -> Vec<PathBuf> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        let classes = RegKey::predef(HKEY_CLASSES_ROOT);
        let mut out = Vec::new();
        for (root, path) in [(&user, MUI_CACHE), (&user, COMPAT_STORE)] {
            if let Ok(key) = root.open_subkey(path) {
                out.extend(
                    key.enum_values().filter_map(Result::ok).map(|(name, _)| PathBuf::from(name.strip_suffix(".FriendlyAppName").unwrap_or(&name))),
                );
            }
        }
        for (root, path) in [(&user, UNINSTALL), (&machine, UNINSTALL), (&machine, UNINSTALL_32)] {
            let Ok(list) = root.open_subkey(path) else { continue };
            for name in list.enum_keys().filter_map(Result::ok) {
                let Ok(app) = list.open_subkey(&name) else { continue };
                let shown: String = app.get_value("DisplayName").unwrap_or_default();
                if !shown.to_lowercase().contains("solidcraft") {
                    continue;
                }
                if let Ok(folder) = app.get_value::<String, _>("InstallLocation") {
                    out.push(PathBuf::from(folder.trim_matches('"')).join(EXE));
                }
                if let Ok(icon) = app.get_value::<String, _>("DisplayIcon") {
                    out.push(program_of_icon(&icon));
                }
            }
        }
        for root in [&user, &machine] {
            if let Ok(exe) = root.open_subkey(APP_PATH).and_then(|k| k.get_value::<String, _>("")) {
                out.push(PathBuf::from(exe.trim_matches('"')));
            }
        }
        // The program `.sc` designs open with, and the one registered as an application.
        let mut commands = Vec::new();
        if let Ok(class) = classes.open_subkey(".sc").and_then(|k| k.get_value::<String, _>("")) {
            commands.push(format!(r"{class}\shell\open\command"));
        }
        commands.push(r"Applications\solidcraft.exe\shell\open\command".to_owned());
        for path in commands {
            if let Some(exe) = classes.open_subkey(&path).and_then(|k| k.get_value::<String, _>("")).ok().and_then(|c| program_of_command(&c)) {
                out.push(exe);
            }
        }
        out.retain(|p| is_solidcraft(p));
        out
    }
}

#[cfg(not(windows))]
mod registry {
    pub fn programs() -> Vec<std::path::PathBuf> {
        Vec::new()
    }
}

/// Starts `exe` on its own, with `design` open if given: it keeps running when the window closes.
pub fn start(exe: &Path, design: Option<&Path>) -> Result<(), String> {
    let mut command = std::process::Command::new(exe);
    if let Some(design) = design {
        command.arg(design);
    }
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Some(dir) = exe.parent().filter(|d| !d.as_os_str().is_empty()) {
        command.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP: not tied to the window's process.
        command.creation_flags(0x0000_0200);
    }
    command.spawn().map(drop).map_err(|e| t!("SolidCraft could not be started ({path}): {e}", path = exe.display(), e = e))
}

/// Asks for the SolidCraft program (`solidcraft.exe`, not a design) with the system's file dialog.
pub fn choose() -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(t!("Where is the SolidCraft program (solidcraft.exe)?"));
    if cfg!(windows) {
        dialog = dialog.add_filter(t!("SolidCraft program"), &["exe"]);
    }
    if let Some(dir) = find().and_then(|f| f.path.parent().map(Path::to_path_buf)) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_file()
}

/// Asks for a design to open: a SolidCraft design, or a STEP part. Starts in the folder of the
/// last one opened from here.
pub fn choose_design() -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(t!("Open design in SolidCraft"))
        .add_filter(t!("SolidCraft design"), &["sc", "solidcraft", "json"])
        .add_filter("STEP", &["step", "stp"]);
    if let Some(dir) = crate::i18n::saved_setting(DESIGN_DIR).map(PathBuf::from).filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_file()
}

#[cfg(test)]
mod tests;
