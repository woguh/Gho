//! What "More options" shows of the Windows menu, and in which order.
//!
//! Windows lists its commands in the order programs registered them, each between separators of
//! its own, and draws a picture for about half of them. Gho sorts them into three groups: what
//! can be done with the item itself (edit, print, rotate), what installed programs add, and what
//! Windows offers for passing it on (share, send to, earlier versions). Commands Gho's own menu
//! has are left out (`without_duplicates`), and Windows' "Open with" moves up into the main menu.

use std::sync::Arc;

use gpui::RenderImage;

use super::{ContextMenu, MenuCommand, MenuEntry, MenuItem, find_pinned};
use crate::assets::Icon;
use crate::shell::ShellMenuEntry;
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    /// Done with the item itself.
    Item,
    /// Added by an installed program.
    Program,
    /// Windows' own ways to pass it on or look after it.
    Windows,
}

fn group_of(entry: &ShellMenuEntry) -> Group {
    match entry {
        ShellMenuEntry::Item {
            verb: Some(verb), ..
        } => match verb.to_ascii_lowercase().as_str() {
            "edit" | "print" | "runas" | "runasuser" | "rotate90" | "rotate270"
            | "setdesktopwallpaper" | "troubleshoot" => Group::Item,
            "windows.modernshare" | "previousversions" => Group::Windows,
            _ => Group::Program,
        },
        ShellMenuEntry::Submenu { label, .. } => match submenu_glyph(label) {
            Some(Icon::Plus) => Group::Item,
            Some(_) => Group::Windows,
            None => Group::Program,
        },
        _ => Group::Program,
    }
}

/// The entries by group, in Windows' order within each, with one separator between groups.
pub(super) fn arrange(entries: Vec<ShellMenuEntry>) -> Vec<ShellMenuEntry> {
    let mut groups: [Vec<ShellMenuEntry>; 3] = Default::default();
    for entry in entries {
        if !matches!(entry, ShellMenuEntry::Separator) {
            groups[group_of(&entry) as usize].push(entry);
        }
    }
    let mut out = Vec::new();
    for group in groups {
        if !out.is_empty() && !group.is_empty() {
            out.push(ShellMenuEntry::Separator);
        }
        out.extend(group);
    }
    out
}

/// Gho's icon for a command Windows draws none for, by its canonical verb.
pub(super) fn verb_glyph(verb: &str) -> Option<Icon> {
    Some(match verb.to_ascii_lowercase().as_str() {
        "edit" => Icon::Rename,
        "print" => Icon::Print,
        "rotate90" => Icon::RotateRight,
        "rotate270" => Icon::RotateLeft,
        "setdesktopwallpaper" => Icon::Image,
        "troubleshoot" => Icon::Settings,
        "windows.modernshare" => Icon::Share,
        "previousversions" => Icon::History,
        "openas" => Icon::OpenWith,
        _ => return None,
    })
}

/// Gho's icon for a submenu of Windows' own. Submenus have no verb, so these go by their English
/// names; in another language they keep their place among the programs, without an icon.
pub(super) fn submenu_glyph(label: &str) -> Option<Icon> {
    Some(match label {
        "New" => Icon::Plus,
        "Send to" => Icon::Send,
        "Give access to" => Icon::KfUser,
        "Include in library" => Icon::SymBook,
        _ => return None,
    })
}

/// A Windows icon made to show on the menu: one drawn in a single gray (Share's is black) takes
/// the color of Gho's own icons, any other stays as it is.
pub(super) fn icon_image(mut t: arke_core::thumbs::Thumbnail) -> Option<Arc<RenderImage>> {
    if single_gray(&t.rgba) {
        let color = theme::text_muted();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "color parts are between 0 and 1"
        )]
        let byte = |part: f32| (part * 255.).round() as u8;
        for p in t.rgba.as_chunks_mut::<4>().0 {
            let seen = f32::from(p[3]) / 255.;
            *p = [
                byte(color.r),
                byte(color.g),
                byte(color.b),
                byte(color.a * seen),
            ];
        }
    }
    crate::media::to_render_image(t)
}

/// Whether the visible pixels all have about the same gray.
pub(super) fn single_gray(rgba: &[u8]) -> bool {
    /// Fainter pixels are an edge fading out; their color doesn't show.
    const VISIBLE: u8 = 40;
    let (mut darkest, mut lightest) = (u8::MAX, 0);
    for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
        if a <= VISIBLE {
            continue;
        }
        let (low, high) = (r.min(g).min(b), r.max(g).max(b));
        if high - low > 12 {
            return false;
        }
        darkest = darkest.min(low);
        lightest = lightest.max(high);
    }
    darkest <= lightest && lightest - darkest <= 48
}

/// Takes Windows' "Open with" out of `entries`: the submenu with "Choose another app" in it. One
/// still to be filled can't be told apart and stays.
fn take_open_with(entries: &mut Vec<ShellMenuEntry>) -> Option<ShellMenuEntry> {
    let at = entries.iter().position(|e| match e {
        ShellMenuEntry::Submenu { children, .. } => children.iter().any(|c| {
            matches!(c, ShellMenuEntry::Item { verb: Some(v), .. } if v.eq_ignore_ascii_case("openas"))
        }),
        _ => false,
    })?;
    Some(entries.remove(at))
}

/// Whether `item` is one of Gho's own rows kept at the end of "More options".
pub(super) const fn own_row(item: &MenuItem) -> bool {
    matches!(
        item.command,
        MenuCommand::RevealInExplorer
            | MenuCommand::CreateShortcut
            | MenuCommand::CopyRelativePath
    )
}

impl ContextMenu {
    /// Puts Windows' "Open with" in place of the row that only opens the "Open with" dialog: the
    /// programs are then one step away, and the dialog is the list's last item.
    pub(super) fn lift_open_with(&mut self, shell: &mut Vec<ShellMenuEntry>) {
        let Some(row) = self.entries.iter_mut().find(
            |e| matches!(e, MenuEntry::Item(i) if matches!(i.command, MenuCommand::ChooseApp)),
        ) else {
            return;
        };
        if let Some(list) = take_open_with(shell) {
            *row = MenuEntry::from_shell_in(list, &[], None);
            if let MenuEntry::Submenu { glyph, icon, .. } = row {
                *glyph = Some(Icon::OpenWith);
                *icon = None;
            }
        }
    }

    /// The Windows command with pin key `key`, in "More options" or the lifted "Open with".
    pub(super) fn find_windows(&self, key: &str) -> Option<&MenuItem> {
        self.entries.iter().find_map(|e| match e {
            MenuEntry::Submenu {
                children,
                shell: true,
                ..
            } => find_pinned(children, key),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, verb: Option<&str>) -> ShellMenuEntry {
        ShellMenuEntry::Item {
            id: 1,
            verb: verb.map(Into::into),
            label: label.into(),
            enabled: true,
            checked: false,
            default: false,
            icon: None,
        }
    }

    fn submenu(label: &str, children: Vec<ShellMenuEntry>) -> ShellMenuEntry {
        ShellMenuEntry::Submenu {
            label: label.into(),
            enabled: true,
            icon: None,
            children,
            lazy: None,
        }
    }

    fn names(entries: &[ShellMenuEntry]) -> Vec<&str> {
        entries
            .iter()
            .map(|e| match e {
                ShellMenuEntry::Item { label, .. } | ShellMenuEntry::Submenu { label, .. } => label,
                ShellMenuEntry::Separator => "—",
            })
            .collect()
    }

    #[test]
    fn windows_commands_are_grouped_by_what_they_are_for() {
        let arranged = arrange(vec![
            item("Edit", Some("Edit")),
            submenu("WinRAR", vec![item("Add to archive...", None)]),
            ShellMenuEntry::Separator,
            submenu("Give access to", vec![item("Specific people...", None)]),
            item("Scan with Malwarebytes", None),
            ShellMenuEntry::Separator,
            item("Share", Some("Windows.ModernShare")),
            item("Print", Some("print")),
            submenu("Send to", vec![item("Documents", None)]),
        ]);
        assert_eq!(
            names(&arranged),
            [
                "Edit",
                "Print",
                "—",
                "WinRAR",
                "Scan with Malwarebytes",
                "—",
                "Give access to",
                "Share",
                "Send to"
            ]
        );
        // An empty group leaves no separator behind.
        let one = arrange(vec![
            ShellMenuEntry::Separator,
            item("Share", Some("Windows.ModernShare")),
        ]);
        assert_eq!(names(&one), ["Share"]);
    }

    #[test]
    fn open_with_is_known_by_its_choose_another_app() {
        let mut entries = vec![
            submenu("WinRAR", vec![item("Add to archive...", None)]),
            submenu(
                "Öffnen mit",
                vec![
                    item("Editor", None),
                    item("Andere App auswählen", Some("openas")),
                ],
            ),
        ];
        let taken = take_open_with(&mut entries).expect("found in any language");
        assert_eq!(names(&[taken]), ["Öffnen mit"]);
        assert_eq!(names(&entries), ["WinRAR"]);
        assert!(take_open_with(&mut entries).is_none());
    }

    #[test]
    fn only_icons_in_one_gray_are_redrawn() {
        let black = [0, 0, 0, 255, 0, 0, 0, 120, 200, 30, 30, 5];
        assert!(single_gray(&black), "nearly unseen pixels don't count");
        assert!(!single_gray(&[0, 0, 0, 255, 255, 255, 255, 255]), "two tones");
        assert!(!single_gray(&[200, 30, 30, 255]), "a color");
        assert!(!single_gray(&[0, 0, 0, 0]), "nothing to see");
    }
}
