#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as install;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as install;
#[cfg(target_os = "windows")]
pub(super) use windows::handle_arguments;

use super::{AppResult, tray::Tray};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};
use tempfile::TempDir;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = "comTg/desk-critter";
const MANIFEST: &str = "desk-critter-update.json";
const UPDATE_PERIOD: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const STAGING_PREFIX: &str = ".desk-critter-update-";

pub(super) enum Status {
    Checking,
    Current,
    Ready(Prepared),
    Failed,
}

#[derive(Default)]
pub(super) struct Updater {
    requests: Option<mpsc::Sender<()>>,
    pending: Option<Prepared>,
    restart: bool,
}

impl Updater {
    pub fn new(enabled: bool, emit: impl Fn(Status) + Send + 'static) -> Self {
        let requests = (enabled && option_env!("DESK_CRITTER_RELEASE") == Some("1"))
            .then(install::target)
            .flatten()
            .and_then(|destination| {
                let (send, receive) = mpsc::channel();
                std::thread::Builder::new()
                    .name("release-update".into())
                    .spawn(move || {
                        loop {
                            emit(Status::Checking);
                            match check(&destination) {
                                Ok(Some(prepared)) => {
                                    emit(Status::Ready(prepared));
                                    break;
                                }
                                Ok(None) => emit(Status::Current),
                                Err(error) => {
                                    eprintln!("desk-critter: update check failed: {error}");
                                    emit(Status::Failed);
                                }
                            }
                            if receive.recv_timeout(UPDATE_PERIOD)
                                == Err(mpsc::RecvTimeoutError::Disconnected)
                            {
                                break;
                            }
                        }
                    })
                    .ok()?;
                Some(send)
            });
        Self {
            requests,
            pending: None,
            restart: false,
        }
    }

    pub fn enabled(&self) -> bool {
        self.requests.is_some()
    }

    pub fn receive(&mut self, status: Status, tray: &Tray) {
        match status {
            Status::Checking => tray.update_action("Checking for updates…", false),
            Status::Current => tray.update_action("Up to date · Check again", true),
            Status::Failed => tray.update_action("Update check failed · Retry", true),
            Status::Ready(prepared) => {
                tray.update_action(&format!("Restart to update to {}", prepared.version), true);
                self.pending = Some(prepared);
            }
        }
    }

    pub fn click(&mut self, tray: &Tray) -> bool {
        if self.pending.is_some() {
            self.restart = true;
        } else if let Some(requests) = &self.requests {
            tray.update_action("Checking for updates…", false);
            let _ = requests.send(());
        }
        self.restart
    }

    pub fn finish(self, args: impl IntoIterator<Item = OsString>) -> AppResult<()> {
        if self.restart
            && let Some(prepared) = self.pending
        {
            install::apply(prepared, args)?;
        }
        Ok(())
    }
}

pub(super) struct Prepared {
    version: Version,
    destination: PathBuf,
    original: String,
    stage: TempDir,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}

impl Release {
    fn update(&self, current: &Version) -> AppResult<Option<(Version, &Asset)>> {
        let version = Version::parse(
            self.tag_name
                .strip_prefix('v')
                .ok_or("invalid release tag")?,
        )?;
        if !version.pre.is_empty() || !version.build.is_empty() || version <= *current {
            return Ok(None);
        }
        let name = format!("desk-critter-{version}-{}", install::ASSET_SUFFIX);
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or("release is missing the update for this platform")?;
        if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("release is missing a valid SHA-256 digest".into());
        }
        if !(1..=MAX_ASSET_BYTES).contains(&asset.size) {
            return Err("release asset is outside the supported size range".into());
        }
        Ok(Some((version, asset)))
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(45)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(format!("Desk-Critter/{VERSION}"))
        .build()
        .into()
}

fn check(destination: &Path) -> AppResult<Option<Prepared>> {
    let agent = agent();
    let release = match agent
        .get(format!(
            "https://github.com/{REPOSITORY}/releases/latest/download/{MANIFEST}"
        ))
        .call()
    {
        Ok(mut response) => response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_json::<Release>()?,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Some((version, asset)) = release.update(&Version::parse(VERSION)?)? else {
        return Ok(None);
    };
    let original = sha256(&env::current_exe()?)?;
    let stage = tempfile::Builder::new().prefix(STAGING_PREFIX).tempdir_in(
        destination
            .parent()
            .ok_or("missing installation directory")?,
    )?;
    let download = stage.path().join(install::PAYLOAD);
    let url = format!(
        "https://github.com/{REPOSITORY}/releases/download/{}/{}",
        release.tag_name, asset.name
    );
    let mut response = agent.get(url).call()?;
    save_download(
        response.body_mut().as_reader(),
        &download,
        asset.size,
        &asset.sha256,
    )?;
    install::prepare(stage.path(), &version)?;
    Ok(Some(Prepared {
        version,
        destination: destination.to_path_buf(),
        original,
        stage,
    }))
}

fn save_download(reader: impl Read, path: &Path, size: u64, digest: &str) -> AppResult<()> {
    let mut file = File::create_new(path)?;
    if io::copy(&mut reader.take(size + 1), &mut file)? != size {
        return Err("downloaded update has an unexpected size".into());
    }
    file.sync_all()?;
    if !sha256(path)?.eq_ignore_ascii_case(digest) {
        return Err("downloaded update failed SHA-256 verification".into());
    }
    Ok(())
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn lock_installation(destination: &Path, executable: &Path, original: &str) -> AppResult<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(destination.with_file_name(".desk-critter-update.lock"))?;
    lock.try_lock()?;
    if sha256(executable)? != original {
        return Err("the installed executable changed during the update".into());
    }
    Ok(lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_a_newer_stable_release_with_the_platform_asset_and_digest() {
        let current = Version::new(1, 2, 9);
        let mut release = Release {
            tag_name: "v1.2.10".into(),
            assets: vec![Asset {
                name: format!("desk-critter-1.2.10-{}", install::ASSET_SUFFIX),
                size: 3,
                sha256: "a".repeat(64),
            }],
        };
        let next = Version::new(1, 2, 10);
        assert_eq!(release.update(&current).unwrap().unwrap().0, next);
        assert!(release.update(&next).unwrap().is_none());
        assert!(release.update(&Version::new(2, 0, 0)).unwrap().is_none());
        release.tag_name = "v1.3.0-beta.1".into();
        assert!(release.update(&current).unwrap().is_none());
        release.tag_name = "v1.2.10".into();
        release.assets[0].sha256.clear();
        assert!(release.update(&current).is_err());
        release.assets[0].name = "other-platform.zip".into();
        assert!(release.update(&current).is_err());
    }

    #[test]
    fn verifies_exact_download_length_and_content() {
        let stage = tempfile::tempdir().unwrap();
        let bytes = b"package";
        let digest = format!("{:x}", Sha256::digest(bytes));
        save_download(&bytes[..], &stage.path().join("valid"), 7, &digest).unwrap();
        assert!(save_download(&bytes[..], &stage.path().join("short"), 8, &digest).is_err());
        assert!(save_download(&bytes[..], &stage.path().join("long"), 6, &digest).is_err());
        assert!(
            save_download(&b"corrupt"[..], &stage.path().join("bad-hash"), 7, &digest).is_err()
        );
    }
}
