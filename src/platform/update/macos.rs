use super::{AppResult, Prepared, lock_installation};
use semver::Version;
use std::{
    env,
    ffi::{CString, OsString},
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

pub const ASSET_SUFFIX: &str = "macos-arm64-update.zip";
pub const PAYLOAD: &str = "update.zip";
const EXECUTABLE: &str = "Contents/MacOS/desk-critter";
const BUNDLE: &str = "Desk Critter.app";

pub fn target() -> Option<PathBuf> {
    let executable = env::current_exe().ok()?;
    let bundle = executable.ancestors().nth(3)?;
    (bundle.extension().is_some_and(|ext| ext == "app") && bundle.join(EXECUTABLE) == executable)
        .then(|| bundle.to_path_buf())
}

pub fn prepare(stage: &Path, version: &Version) -> AppResult<()> {
    let status = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(stage.join(PAYLOAD))
        .arg(stage)
        .status()?;
    if !status.success() {
        return Err("could not unpack the update bundle".into());
    }
    let bundle = stage.join(BUNDLE);
    let plist = bundle.join("Contents/Info.plist");
    for (key, expected) in [
        ("CFBundleIdentifier", "com.desktops.desk-critter"),
        ("CFBundleShortVersionString", &version.to_string()),
        ("CFBundleExecutable", "desk-critter"),
    ] {
        let value = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&plist)
            .output()?;
        if !value.status.success() || String::from_utf8_lossy(&value.stdout).trim() != expected {
            return Err(format!("unexpected {key} in update bundle").into());
        }
    }
    if !fs::symlink_metadata(bundle.join(EXECUTABLE))?.is_file() {
        return Err("update bundle is missing its executable".into());
    }
    Ok(())
}

pub fn apply(update: Prepared, args: impl IntoIterator<Item = OsString>) -> AppResult<()> {
    let destination = &update.destination;
    let executable = destination.join(EXECUTABLE);
    let pending = update.stage.path().join(BUNDLE);
    let args: Vec<_> = args.into_iter().collect();
    let restart = || Command::new(&executable).args(&args).spawn();
    let _lock =
        match lock_installation(destination, &executable, &update.original).and_then(|lock| {
            swap(destination, &pending)?;
            Ok(lock)
        }) {
            Ok(lock) => lock,
            Err(error) => {
                let _ = restart();
                return Err(error);
            }
        };
    if let Err(error) = restart() {
        if let Err(rollback) = swap(destination, &pending) {
            let stage = update.stage.keep();
            return Err(format!(
                "could not restart: {error}; rollback failed: {rollback}; previous bundle: {}",
                stage.join(BUNDLE).display()
            )
            .into());
        }
        let _ = restart();
        return Err(error.into());
    }
    Ok(())
}

fn swap(a: &Path, b: &Path) -> io::Result<()> {
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both strings remain valid for this synchronous, same-volume rename.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::update::sha256;

    #[test]
    fn restores_the_original_bundle_when_the_new_executable_cannot_start() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        let destination = root.path().join("Installed.app");
        let executable = destination.join(EXECUTABLE);
        let staged_executable = stage.path().join(BUNDLE).join(EXECUTABLE);
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::create_dir_all(staged_executable.parent().unwrap()).unwrap();
        fs::copy("/usr/bin/true", &executable).unwrap();
        fs::write(staged_executable, b"invalid executable").unwrap();
        let original = sha256(&executable).unwrap();
        let update = Prepared {
            version: Version::new(9, 0, 0),
            destination,
            original: original.clone(),
            stage,
        };
        assert!(apply(update, []).is_err());
        assert_eq!(sha256(&executable).unwrap(), original);
    }
}
