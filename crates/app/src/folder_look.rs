//! The color and symbol someone gives a folder in the sidebar, so their own folders tell apart.
//! Kept in Gho's settings only: the folder itself and Windows' icon for it are never changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use gpui::{AnyElement, App, Div, Image, ImageFormat, Pixels, Rgba, Stateful, prelude::*, svg};
use serde::{Deserialize, Serialize};

use crate::assets::Icon;
use crate::theme;

/// Looks by [`crate::place_names::key`].
pub(crate) type Looks = BTreeMap<String, FolderLook>;

/// Colors picked for Desktop, Downloads and the like. They keep their own icon, and a place that
/// isn't listed keeps its own color too. By kind, so a moved Desktop keeps its color.
pub(crate) type PlaceColors = BTreeMap<crate::shell::KnownFolder, Color>;

// A color or symbol from a newer version reads as the default one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Color {
    Red,
    Pink,
    Purple,
    Blue,
    Teal,
    Green,
    Gray,
    #[default]
    #[serde(other)]
    Yellow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Symbol {
    Star,
    Heart,
    Game,
    Code,
    Work,
    Book,
    Rocket,
    #[default]
    #[serde(other)]
    Folder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FolderLook {
    pub(crate) color: Color,
    pub(crate) symbol: Symbol,
}

impl Color {
    pub(crate) const ALL: [Self; 8] = [
        Self::Yellow,
        Self::Red,
        Self::Pink,
        Self::Purple,
        Self::Blue,
        Self::Teal,
        Self::Green,
        Self::Gray,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Yellow => "sidebar.color_yellow",
            Self::Red => "sidebar.color_red",
            Self::Pink => "sidebar.color_pink",
            Self::Purple => "sidebar.color_purple",
            Self::Blue => "sidebar.color_blue",
            Self::Teal => "sidebar.color_teal",
            Self::Green => "sidebar.color_green",
            Self::Gray => "sidebar.color_gray",
        }
    }

    /// The back and the front of the folder artwork, like the yellow one.
    const fn folder(self) -> (u32, u32) {
        match self {
            Self::Yellow => (0xFFA000, 0xFFCA28),
            Self::Red => (0xD32F2F, 0xEF5350),
            Self::Pink => (0xC2185B, 0xEC5C95),
            Self::Purple => (0x7B1FA2, 0xAB5FC4),
            Self::Blue => (0x1976D2, 0x42A5F5),
            Self::Teal => (0x00796B, 0x26A69A),
            Self::Green => (0x388E3C, 0x66BB6A),
            Self::Gray => (0x546E7A, 0x90A4AE),
        }
    }

    /// The folder's own color, for the color dots in the menu.
    pub(crate) fn dot(self) -> Rgba {
        gpui::rgb(self.folder().1)
    }

    /// The color for a symbol: it reads in the light and the dark themes.
    pub(crate) fn line(self) -> Rgba {
        let (hue, chroma) = self.tone();
        theme::look_color(hue, chroma)
    }

    /// Hue, and how much of the theme's chroma.
    pub(crate) const fn tone(self) -> (f32, f32) {
        match self {
            Self::Yellow => (80., 1.),
            Self::Red => (25., 1.),
            Self::Pink => (355., 1.),
            Self::Purple => (305., 1.),
            Self::Blue => (250., 1.),
            Self::Teal => (185., 1.),
            Self::Green => (145., 1.),
            Self::Gray => (250., 0.2),
        }
    }

    fn art(self) -> Arc<Image> {
        static ART: LazyLock<Vec<Arc<Image>>> = LazyLock::new(|| {
            let plain = include_str!("../assets/file-icons/folder.svg");
            let svg = |color: Color| {
                let (back, front) = color.folder();
                (format!("#{back:06X}"), format!("#{front:06X}"))
            };
            let (back, front) = svg(Color::Yellow);
            Color::ALL
                .iter()
                .map(|color| {
                    let (new_back, new_front) = svg(*color);
                    let art = plain.replace(&back, &new_back).replace(&front, &new_front);
                    Arc::new(Image::from_bytes(ImageFormat::Svg, art.into_bytes()))
                })
                .collect()
        });
        let at = Self::ALL.iter().position(|color| *color == self).unwrap_or(0);
        Arc::clone(&ART[at])
    }
}

impl Symbol {
    pub(crate) const ALL: [Self; 8] = [
        Self::Folder,
        Self::Star,
        Self::Heart,
        Self::Game,
        Self::Code,
        Self::Work,
        Self::Book,
        Self::Rocket,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Folder => "sidebar.symbol_folder",
            Self::Star => "sidebar.symbol_star",
            Self::Heart => "sidebar.symbol_heart",
            Self::Game => "sidebar.symbol_game",
            Self::Code => "sidebar.symbol_code",
            Self::Work => "sidebar.symbol_work",
            Self::Book => "sidebar.symbol_book",
            Self::Rocket => "sidebar.symbol_rocket",
        }
    }

    const fn icon(self) -> Option<Icon> {
        Some(match self {
            Self::Folder => return None,
            Self::Star => Icon::SymStar,
            Self::Heart => Icon::SymHeart,
            Self::Game => Icon::SymGame,
            Self::Code => Icon::SymCode,
            Self::Work => Icon::SymWork,
            Self::Book => Icon::SymBook,
            Self::Rocket => Icon::SymRocket,
        })
    }
}

impl FolderLook {
    pub(crate) fn draw(self, size: Pixels) -> AnyElement {
        match self.symbol.icon() {
            Some(icon) => svg()
                .path(icon.path())
                .size(size)
                .flex_none()
                .text_color(self.color.line())
                .into_any_element(),
            None => crate::explorer::file_art_image(self.color.art(), size),
        }
    }

    /// Like [`Self::draw`], in a button: the symbol moves once when the button is pointed at.
    pub(crate) fn place(self, button: Stateful<Div>, size: Pixels) -> Stateful<Div> {
        if !crate::motion::enabled() {
            return button.child(self.draw(size));
        }
        match self.symbol.icon() {
            Some(icon) => crate::icon_motion::attach(button, icon, size, self.color.line(), None),
            None => {
                let (back, front) = self.color.folder();
                crate::icon_motion::folder(button, size, (gpui::rgb(back), gpui::rgb(front)))
            }
        }
    }
}

/// The look of `path`; the plain yellow folder unless it was given one.
pub(crate) fn of(looks: &Looks, path: &Path) -> FolderLook {
    if looks.is_empty() {
        return FolderLook::default();
    }
    looks.get(&crate::place_names::key(path)).copied().unwrap_or_default()
}

/// The look of `path` in the settings, wherever Gho draws this folder as a place.
pub(crate) fn shown(path: &Path, cx: &App) -> FolderLook {
    crate::settings::SettingsStore::try_global(cx)
        .map(|store| of(&store.read(cx).settings.folder_looks, path))
        .unwrap_or_default()
}

pub(crate) fn set(looks: &mut Looks, path: &Path, look: FolderLook) {
    let key = crate::place_names::key(path);
    if look == FolderLook::default() {
        looks.remove(&key);
    } else {
        looks.insert(key, look);
    }
}

/// Folders renamed or moved in Gho, old path first: they and the folders in them keep their look.
pub(crate) fn follow(looks: &mut Looks, moves: &[(PathBuf, PathBuf)]) -> bool {
    let mut changed = false;
    for (old, new) in moves {
        let (old, new) = (crate::place_names::key(old), crate::place_names::key(new));
        let moved: Vec<(String, String)> = looks
            .keys()
            .filter_map(|key| {
                let rest = key.strip_prefix(&old)?;
                (rest.is_empty() || rest.starts_with('\\')).then(|| (key.clone(), format!("{new}{rest}")))
            })
            .collect();
        for (was, now) in moved {
            if let Some(look) = looks.remove(&was) {
                looks.insert(now, look);
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_keeps_its_look_when_it_moves_and_the_plain_one_is_not_stored() {
        let look = FolderLook { color: Color::Blue, symbol: Symbol::Game };
        let mut looks = Looks::new();
        set(&mut looks, Path::new(r"C:\GAMES"), look);
        set(&mut looks, Path::new(r"C:\GAMES\Git"), look);
        set(&mut looks, Path::new(r"C:\GAMES 2"), look);
        assert_eq!(of(&looks, Path::new(r"c:\games\")), look);
        assert!(follow(&mut looks, &[(r"C:\GAMES".into(), r"D:\Play".into())]));
        assert_eq!(looks.keys().collect::<Vec<_>>(), [r"c:\games 2", r"d:\play", r"d:\play\git"]);
        assert!(!follow(&mut looks, &[(r"C:\x".into(), r"C:\y".into())]));
        set(&mut looks, Path::new(r"D:\Play"), FolderLook::default());
        assert_eq!(looks.len(), 2);
    }

    #[test]
    fn looks_from_a_newer_version_read_as_the_plain_folder() {
        let read = |json: &str| serde_json::from_str::<FolderLook>(json).unwrap();
        assert_eq!(read(r#"{"color":"plaid","symbol":"yacht"}"#), FolderLook::default());
        assert_eq!(read(r#"{"color":"blue"}"#).color, Color::Blue);
        for color in Color::ALL {
            for symbol in Symbol::ALL {
                let look = FolderLook { color, symbol };
                assert_eq!(read(&serde_json::to_string(&look).unwrap()), look);
            }
        }
    }

    #[test]
    fn every_color_changes_the_whole_folder() {
        let plain = include_str!("../assets/file-icons/folder.svg");
        let (back, front) = Color::Yellow.folder();
        assert!([back, front].iter().all(|c| plain.contains(&format!("#{c:06X}"))));
        let mut art: Vec<Vec<u8>> = Color::ALL.map(|c| c.art().bytes().to_vec()).to_vec();
        art.sort();
        art.dedup();
        assert_eq!(art.len(), Color::ALL.len());
    }
}
