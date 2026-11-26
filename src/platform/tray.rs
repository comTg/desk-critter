use crate::settings::{Activity, Settings, Size};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
};

use super::AppResult;

#[derive(Clone, Copy)]
pub enum Command {
    Pause,
    Hide,
    Size(Size),
    Activity(Activity),
    CurrentScreen,
    Fullscreen,
    Login,
    Quit,
}

impl Command {
    pub fn update(self, settings: &mut Settings) {
        match self {
            Self::Pause => settings.paused = !settings.paused,
            Self::Hide => settings.hidden = !settings.hidden,
            Self::Size(size) => settings.size = size,
            Self::Activity(activity) => settings.activity = activity,
            Self::CurrentScreen => settings.current_screen_only = !settings.current_screen_only,
            Self::Fullscreen => settings.hide_fullscreen = !settings.hide_fullscreen,
            Self::Login => settings.start_at_login = !settings.start_at_login,
            Self::Quit => {}
        }
    }
}

pub struct Tray {
    pub menu: Menu,
    checks: Vec<(Command, CheckMenuItem)>,
    _icon: TrayIcon,
}

impl Tray {
    pub fn new(
        settings: Settings,
        emit: impl Fn(Command) + Send + Sync + 'static,
    ) -> AppResult<Self> {
        let menu = Menu::new();
        let sizes = Submenu::new("Size", true);
        let activities = Submenu::new("Behavior", true);
        let mut checks = Vec::new();
        for (command, label) in [
            (Command::Pause, "Pause"),
            (Command::Hide, "Hide"),
            (Command::Size(Size::Small), "Small"),
            (Command::Size(Size::Medium), "Medium"),
            (Command::Size(Size::Large), "Large"),
            (Command::Activity(Activity::Free), "Roam freely"),
            (Command::Activity(Activity::Follow), "Follow cursor"),
            (Command::Activity(Activity::Stay), "Stay put"),
            (Command::CurrentScreen, "Stay on current display"),
            (Command::Fullscreen, "Hide in full screen"),
            (Command::Login, "Start at login"),
        ] {
            let item = CheckMenuItem::new(label, true, false, None);
            match command {
                Command::Size(_) => sizes.append(&item)?,
                Command::Activity(_) => activities.append(&item)?,
                Command::CurrentScreen => {
                    menu.append_items(&[
                        &sizes,
                        &activities,
                        &PredefinedMenuItem::separator(),
                        &item,
                    ])?;
                }
                _ => menu.append(&item)?,
            }
            checks.push((command, item));
        }
        let quit = MenuItem::new("Quit Desk Critter", true, None);
        menu.append_items(&[&PredefinedMenuItem::separator(), &quit])?;
        let mut commands: Vec<_> = checks
            .iter()
            .map(|(command, item)| (item.id().clone(), *command))
            .collect();
        commands.push((quit.id().clone(), Command::Quit));
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some((_, command)) = commands.iter().find(|(id, _)| *id == event.id) {
                emit(*command);
            }
        }));
        let icon = Icon::from_rgba(
            include_bytes!("../../assets/icon/tray.rgba").to_vec(),
            32,
            32,
        )?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("Desk Critter")
            .with_menu(Box::new(menu.clone()))
            .with_icon(icon)
            .build()?;
        let tray = Self {
            menu,
            checks,
            _icon: tray,
        };
        tray.update(settings);
        Ok(tray)
    }

    pub fn update(&self, settings: Settings) {
        for (command, item) in &self.checks {
            item.set_checked(match command {
                Command::Pause => settings.paused,
                Command::Hide => settings.hidden,
                Command::Size(size) => settings.size == *size,
                Command::Activity(activity) => settings.activity == *activity,
                Command::CurrentScreen => settings.current_screen_only,
                Command::Fullscreen => settings.hide_fullscreen,
                Command::Login => settings.start_at_login,
                Command::Quit => false,
            });
        }
    }
}
