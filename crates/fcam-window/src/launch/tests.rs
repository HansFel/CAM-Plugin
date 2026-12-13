//! Finding SolidCraft: the commands and icons the registry names, the file version, the newest.

use super::{fixed_version, install_folders, newest, program_of_command, program_of_icon, version_text};
use std::path::PathBuf;

#[test]
fn the_install_folders_are_for_all_users_then_for_one() {
    let all = PathBuf::from("C:/Program Files");
    let one = PathBuf::from("C:/Users/x/AppData/Local");
    assert_eq!(install_folders(Some(all.clone()), Some(one.clone())), vec![all.join("SolidCraft"), one.join("Programs").join("SolidCraft")]);
    assert!(install_folders(None, None).is_empty());
}

#[test]
fn a_shell_command_and_an_icon_name_their_program() {
    assert_eq!(
        program_of_command(r#""C:\Program Files\SolidCraft\solidcraft.exe" "%1""#),
        Some(PathBuf::from(r"C:\Program Files\SolidCraft\solidcraft.exe"))
    );
    assert_eq!(program_of_command(r"C:\SC\solidcraft.exe %1"), Some(PathBuf::from(r"C:\SC\solidcraft.exe")));
    assert_eq!(program_of_command("  "), None);
    assert_eq!(program_of_icon(r#""C:\SC\solidcraft.exe",0"#), PathBuf::from(r"C:\SC\solidcraft.exe"));
    assert_eq!(program_of_icon(r"C:\SC\solidcraft.exe"), PathBuf::from(r"C:\SC\solidcraft.exe"));
}

/// Resource data with a `VS_FIXEDFILEINFO` for version `v`, after some other bytes.
fn resource(v: [u16; 4]) -> Vec<u8> {
    let mut data = vec![0u8; 40];
    data.extend(0xFEEF_04BDu32.to_le_bytes());
    data.extend(0x0001_0000u32.to_le_bytes());
    data.extend(((u32::from(v[0]) << 16) | u32::from(v[1])).to_le_bytes());
    data.extend(((u32::from(v[2]) << 16) | u32::from(v[3])).to_le_bytes());
    data.extend([0u8; 40]);
    data
}

#[test]
fn the_file_version_is_read_from_the_resource() {
    assert_eq!(fixed_version(&resource([0, 63, 0, 0])), Some([0, 63, 0, 0]));
    assert_eq!(fixed_version(&[0u8; 64]), None);
    assert_eq!(version_text(&[0, 63, 0, 0]), "0.63.0");
    assert_eq!(version_text(&[1, 2, 3, 4]), "1.2.3.4");
}

/// A minimal Windows program file: DOS and PE headers, one `.rsrc` section with version `v`.
fn program(v: [u16; 4]) -> Vec<u8> {
    let mut file = vec![0u8; 64];
    file[..2].copy_from_slice(b"MZ");
    file[0x3c..0x40].copy_from_slice(&64u32.to_le_bytes());
    let mut pe = vec![0u8; 24];
    pe[..4].copy_from_slice(b"PE\0\0");
    pe[6..8].copy_from_slice(&1u16.to_le_bytes());
    file.extend(pe);
    let data = resource(v);
    let mut section = vec![0u8; 40];
    section[..5].copy_from_slice(b".rsrc");
    section[16..20].copy_from_slice(&(data.len() as u32).to_le_bytes());
    section[20..24].copy_from_slice(&((file.len() + 40) as u32).to_le_bytes());
    file.extend(section);
    file.extend(data);
    file
}

#[test]
fn the_newest_version_wins_and_temp_copies_and_missing_files_are_left_out() {
    let dir = std::env::temp_dir().join(format!("fcam-window-launch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (old, new, temp) = (dir.join("old"), dir.join("new"), dir.join("temp"));
    for d in [&old, &new, &temp] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(old.join("solidcraft.exe"), program([0, 62, 0, 0])).unwrap();
    std::fs::write(new.join("solidcraft.exe"), program([0, 63, 0, 0])).unwrap();
    std::fs::write(temp.join("solidcraft.exe"), program([0, 99, 0, 0])).unwrap();
    let found = newest(
        vec![old.join("solidcraft.exe"), dir.join("gone").join("solidcraft.exe"), new.join("solidcraft.exe"), temp.join("solidcraft.exe")],
        &temp,
    )
    .unwrap();
    assert_eq!(found.path, new.join("solidcraft.exe"));
    assert_eq!(found.version.as_deref(), Some("0.63.0"));
    assert_eq!(newest(vec![dir.join("gone")], &temp), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real SolidCraft on this computer, if any: `cargo test -p fcam-window -- --ignored --nocapture`.
#[test]
#[ignore]
fn show_the_solidcraft_found_here() {
    println!("found: {:?}", super::find());
}
