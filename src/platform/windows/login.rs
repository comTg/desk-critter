use super::desktop::status;
use std::{io, os::windows::ffi::OsStrExt, path::PathBuf, ptr};
use windows_sys::{
    Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        RegSetValueExW,
    },
    core::w,
};

pub fn config_path() -> io::Result<PathBuf> {
    std::env::var_os("APPDATA")
        .map(|path| PathBuf::from(path).join("desk-critter/settings.toml"))
        .ok_or_else(|| io::Error::other("APPDATA is unavailable"))
}

pub fn set_login(enabled: bool) -> super::AppResult<()> {
    let mut command = Vec::new();
    if enabled {
        let executable = std::env::current_exe()?;
        command.push(u16::from(b'"'));
        command.extend(executable.as_os_str().encode_wide());
        command.extend([u16::from(b'"'), 0]);
    }
    let mut key = ptr::null_mut();
    // SAFETY: the key is opened in the current user's hive, and command is a NUL-terminated
    // UTF-16 string whose byte length is passed explicitly to the registry API.
    unsafe {
        let result = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut key,
        );
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        let name = w!("DeskCritter");
        let result = if enabled {
            RegSetValueExW(
                key,
                name,
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, name)
        };
        RegCloseKey(key);
        status(result)?;
    }
    Ok(())
}
