//! What is selected, for the tray of the window that picks files for another program
//! (`workspace_choose.rs`): the first few items with their pictures, how many there are and how
//! large they are together.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::Entry;
use arke_core::filetype::{FileKind, file_kind};
use gpui::{AnyElement, Context, ObjectFit, Pixels, RenderImage, div, img, prelude::*};

use super::Explorer;
use crate::media::MediaKey;
use crate::theme;

/// Side the pictures are loaded at, in pixels.
const PICTURE_PX: u32 = 96;

/// Pictures stacked in the tray when several files are selected.
pub(crate) const PICTURED: usize = 3;
/// More selected files than this show as a count.
pub(crate) const NAMED: usize = 12;

/// The selected files (or folders) of a list.
#[derive(Default)]
pub(crate) struct Chosen {
    /// The first [`NAMED`], the first [`PICTURED`] of them with their pictures.
    pub(crate) first: Vec<ChosenItem>,
    pub(crate) count: usize,
    /// Of files; folders count as nothing.
    pub(crate) bytes: u64,
    /// Selected, but not what is wanted: folders where files are, and the other way round.
    pub(crate) others: usize,
}

pub(crate) struct ChosenItem {
    pub(crate) path: PathBuf,
    pub(crate) entry: Entry,
    picture: Option<Arc<RenderImage>>,
}

impl ChosenItem {
    /// The item's picture in a square of `side`: a photo fills it, an icon stands in it.
    pub(crate) fn draw(&self, side: Pixels, cx: &gpui::App) -> AnyElement {
        if self.entry.is_dir_like() {
            return crate::folder_look::shown(&self.path, cx).draw(side * 0.8);
        }
        let kind = file_kind(&self.entry);
        match &self.picture {
            Some(image) if matches!(kind, FileKind::Image | FileKind::Video) => {
                img(Arc::clone(image))
                    .size(side)
                    .flex_none()
                    .rounded(theme::r_8())
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            }
            Some(image) => div()
                .size(side)
                .p(theme::s_4())
                .child(img(Arc::clone(image)).size_full().object_fit(ObjectFit::Contain))
                .into_any_element(),
            None => super::kind_icon_for_extension(kind, self.entry.extension(), side * 0.8),
        }
    }
}

impl Explorer {
    /// The selected ones of `entries`, the list on screen, in its order. Looks no further than
    /// the last of them, and a single one is mostly under the cursor.
    pub(super) fn selected_among<'a>(
        &'a self,
        entries: &'a [Entry],
    ) -> impl Iterator<Item = &'a Entry> {
        let count = self.selection.len();
        // The cursor can be elsewhere after Ctrl+click or sorting.
        let single = self
            .cursor
            .filter(|_| count == 1)
            .and_then(|ix| entries.get(ix))
            .filter(|e| self.selection.contains(&e.name));
        single
            .map_or(entries, std::slice::from_ref)
            .iter()
            .filter(|e| self.selection.contains(&e.name))
            .take(count)
    }

    /// The selected folders, or the files. Asks for the pictures that aren't loaded; the pane
    /// draws again when they are.
    pub(crate) fn chosen(&self, folders: bool, cx: &mut Context<Self>) -> Chosen {
        let mut chosen = Chosen::default();
        let mut add = |dir: &Path, name: &str, entry: &Entry| {
            if entry.is_dir_like() != folders {
                chosen.others += 1;
                return;
            }
            chosen.count += 1;
            chosen.bytes += if folders { 0 } else { entry.size };
            if chosen.first.len() < NAMED {
                chosen.first.push(ChosenItem {
                    path: dir.join(name),
                    entry: entry.clone(),
                    picture: None,
                });
            }
        };
        if self.search_mode {
            if let Some((hit, results)) =
                self.search_hit(self.search_cursor).zip(self.search_results.as_ref())
            {
                add(&results.root, &hit.rel, &hit.entry);
            }
        } else if let (Some(model), Some(view)) = (self.model.as_ref(), self.view()) {
            for entry in self.selected_among(&view) {
                add(&model.path, &entry.name, entry);
            }
        }
        let mut keys = Vec::new();
        for item in chosen.first.iter_mut().take(PICTURED) {
            let allowed = item.path.parent().is_some_and(|dir| self.media_ok(dir, cx));
            let key = allowed
                .then(|| MediaKey::at(item.path.clone(), &item.entry, Some(PICTURE_PX)))
                .flatten();
            if let Some(key) = key {
                item.picture = self.media.read(cx).get_or_nearby(&key);
                keys.push(key);
            }
        }
        // Quick Look asks for its own row of photos in the same place.
        if !self.quick_look {
            let owner = cx.entity_id();
            self.media.update(cx, |store, _| store.want_filmstrip(owner, keys));
        }
        chosen
    }
}
