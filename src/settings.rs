use crate::clock::Day;
use serde::{Deserialize, Serialize};
use std::{error::Error, fs, io, path::Path};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Size {
    #[default]
    Small,
    Medium,
    Large,
}

impl Size {
    pub fn scale(self) -> f64 {
        match self {
            Self::Small => 0.75,
            Self::Medium => 1.0,
            Self::Large => 1.25,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    #[default]
    Free,
    Follow,
    Stay,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    pub paused: bool,
    pub hidden: bool,
    pub size: Size,
    pub activity: Activity,
    pub current_screen_only: bool,
    pub hide_fullscreen: bool,
    pub start_at_login: bool,
    /// Watch only: clicks on the pet reach the app below. Off at every launch, never saved.
    #[serde(skip)]
    pub click_through: bool,
    /// The local day the pet last waved good morning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeted: Option<Day>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            paused: false,
            hidden: false,
            size: Size::default(),
            activity: Activity::Free,
            current_screen_only: false,
            hide_fullscreen: true,
            start_at_login: false,
            click_through: false,
            greeted: None,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        match fs::read_to_string(path) {
            Ok(contents) => Ok(toml::from_str(&contents)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(self, path: &Path) -> Result<(), Box<dyn Error>> {
        replace_file(path, toml::to_string(&self)?.as_bytes())?;
        Ok(())
    }
}

pub fn replace_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, contents)?;
    let result = fs::rename(&temporary, path);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_supply_defaults_for_omitted_fields() {
        assert_eq!(Settings::default().size, Size::Small);
        assert_eq!(toml::from_str::<Settings>("").unwrap().size, Size::Small);
        assert_eq!(
            toml::from_str::<Settings>("size = 'medium'").unwrap().size,
            Size::Medium
        );
        let original = Settings {
            size: Size::Large,
            activity: Activity::Follow,
            start_at_login: true,
            ..Settings::default()
        };
        assert_eq!(
            toml::from_str::<Settings>(&toml::to_string(&original).unwrap()).unwrap(),
            original
        );
        assert_eq!(
            toml::from_str::<Settings>("hide-fullscreen = false").unwrap(),
            Settings {
                hide_fullscreen: false,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn the_greeting_day_is_kept_as_a_date_and_left_out_until_there_is_one() {
        assert!(
            !toml::to_string(&Settings::default())
                .unwrap()
                .contains("greeted")
        );
        let greeted = Settings {
            greeted: Day::new(2026, 12, 9),
            ..Settings::default()
        };
        let saved = toml::to_string(&greeted).unwrap();
        assert!(saved.contains("greeted = \"2026-12-09\""), "{saved}");
        assert_eq!(toml::from_str::<Settings>(&saved).unwrap(), greeted);
        // A day that cannot be read makes the whole file unreadable, as for other fields.
        assert!(toml::from_str::<Settings>("greeted = \"yesterday\"").is_err());
    }

    #[test]
    fn click_through_is_off_by_default_and_never_saved_or_restored() {
        assert!(!Settings::default().click_through);
        let watching = Settings {
            click_through: true,
            paused: true,
            ..Settings::default()
        };
        let saved = toml::to_string(&watching).unwrap();
        assert!(!saved.contains("click"));
        let restored = toml::from_str::<Settings>(&saved).unwrap();
        assert!(!restored.click_through && restored.paused);
        // A hand-edited file cannot start the pet in click-through either.
        assert!(
            !toml::from_str::<Settings>("click-through = true")
                .unwrap()
                .click_through
        );
    }
}
