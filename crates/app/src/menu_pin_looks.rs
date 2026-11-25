use gpui::RenderImage;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

// These descriptions are scoped to the current run. Keep the live menu snappy without
// adding a cache file to Gho’s settings or retaining icons without a limit.
type Looks = VecDeque<(String, Arc<RenderImage>)>;
static ICONS: Mutex<Looks> = Mutex::new(VecDeque::new());

pub(crate) fn icon(key: &str) -> Option<Arc<RenderImage>> {
    ICONS
        .lock()
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, image)| image.clone())
}

pub(crate) fn remember(key: &str, new: Option<&Arc<RenderImage>>, _submenu: bool) {
    let Some(new) = new else { return };
    let mut icons = ICONS.lock();
    if let Some(ix) = icons.iter().position(|(name, _)| name == key) {
        if icons[ix].1.size(0) == new.size(0) && icons[ix].1.as_bytes(0) == new.as_bytes(0) {
            return;
        }
        icons.remove(ix);
    }
    icons.push_front((key.to_owned(), new.clone()));
    icons.truncate(128);
}
