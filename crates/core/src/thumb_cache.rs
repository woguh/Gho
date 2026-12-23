//! Compressed thumbnails, kept in memory so a folder seen before fills at once.
//!
//! - A decoded thumbnail (RGBA, about 150 KB at 192 px) is stored compressed: JPEG when opaque
//!   (about 5 KB for a photo), lossless WebP when it has transparency. Decoding one takes about
//!   0.1–0.2 ms, against 7–30 ms or more for reading and scaling the original.
//! - Least recently used entries go first once the byte budget is reached.
//! - Nothing is written to disk. Edited files get a new key (it has modified time and size).
//! - Windows' own thumbnail cache isn't used: a hit there costs about as much as decoding a small
//!   original, it goes through third-party thumbnail providers, and Disk Cleanup empties it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use image::{ExtendedColorType, ImageEncoder};
use parking_lot::Mutex;

use crate::thumbs::Thumbnail;

/// JPEG quality for opaque thumbnails: no visible artifacts at thumbnail size.
const JPEG_QUALITY: u8 = 90;

/// Which thumbnail: the source file as listed, and the size it is decoded at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThumbKey {
    /// Source file.
    pub path: PathBuf,
    /// Source modified time.
    pub modified: Option<SystemTime>,
    /// Source size in bytes.
    pub size: u64,
    /// Longest side the thumbnail is decoded at, or its width for the photo wall.
    pub px: u32,
    /// Made for the photo wall (`ThumbnailDecoder::decode_wall`).
    pub wall: bool,
}

/// Compresses a thumbnail: JPEG when every pixel is opaque, lossless WebP otherwise.
pub fn encode(thumb: &Thumbnail) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let opaque = thumb
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[3] == u8::MAX);
    if opaque {
        let pixels = thumb.rgba.as_chunks::<4>().0;
        let mut rgb = vec![0; pixels.len() * 3];
        for (&[r, g, b, _], out) in pixels.iter().zip(rgb.as_chunks_mut::<3>().0) {
            *out = [r, g, b];
        }
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
            .write_image(&rgb, thumb.width, thumb.height, ExtendedColorType::Rgb8)
            .ok()?;
    } else {
        image::codecs::webp::WebPEncoder::new_lossless(&mut out)
            .write_image(
                &thumb.rgba,
                thumb.width,
                thumb.height,
                ExtendedColorType::Rgba8,
            )
            .ok()?;
    }
    Some(out)
}

// Windows already links this decoder. Decode our small JPEGs from the
// borrowed cache entry straight to RGBA, avoiding two extra image copies.
#[cfg(windows)]
fn cache_jpeg(bytes: &[u8]) -> Option<Thumbnail> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(512)
        .set_max_height(512)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let (w, h) = decoder.dimensions()?;
    if w > 512 || h > 512 || decoder.input_colorspace()? != ColorSpace::YCbCr {
        return None;
    }
    let rgba = decoder.decode().ok()?;
    (rgba.len() == w * h * 4).then_some(Thumbnail { width: w as u32, height: h as u32, rgba })
}

/// Decodes what [`encode`] made.
pub fn decode(bytes: &[u8]) -> Option<Thumbnail> {
    #[cfg(windows)]
    if bytes.starts_with(&[0xff, 0xd8, 0xff])
        && let Some(tile) = cache_jpeg(bytes)
    {
        return Some(tile);
    }
    let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
    Some(Thumbnail {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// In-memory compressed thumbnails with a byte budget; least recently used go first.
struct Memory {
    map: HashMap<ThumbKey, (Arc<[u8]>, u64)>,
    bytes: usize,
    budget: usize,
    tick: u64,
}

impl Memory {
    fn get(&mut self, key: &ThumbKey) -> Option<Arc<[u8]>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|(bytes, used)| {
            *used = tick;
            Arc::clone(bytes)
        })
    }

    fn insert(&mut self, key: ThumbKey, bytes: Arc<[u8]>) {
        self.tick += 1;
        self.bytes += bytes.len();
        if let Some((old, _)) = self.map.insert(key, (bytes, self.tick)) {
            self.bytes -= old.len();
        }
        if self.bytes > self.budget {
            // Trim to 90% in one pass. Ticks are unique, so a cutoff avoids
            // cloning every path and hashing the evicted keys under the lock.
            let mut by_age: Vec<(u64, usize)> = self
                .map
                .values()
                .map(|(data, used)| (*used, data.len()))
                .collect();
            by_age.sort_unstable();
            let target = self.budget / 10 * 9;
            for (cutoff, size) in by_age {
                self.bytes -= size;
                if self.bytes <= target {
                    self.map.retain(|_, (_, used)| *used > cutoff);
                    break;
                }
            }
        }
    }

    /// Empties it and gives the table's memory back.
    fn release(&mut self) {
        self.map = HashMap::new();
        self.bytes = 0;
    }
}

/// In-memory cache of compressed thumbnails, shared by the loader threads.
pub struct ThumbCache {
    memory: Mutex<Memory>,
}

impl ThumbCache {
    /// `memory_budget` in bytes of compressed data.
    pub fn new(memory_budget: usize) -> Self {
        Self {
            memory: Mutex::new(Memory {
                map: HashMap::new(),
                bytes: 0,
                budget: memory_budget,
                tick: 0,
            }),
        }
    }

    /// Compressed thumbnail held in memory (cheap enough for the UI thread).
    pub fn in_memory(&self, key: &ThumbKey) -> Option<Arc<[u8]>> {
        self.memory.lock().get(key)
    }

    /// Bytes of compressed thumbnails held in memory.
    pub fn memory_bytes(&self) -> usize {
        self.memory.lock().bytes
    }

    /// Frees every compressed thumbnail; they are made again when needed.
    pub fn release_memory(&self) {
        self.memory.lock().release();
    }

    /// The thumbnail from memory, else made by `source` and stored. On a background thread (it may
    /// decode).
    pub fn load(
        &self,
        key: &ThumbKey,
        source: impl FnOnce() -> Option<Thumbnail>,
    ) -> Option<Thumbnail> {
        if let Some(thumb) = self.in_memory(key).and_then(|bytes| decode(&bytes)) {
            return Some(thumb);
        }
        let thumb = source()?;
        if let Some(bytes) = encode(&thumb) {
            self.memory.lock().insert(key.clone(), bytes.into());
        }
        Some(thumb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn key(name: &str, px: u32) -> ThumbKey {
        ThumbKey {
            path: PathBuf::from(format!(r"C:\pics\{name}")),
            modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            size: 1234,
            px,
            wall: false,
        }
    }

    /// A smooth gradient, like a photo (noise would compress badly and isn't what thumbnails are).
    fn photo(w: u32, h: u32, alpha: u8) -> Thumbnail {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 128, alpha]);
            }
        }
        Thumbnail {
            width: w,
            height: h,
            rgba,
        }
    }

    #[test]
    fn opaque_cache_encoding_matches_original_rgb_bytes() {
        let thumb = photo(193, 107, 255);
        let rgb: Vec<u8> = thumb.rgba.chunks_exact(4).flat_map(|p| p[..3].iter().copied()).collect();
        let mut expected = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut expected, JPEG_QUALITY)
            .write_image(&rgb, thumb.width, thumb.height, ExtendedColorType::Rgb8)
            .unwrap();
        assert_eq!(encode(&thumb).unwrap(), expected);
    }

    #[test]
    fn opaque_thumbnails_become_small_jpegs() {
        let thumb = photo(192, 128, 255);
        let bytes = encode(&thumb).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xD8]), "JPEG");
        assert!(bytes.len() < thumb.rgba.len() / 10, "{} bytes", bytes.len());
        let back = decode(&bytes).unwrap();
        assert_eq!((back.width, back.height), (192, 128));
        assert!(back.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    #[cfg(windows)]
    fn direct_cache_decode_preserves_every_channel() {
        for (w, h) in [(1, 1), (75, 113), (128, 96), (192, 144), (512, 237)] {
            let bytes = encode(&photo(w, h, 255)).unwrap();
            let expected = image::load_from_memory(&bytes).unwrap().into_rgba8();
            let tile = cache_jpeg(&bytes).unwrap();
            assert_eq!((tile.width, tile.height), (w, h));
            assert_eq!(tile.rgba, expected.into_raw());
            assert!(cache_jpeg(&bytes[..12]).is_none());
        }
        // Larger callers keep the general decoder.
        let large = encode(&photo(513, 13, 255)).unwrap();
        assert!(cache_jpeg(&large).is_none());
        assert_eq!(decode(&large).unwrap().width, 513);
    }

    #[test]
    fn transparent_thumbnails_stay_exact() {
        let thumb = photo(64, 48, 100);
        let bytes = encode(&thumb).unwrap();
        assert!(bytes.starts_with(b"RIFF"), "WebP");
        assert_eq!(decode(&bytes).unwrap(), thumb);
    }

    #[test]
    fn a_second_load_comes_from_memory_until_it_is_released() {
        let cache = ThumbCache::new(1 << 20);
        let k = key("a.jpg", 192);
        let made = cache.load(&k, || Some(photo(192, 128, 255))).unwrap();
        assert_eq!((made.width, made.height), (192, 128));
        assert!(cache.load(&k, || panic!("decoded again")).is_some());
        cache.release_memory();
        assert!(cache.in_memory(&k).is_none());
        assert_eq!(cache.memory_bytes(), 0);
    }

    #[test]
    fn an_edited_file_or_another_size_is_a_miss() {
        let cache = ThumbCache::new(1 << 20);
        let k = key("a.jpg", 192);
        cache.load(&k, || Some(photo(32, 32, 255)));
        let mut edited = k.clone();
        edited.size += 1;
        let mut bigger = k;
        bigger.px = 256;
        for other in [edited, bigger] {
            let mut asked = false;
            cache.load(&other, || {
                asked = true;
                Some(photo(32, 32, 255))
            });
            assert!(asked, "{other:?}");
        }
    }

    #[test]
    fn memory_drops_the_least_recently_used_first() {
        let cache = ThumbCache::new(1000);
        let (a, b, c) = (key("a", 1), key("b", 1), key("c", 1));
        cache.memory.lock().insert(a.clone(), vec![0; 400].into());
        cache.memory.lock().insert(b.clone(), vec![0; 400].into());
        // Using a makes b the oldest.
        assert!(cache.in_memory(&a).is_some());
        cache.memory.lock().insert(c.clone(), vec![0; 400].into());
        assert!(cache.in_memory(&a).is_some());
        assert!(cache.in_memory(&b).is_none());
        assert!(cache.in_memory(&c).is_some());
        assert!(cache.memory.lock().bytes <= 900);
    }

    #[test]
    fn memory_trims_by_bytes_after_hits_and_replacements() {
        let cache = ThumbCache::new(1000);
        let mut memory = cache.memory.lock();
        let (a, b, c, d) = (key("a", 1), key("b", 1), key("c", 1), key("d", 1));
        memory.insert(a.clone(), vec![0; 350].into());
        memory.insert(b.clone(), vec![0; 100].into());
        memory.insert(c.clone(), vec![0; 150].into());
        memory.insert(d.clone(), vec![0; 250].into());
        assert!(memory.get(&a).is_some());
        // b and c are least recent. Replacing d puts 1120 bytes in the
        // cache, so both must leave to reach the 900-byte target.
        memory.insert(d.clone(), vec![1; 520].into());
        assert_eq!(memory.bytes, 870);
        assert_eq!(memory.map.len(), 2);
        assert!(memory.get(&b).is_none() && memory.get(&c).is_none());
        assert_eq!(memory.get(&a).unwrap().len(), 350);
        assert_eq!(memory.get(&d).unwrap().len(), 520);

        memory.insert(b, vec![0; 1100].into());
        assert!(memory.map.is_empty());
        assert_eq!(memory.bytes, 0);
    }

    #[test]
    fn a_failed_source_stores_nothing() {
        let cache = ThumbCache::new(1 << 20);
        assert_eq!(cache.load(&key("broken.jpg", 192), || None), None);
        assert_eq!(cache.memory_bytes(), 0);
    }
}
