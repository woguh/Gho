//! Where the pinned Windows commands sit in the main menu, and dragging one to another place.
//!
//! A command's place is remembered by the Gho rows around it ("after Copy path"), nearest first,
//! because menus differ: the one for a ZIP has rows the one for a folder doesn't. Where none of
//! them is in the menu, and for a command never moved, the place is right above "More options".

use std::collections::BTreeMap;

use gpui::{
    AppContext as _, Context, CursorStyle, DragMoveEvent, InteractiveElement as _, MouseButton,
    MouseUpEvent, Pixels, Render, StatefulInteractiveElement as _, Window, div,
};

use super::{ContextMenu, MenuCommand, MenuEntry, MenuItem, coming_row, find_pinned, remember_pin};
use crate::assets::Icon;
use crate::explorer::Explorer;
use crate::settings::SettingsStore;

/// For each moved command (pin key), the Gho rows it was dropped between: `after:` or `before:`
/// and a [`place_key`], nearest first.
pub(crate) type PinPlaces = BTreeMap<String, Vec<String>>;

/// A pinned command being dragged in the menu of `view`.
pub(super) struct DraggedMenuPin {
    view: gpui::EntityId,
}

/// The dragged row itself moves, so nothing follows the pointer.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
    }
}

pub(super) struct PinDrag {
    pub(super) key: String,
    /// All pinned commands, in the order this drag gives them so far.
    order: Vec<String>,
}

/// The name a Gho row has in [`PinPlaces`]. It is saved, so it must not depend on the language;
/// renaming a [`MenuCommand`] only sends the commands beside it back to their first place.
fn place_key(entry: &MenuEntry) -> Option<String> {
    match entry {
        MenuEntry::Item(item) => Some(command_place(item.command)),
        // Takes the place of that row once Windows has answered.
        MenuEntry::Submenu {
            glyph: Some(Icon::OpenWith),
            ..
        } => Some(command_place(MenuCommand::ChooseApp)),
        MenuEntry::Submenu { shell: true, .. } => Some(command_place(MenuCommand::MoreOptions)),
        MenuEntry::Submenu { glyph, .. } => glyph.map(|g| format!("{g:?}")),
        MenuEntry::Actions(_) | MenuEntry::Separator => None,
    }
}

pub(crate) fn command_place(command: MenuCommand) -> String {
    format!("{command:?}")
}

fn pinned_key(entry: &MenuEntry) -> Option<&str> {
    match entry {
        MenuEntry::Item(item) => item.pin.as_deref(),
        _ => None,
    }
}

/// Before which of Gho's `rows` a command goes: the first of its `anchors` found there, or
/// `default`.
pub(crate) fn place_among(
    rows: &[Option<String>],
    anchors: Option<&Vec<String>>,
    default: usize,
) -> usize {
    anchors
        .into_iter()
        .flatten()
        .find_map(|anchor| {
            let (side, name) = anchor.split_once(':')?;
            let at = rows.iter().position(|r| r.as_deref() == Some(name))?;
            Some(at + usize::from(side == "after"))
        })
        .unwrap_or(default)
}

/// Where the row at `from` belongs with the pointer at `y`, given the middle of every row: past
/// each row whose middle the pointer has crossed. Not above `first`.
fn slide(from: usize, y: f32, middles: &[f32], first: usize) -> usize {
    let mut to = from;
    while middles.get(to + 1).is_some_and(|middle| y > *middle) {
        to += 1;
    }
    if to == from {
        while to > first && y < middles[to - 1] {
            to -= 1;
        }
    }
    to
}

impl ContextMenu {
    /// Places the pinned Windows commands among Gho's own rows, in pin order where several share
    /// a place, skipping ones not in this menu. Previously placed rows are removed first, so
    /// calling again after a change is enough. Open submenus and the highlighted row move along.
    pub(super) fn sync_pinned(&mut self, pinned: &[String]) {
        let Some(slot) = self.shell_slot else {
            return;
        };
        let dragged = self.pin_drag.as_ref().map(|drag| drag.order.clone());
        let pinned = dragged.as_deref().unwrap_or(pinned);
        let whole_in = self.shell_session.is_some() && !self.whole_partial;
        let mut found: Vec<(&String, MenuItem)> = Vec::new();
        if matches!(self.entries.get(slot), Some(MenuEntry::Submenu { .. })) {
            // From the whole Windows menu once it's in, until then from the sources read on
            // their own, and for the ones known to be coming, their row ahead of them.
            for key in pinned {
                if let Some(item) = self.find_windows(key).or_else(|| {
                    self.parts
                        .iter()
                        .find_map(|(_, entries)| find_pinned(entries, key))
                }) {
                    remember_pin(key, item);
                    found.push((key, item.clone()));
                } else if !whole_in
                    && let Some(ix) = self.coming.iter().position(|k| k == key)
                    && let Some(row) = coming_row(key, ix)
                {
                    found.push((key, row));
                }
            }
        }

        // Every old row by what it is: one of Gho's own, by number, or a pinned command.
        let mut base: Vec<MenuEntry> = Vec::with_capacity(self.entries.len());
        let was: Vec<Result<usize, String>> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|entry| match pinned_key(&entry) {
                Some(key) => Err(key.to_owned()),
                None => {
                    base.push(entry);
                    Ok(base.len() - 1)
                }
            })
            .collect();
        let Some(Ok(more)) = was.get(slot).cloned() else {
            self.entries = base;
            return;
        };
        let names: Vec<Option<String>> = base.iter().map(place_key).collect();
        let first = usize::from(matches!(base.first(), Some(MenuEntry::Actions(_))));
        let mut placed: Vec<(usize, MenuItem)> = found
            .into_iter()
            .map(|(key, item)| {
                let at = place_among(&names, self.pin_places.get(key), more);
                (at.max(first), item)
            })
            .collect();
        // Stable: pin order where several share a place.
        placed.sort_by_key(|(at, _)| *at);

        let mut placed = placed.into_iter().peekable();
        let mut base_at = Vec::with_capacity(base.len());
        for (ix, entry) in base.into_iter().enumerate() {
            while let Some((_, item)) = placed.next_if(|(at, _)| *at == ix) {
                self.entries.push(MenuEntry::Item(item));
            }
            base_at.push(self.entries.len());
            self.entries.push(entry);
        }
        self.entries
            .extend(placed.map(|(_, item)| MenuEntry::Item(item)));

        let entries = &self.entries;
        let shift = |ix: usize| match was.get(ix) {
            Some(Ok(own)) => base_at[*own],
            // A pinned command that is gone leaves its highlight to the next row of Gho's.
            Some(Err(key)) => entries
                .iter()
                .position(|e| pinned_key(e) == Some(key))
                .or_else(|| {
                    was[ix..]
                        .iter()
                        .find_map(|w| w.as_ref().ok().map(|own| base_at[*own]))
                })
                .unwrap_or(base_at[more]),
            None => ix,
        };
        if let Some(first) = self.open.first_mut() {
            *first = shift(*first);
        }
        if self.open.is_empty() {
            self.highlighted = self.highlighted.map(shift);
        }
        self.shell_slot = Some(base_at[more]);
    }

    /// Whether `entry` is the command being dragged.
    pub(super) fn is_dragged(&self, entry: &MenuEntry) -> bool {
        self.pin_drag
            .as_ref()
            .is_some_and(|drag| pinned_key(entry) == Some(&drag.key))
    }

    /// The pointer is at height `y` while a pinned command is dragged: its row goes there.
    /// Returns whether it moved.
    fn drag_pin_to(&mut self, y: Pixels) -> bool {
        // Rows are measured as they are drawn: after a move, not before the next frame.
        if self.pin_drag.is_none() || self.geometry.borrow().stale {
            return false;
        }
        let Some(from) = self.entries.iter().position(|e| self.is_dragged(e)) else {
            return false;
        };
        let scroll = self.scroll(0);
        let scrolled = scroll.offset().y;
        let middles: Option<Vec<f32>> = (0..self.entries.len())
            .map(|ix| {
                let bounds = scroll.bounds_for_item(ix)?;
                Some(f32::from(bounds.center().y + scrolled))
            })
            .collect();
        let Some(middles) = middles else {
            return false;
        };
        let first = usize::from(matches!(self.entries.first(), Some(MenuEntry::Actions(_))));
        let to = slide(from, f32::from(y), &middles, first);
        if to == from {
            return false;
        }
        self.move_pin(from, to);
        self.geometry.borrow_mut().stale = true;
        true
    }

    /// Moves the pinned row `from` to `to`, and notes what is around it there as its place.
    fn move_pin(&mut self, from: usize, to: usize) {
        let row = self.entries.remove(from);
        self.entries.insert(to, row);
        // "More options" by number: Windows' lifted "Open with" is a submenu of its rows too.
        self.shell_slot = self.shell_slot.map(|slot| {
            let slot = slot - usize::from(from < slot);
            slot + usize::from(to <= slot)
        });
        let Some(drag) = self.pin_drag.as_mut() else {
            return;
        };

        // The rows of the same group, nearest first; the group ends at a separator.
        let group = |rows: &mut dyn Iterator<Item = &MenuEntry>, side: &str| -> Vec<String> {
            rows.filter(|e| pinned_key(e).is_none())
                .map_while(place_key)
                .map(|name| format!("{side}:{name}"))
                .collect()
        };
        let above = group(&mut self.entries[..to].iter().rev(), "after");
        let below = group(&mut self.entries[to + 1..].iter(), "before");
        let mut anchors = Vec::with_capacity(above.len() + below.len());
        let (mut above, mut below) = (above.into_iter(), below.into_iter());
        loop {
            let (a, b) = (above.next(), below.next());
            if a.is_none() && b.is_none() {
                break;
            }
            anchors.extend(a.into_iter().chain(b));
        }
        let more = format!("before:{}", command_place(MenuCommand::MoreOptions));
        if anchors.first() == Some(&more) {
            // Where it is without having been moved.
            self.pin_places.remove(&drag.key);
        } else {
            self.pin_places.insert(drag.key.clone(), anchors);
        }

        // Beside other pinned commands, the order among them counts too.
        let next = self.entries.get(to + 1).and_then(pinned_key);
        let before = to
            .checked_sub(1)
            .and_then(|ix| pinned_key(&self.entries[ix]));
        if let Some(old) = drag.order.iter().position(|k| *k == drag.key)
            && let Some(beside) = next.or(before)
        {
            let key = drag.order.remove(old);
            let at = drag
                .order
                .iter()
                .position(|k| k == beside)
                .map_or(old, |at| at + usize::from(next.is_none()));
            drag.order.insert(at, key);
        }
        self.sync_pinned(&[]);
    }
}

impl Explorer {
    /// Lets a pinned command's row in the main menu be dragged to another place.
    pub(super) fn draggable_pin(
        row: gpui::Stateful<gpui::Div>,
        key: String,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let view = cx.entity().downgrade();
        row.on_drag(
            DraggedMenuPin {
                view: cx.entity_id(),
            },
            move |_, _, _, cx| {
                let key = key.clone();
                let _ = view.update(cx, |this, cx| this.start_pin_drag(key, cx));
                cx.new(|_| NoGhost)
            },
        )
    }

    /// Follows a dragged command over the top level's `list` of rows, and keeps its place on
    /// release, wherever the pointer is then.
    pub(super) fn follow_pin_drag(
        list: gpui::Stateful<gpui::Div>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        list.on_drag_move(
            cx.listener(|this, e: &DragMoveEvent<DraggedMenuPin>, window, cx| {
                if e.drag(cx).view != cx.entity_id() {
                    return;
                }
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                if let Some(menu) = this.context_menu.as_mut()
                    && menu.drag_pin_to(e.event.position.y)
                {
                    menu.group.refresh(cx);
                    cx.notify();
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_pin_drag(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_pin_drag(cx)),
        )
    }

    fn start_pin_drag(&mut self, key: String, cx: &mut Context<Self>) {
        let order = SettingsStore::global(cx)
            .read(cx)
            .settings
            .menu_pinned
            .clone();
        if let Some(menu) = self.context_menu.as_mut() {
            menu.open.clear();
            menu.highlighted = None;
            menu.hover_task = None;
            menu.pin_drag = Some(PinDrag { key, order });
            menu.group.refresh(cx);
            cx.notify();
        }
    }

    /// The dragged command was let go: it stays where it is, in every menu from now on.
    fn end_pin_drag(&mut self, cx: &mut Context<Self>) {
        // Esc ended the drag before the button came up.
        if !cx.has_active_drag() {
            self.drop_stale_pin_drag(cx);
            return;
        }
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        let Some(PinDrag { key, order }) = menu.pin_drag.take() else {
            return;
        };
        let place = menu.pin_places.get(&key).cloned();
        menu.group.refresh(cx);
        SettingsStore::global(cx).update(cx, |store, cx| {
            if store.settings.menu_pinned == order
                && store.settings.menu_pin_places.get(&key) == place.as_ref()
            {
                return;
            }
            store.update(
                |s| {
                    s.menu_pinned = order;
                    match place {
                        Some(place) => s.menu_pin_places.insert(key, place),
                        None => s.menu_pin_places.remove(&key),
                    };
                },
                cx,
            );
        });
        cx.notify();
    }

    /// A drag that ended without a release (Esc): the command goes back to where it was.
    pub(super) fn drop_stale_pin_drag(&mut self, cx: &mut Context<Self>) {
        if cx.has_active_drag() {
            return;
        }
        let Some(menu) = self.context_menu.as_mut().filter(|m| m.pin_drag.is_some()) else {
            return;
        };
        let settings = &SettingsStore::global(cx).read(cx).settings;
        menu.pin_drag = None;
        menu.pin_places.clone_from(&settings.menu_pin_places);
        menu.sync_pinned(&settings.menu_pinned);
        menu.group.refresh(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_row_passes_the_rows_whose_middle_was_crossed() {
        let middles = [20., 50., 80., 110.];
        assert_eq!(slide(1, 50., &middles, 1), 1);
        assert_eq!(slide(1, 79., &middles, 1), 1);
        assert_eq!(slide(1, 81., &middles, 1), 2);
        assert_eq!(slide(1, 500., &middles, 1), 3);
        assert_eq!(slide(3, 49., &middles, 1), 1);
        // Never above the strip of buttons.
        assert_eq!(slide(3, -100., &middles, 1), 1);
        assert_eq!(slide(3, -100., &middles, 0), 0);
    }

    #[test]
    fn the_nearest_row_in_the_menu_decides_the_place() {
        let rows =
            ["Open", "", "CopyPath", "MoreOptions"].map(|r| (!r.is_empty()).then(|| r.to_owned()));
        let at = |anchors: &[&str]| {
            let anchors = anchors.iter().map(ToString::to_string).collect();
            place_among(&rows, Some(&anchors), 3)
        };
        assert_eq!(at(&["after:Open"]), 1);
        assert_eq!(at(&["after:Compress", "before:CopyPath"]), 2);
        assert_eq!(at(&["after:Compress"]), 3);
        assert_eq!(at(&["nonsense"]), 3);
        assert_eq!(place_among(&rows, None, 3), 3);
    }
}
