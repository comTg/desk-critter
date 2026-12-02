use super::{AppResult, Prepared, STAGING_PREFIX, lock_installation};
use semver::Version;
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Seek, SeekFrom},
    iter::Peekable,
    path::{Path, PathBuf},
    process::{self, Command},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

pub const ASSET_SUFFIX: &str = "windows-x86_64-update.exe";
pub const PAYLOAD: &str = "update.exe";
const APPLY: &str = "--desk-critter-apply-update";
const CLEANUP: &str = "--desk-critter-clean-update";
const INSTALLER: &str = "installer.exe";

pub fn target() -> Option<PathBuf> {
    env::current_exe().ok()
}

pub fn prepare(stage: &Path, _: &Version) -> AppResult<()> {
    let mut file = fs::File::open(stage.join(PAYLOAD))?;
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    let offset = u32::from_le_bytes(header[60..64].try_into()?);
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut signature = [0; 6];
    file.read_exact(&mut signature)?;
    if header[..2] != *b"MZ" || signature != *b"PE\0\0\x64\x86" {
        return Err("update is missing the Windows x64 executable header".into());
    }
    Ok(())
}

pub fn apply(update: Prepared, args: impl IntoIterator<Item = OsString>) -> AppResult<()> {
    let installer = update.stage.path().join(INSTALLER);
    let args: Vec<_> = args.into_iter().collect();
    let helper = fs::copy(&update.destination, &installer).and_then(|_| {
        Command::new(installer)
            .arg(APPLY)
            .arg(process::id().to_string())
            .arg(&update.destination)
            .arg(&update.original)
            .args(&args)
            .spawn()
    });
    if let Err(error) = helper {
        let _ = Command::new(&update.destination).args(&args).spawn();
        return Err(error.into());
    }
    let _ = update.stage.keep();
    Ok(())
}

pub fn handle_arguments(args: &mut Peekable<impl Iterator<Item = OsString>>) -> AppResult<bool> {
    match args.peek().and_then(|flag| flag.to_str()) {
        Some(APPLY) => {
            args.next();
            let parent = parse_pid(args.next())?;
            let destination = PathBuf::from(args.next().ok_or("missing update destination")?);
            let original = args.next().ok_or("missing original executable digest")?;
            let original = original
                .to_str()
                .ok_or("invalid original executable digest")?;
            let executable = env::current_exe()?;
            let stage = executable
                .parent()
                .ok_or("missing update staging directory")?;
            if executable.file_name().is_none_or(|name| name != INSTALLER)
                || !valid_stage(stage, &destination)
            {
                return Err("invalid update staging directory".into());
            }
            wait_for_exit(parent, 30_000)?;
            install(stage, &destination, original, args)?;
            Ok(true)
        }
        Some(CLEANUP) => {
            args.next();
            let installer = parse_pid(args.next())?;
            let stage = PathBuf::from(args.next().ok_or("missing update staging directory")?);
            if valid_stage(&stage, &env::current_exe()?)
                && stage.join(INSTALLER).is_file()
                && let Err(error) = wait_for_exit(installer, 5_000)
                    .and_then(|()| fs::remove_dir_all(stage).map_err(Into::into))
            {
                eprintln!("desk-critter: could not clean up update files: {error}");
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

fn install(
    stage: &Path,
    destination: &Path,
    original: &str,
    args: impl Iterator<Item = OsString>,
) -> AppResult<()> {
    let args: Vec<_> = args.collect();
    let restart = || {
        Command::new(destination)
            .arg(CLEANUP)
            .arg(process::id().to_string())
            .arg(stage)
            .args(&args)
            .spawn()
    };
    let backup = stage.join("previous.exe");
    let _lock = match lock_installation(destination, destination, original) {
        Ok(lock) => lock,
        Err(error) => {
            let _ = restart();
            return Err(error);
        }
    };
    if let Err(error) =
        fs::copy(destination, &backup).and_then(|_| fs::rename(stage.join(PAYLOAD), destination))
    {
        let _ = restart();
        return Err(error.into());
    }
    if let Err(error) = restart() {
        if let Err(rollback) = fs::rename(&backup, destination) {
            return Err(format!(
                "could not restart: {error}; rollback failed: {rollback}; previous executable: {}",
                backup.display()
            )
            .into());
        }
        let _ = restart();
        return Err(error.into());
    }
    Ok(())
}

fn valid_stage(stage: &Path, destination: &Path) -> bool {
    stage.parent() == destination.parent()
        && stage.is_absolute()
        && stage
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
}

fn parse_pid(pid: Option<OsString>) -> AppResult<u32> {
    Ok(pid
        .and_then(|text| text.into_string().ok())
        .ok_or("missing update process ID")?
        .parse()?)
}

fn wait_for_exit(pid: u32, timeout_ms: u32) -> AppResult<()> {
    // SAFETY: the API returns an owned handle or null. Only synchronization is requested.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(()) // The process has already exited.
        } else {
            Err(error.into())
        };
    }
    // SAFETY: process is a live synchronization handle and is closed exactly once.
    unsafe {
        let result = match WaitForSingleObject(process, timeout_ms) {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err("timed out waiting for the update process to exit".into()),
            _ => Err(io::Error::last_os_error().into()),
        };
        CloseHandle(process);
        result
    }
}
