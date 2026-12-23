//! Image thumbnails, decoded with the `image` crate on a background thread. Windows
//! thumbnail providers are not used since they are third-party shell extensions.
//! Local disks only; the caller decides.

use std::io::Cursor;
use std::ops::Range;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::exif::PhotoInfo;

/// Longest thumbnail side in pixels when nothing asks for a particular size (drag images). The
/// grid asks for [`source_size`] of its current icon size instead.
pub const THUMBNAIL_SIZE: u32 = 192;

/// Sizes thumbnails are decoded at. A few fixed steps rather than the exact pixel size, so
/// switching icon sizes or moving between monitors reuses what is cached, and every step is at
/// least as large as what it is drawn at.
pub const SOURCE_SIZES: [u32; 8] = [96, 128, 192, 256, 384, 512, 768, 1024];

/// Decode size for a thumbnail drawn `logical` pixels wide on a display scaled by `scale`: the
/// smallest of [`SOURCE_SIZES`] that covers the physical size, so it stays sharp on high DPI.
pub fn source_size(logical: f32, scale: f32) -> u32 {
    let physical = (logical * scale.max(1.)).ceil();
    SOURCE_SIZES
        .into_iter()
        .find(|&s| f64::from(s) >= f64::from(physical))
        .unwrap_or(SOURCE_SIZES[SOURCE_SIZES.len() - 1])
}

/// Width over height a picture is shown with in the photo wall. Outside it, a very tall picture (a
/// long screenshot) shows its top and a very wide one its middle, instead of a sliver.
pub const WALL_SHAPES: Range<f32> = 0.45..2.4;
/// Longest side decoded on the way to a wall picture, for shapes like 100 × 50,000.
const WALL_MAX_SIDE: f32 = 16_384.;

/// Decode allocation cap, to reject tiny files that expand into huge images (malicious or corrupt).
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

/// Why an image could not be decoded. Display is the `image` crate's message.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// Reading the header to detect the format failed.
    #[error("{source}")]
    Sniff {
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// Unknown format, or the decoder could not be set up (bad header, size over the limit).
    #[error("{source}")]
    Format {
        /// Underlying error.
        #[source]
        source: image::ImageError,
    },
    /// The pixel data could not be decoded (truncated or corrupt).
    #[error("{source}")]
    Pixels {
        /// Underlying error.
        #[source]
        source: image::ImageError,
    },
}

/// Decoded, downscaled image ready for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGBA8, straight alpha, rows top to bottom.
    pub rgba: Vec<u8>,
}

/// Photo for the preview: downscaled image, original size (after EXIF rotation), capture info.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    /// Downscaled, upright image for display.
    pub image: Thumbnail,
    /// Original width in pixels, after EXIF rotation.
    pub width: u32,
    /// Original height in pixels, after EXIF rotation.
    pub height: u32,
    /// Capture info from EXIF; `None` if there is none.
    pub info: Option<PhotoInfo>,
}

/// Thumbnail from file content (format sniffed from content, not extension). Phone photos are
/// rotated upright per EXIF.
pub fn decode_thumbnail(bytes: &[u8], max_side: u32) -> Result<Thumbnail, DecodeError> {
    ThumbnailDecoder::default().decode(bytes, max_side)
}

/// Reuse the imaging factory on one dedicated worker. Each file gets a new
/// stream and codec, and neither the source bytes nor pixel buffers are kept.
#[derive(Default)]
pub struct ThumbnailDecoder {
    #[cfg(windows)]
    imaging: std::cell::OnceCell<Option<Imaging>>,
}

impl ThumbnailDecoder {
    /// As for [`decode_thumbnail`], with lazy per-worker setup for JPEGs.
    pub fn decode(&self, bytes: &[u8], max_side: u32) -> Result<Thumbnail, DecodeError> {
        #[cfg(windows)]
        if bytes.starts_with(&[0xff, 0xd8, 0xff])
            && let Some(thumb) = grid_jpeg(self, bytes, max_side)
        {
            return Ok(thumb);
        }
        decode(bytes, max_side, false).map(|p| p.image)
    }

    /// For the photo wall, whose columns are `width` wide: the picture is sized by its width, so a
    /// tall one is as sharp as the others, and cut to [`WALL_SHAPES`]. Never enlarged.
    pub fn decode_wall(&self, bytes: &[u8], width: u32) -> Result<Thumbnail, DecodeError> {
        let width = width.max(1);
        let side = shape(Cursor::new(bytes)).map_or(width, |(w, h)| {
            let (w, h) = (w as f32, h as f32);
            let scale = (width as f32 / w.min(h * WALL_SHAPES.end)).min(1.);
            (w.max(h) * scale).ceil().clamp(1., WALL_MAX_SIDE) as u32
        });
        self.decode(bytes, side).map(crop_to_wall)
    }
}

/// Cuts what the wall doesn't show: the bottom of a very tall picture, both ends of a very wide one.
fn crop_to_wall(picture: Thumbnail) -> Thumbnail {
    let (w, h) = (picture.width, picture.height);
    let width = w.min((h as f32 * WALL_SHAPES.end).round() as u32).max(1);
    let height = h.min((w as f32 / WALL_SHAPES.start).round() as u32).max(1);
    if (width, height) == (w, h) {
        return picture;
    }
    let left = ((w - width) / 2) as usize * 4;
    let rgba = picture
        .rgba
        .chunks_exact(w as usize * 4)
        .take(height as usize)
        .flat_map(|row| &row[left..left + width as usize * 4])
        .copied()
        .collect();
    Thumbnail { width, height, rgba }
}

#[cfg(windows)]
struct Imaging {
    // Field order matters: release the factory before leaving COM.
    factory: windows::Win32::Graphics::Imaging::IWICImagingFactory,
    _apartment: Apartment,
}

#[cfg(windows)]
struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);

#[cfg(windows)]
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: this non-Send guard balances one successful initialization
        // on the same thread, including when creation of the factory fails.
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}

#[cfg(windows)]
impl Imaging {
    fn new() -> Option<Self> {
        use windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory;
        use windows::Win32::System::Com::*;
        // SAFETY: only the worker owns this apartment and factory. A thread
        // with an incompatible apartment uses the portable decoder instead.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let apartment = Apartment(std::marker::PhantomData);
            let factory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            Some(Self { factory, _apartment: apartment })
        }
    }
}

// Read dimensions and orientation together from borrowed bytes. Constructing
// image's full JPEG decoder here would copy the entire photo before WIC runs.
#[cfg(windows)]
fn grid_jpeg(worker: &ThumbnailDecoder, bytes: &[u8], side: u32) -> Option<Thumbnail> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, options::DecoderOptions};
    let options = DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    let mut header = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    header.decode_headers().ok()?;
    let (w, h) = header.dimensions()?;
    let mut image = windows_jpeg(worker, bytes, w.try_into().ok()?, h.try_into().ok()?, side)?;
    if let Some(turn) = header.exif().and_then(|raw| Orientation::from_exif_chunk(raw)) {
        image.apply_orientation(turn);
    }
    Some(Thumbnail {
        width: image.width(),
        height: image.height(),
        rgba: image.into_rgba8().into_raw(),
    })
}

/// Width and height of an image as shown (turned the way its EXIF says), from the first few
/// kilobytes: the photo wall places a whole folder by these, so no pixels are read.
pub fn shape(mut file: impl std::io::BufRead + std::io::Seek) -> Option<(u32, u32)> {
    let mut magic = [0u8; 12];
    file.read_exact(&mut magic).ok()?;
    let (size, turn) = if magic.starts_with(&[0xFF, 0xD8]) {
        jpeg_shape(&mut file)?
    } else if &magic[4..8] == b"ftyp" {
        return heif_shape(&mut file);
    } else if magic.starts_with(b"8BPS") {
        let mut sides = [0u8; 10];
        file.read_exact(&mut sides).ok()?;
        let side = |at: usize| Some(u32::from_be_bytes(sides.get(at..at + 4)?.try_into().ok()?));
        ((side(6)?, side(2)?), None)
    } else {
        file.rewind().ok()?;
        let mut decoder =
            ImageReader::new(file).with_guessed_format().ok()?.into_decoder().ok()?;
        let turn = decoder.orientation().ok();
        (decoder.dimensions(), turn)
    };
    let (w, h) = if turn.is_some_and(turns_sideways) { (size.1, size.0) } else { size };
    (w > 0 && h > 0).then_some((w, h))
}

/// Walks the JPEG segments up to the frame header, seeking over everything but the EXIF turn.
/// `image` would read the whole file first.
fn jpeg_shape(
    file: &mut (impl std::io::BufRead + std::io::Seek),
) -> Option<((u32, u32), Option<Orientation>)> {
    file.seek(std::io::SeekFrom::Start(2)).ok()?;
    let mut turn = None;
    // Real files have a few dozen segments before the frame.
    for _ in 0..512 {
        let mut head = [0u8; 2];
        file.read_exact(&mut head).ok()?;
        if head[0] != 0xFF {
            return None;
        }
        // Any number of FF may pad a marker.
        while head[1] == 0xFF {
            file.read_exact(&mut head[1..]).ok()?;
        }
        if matches!(head[1], 0x01 | 0xD0..=0xD8) {
            continue;
        }
        let mut len = [0u8; 2];
        file.read_exact(&mut len).ok()?;
        let len = usize::from(u16::from_be_bytes(len)).checked_sub(2)?;
        match head[1] {
            0xC0..=0xCF if !matches!(head[1], 0xC4 | 0xC8 | 0xCC) => {
                let mut frame = [0u8; 5];
                file.read_exact(&mut frame).ok()?;
                let side = |a, b| u32::from(u16::from_be_bytes([a, b]));
                return Some(((side(frame[3], frame[4]), side(frame[1], frame[2])), turn));
            }
            // The picture data or its end before any frame header.
            0xD9 | 0xDA => return None,
            0xE1 if turn.is_none() && len > 14 => {
                // The turn sits in the first directory, right after the header.
                let mut exif = vec![0u8; len.min(4096)];
                file.read_exact(&mut exif).ok()?;
                turn = exif.strip_prefix(b"Exif\0\0").and_then(Orientation::from_exif_chunk);
                file.seek_relative((len - exif.len()) as i64).ok()?;
            }
            _ => file.seek_relative(len as i64).ok()?,
        }
    }
    None
}

/// HEIC and AVIF: the largest size named in the header (tiles and the built-in preview are
/// smaller), turned as its rotation says.
fn heif_shape(file: &mut impl std::io::Read) -> Option<(u32, u32)> {
    let mut head = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, 64 * 1024), &mut head).ok()?;
    let boxes = |name: &'static [u8; 4]| {
        let head = &head;
        (4..=head.len()).filter(move |&end| head[end - 4..end] == *name).map(move |end| &head[end..])
    };
    let (w, h) = boxes(b"ispe")
        .filter_map(|b| {
            let side = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
            Some((side(4)?, side(8)?))
        })
        .filter(|&(w, h)| (1..65_536).contains(&w) && (1..65_536).contains(&h))
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))?;
    let quarter = boxes(b"irot").next().and_then(|b| b.first()).is_some_and(|turn| turn & 1 == 1);
    Some(if quarter { (h, w) } else { (w, h) })
}

/// Like [`decode_thumbnail`], plus original size and capture info for the preview pane.
///
/// Memory stays low however big the image: a JPEG is decoded straight at a reduced size where
/// that still covers `max_side`, and the image is shrunk before it is turned upright, so no
/// second full-size copy is made. What must be decoded at full size and is big takes turns with
/// other such decodes (thumbnail threads run side by side).
pub fn decode_photo(bytes: &[u8], max_side: u32) -> Result<Photo, DecodeError> {
    decode(bytes, max_side, true)
}

fn decode(bytes: &[u8], max_side: u32, capture_info: bool) -> Result<Photo, DecodeError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|source| DecodeError::Sniff { source })?;
    let format = reader.format();
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|source| DecodeError::Format { source })?;
    let orientation = decoder.orientation().ok();
    // Grid tiles still need orientation, but only previews display camera details.
    let info = if capture_info {
        decoder.exif_metadata().ok().flatten().and_then(|raw| crate::exif::parse(&raw))
    } else {
        None
    };
    let (raw_width, raw_height) = decoder.dimensions();
    let (width, height) = if orientation.is_some_and(turns_sideways) {
        (raw_height, raw_width)
    } else {
        (raw_width, raw_height)
    };
    let scaled = (format == Some(ImageFormat::Jpeg)
        && (raw_width > max_side || raw_height > max_side))
        .then(|| jpeg_scaled(bytes, raw_width, raw_height, max_side))
        .flatten();
    let scaled = scaled.or_else(|| {
        (format == Some(ImageFormat::Png) && decoder.total_bytes() <= MAX_DECODE_ALLOC)
            .then(|| png_scaled(bytes, max_side))
            .flatten()
    });
    let mut small = if let Some(image) = scaled {
        fit(image, max_side)
    } else {
        let big = decoder.total_bytes() > BIG_DECODE;
        let _turn = big.then(|| BIG_DECODES.lock());
        #[cfg(test)]
        let _probe = big.then(probe::enter);
        let image =
            DynamicImage::from_decoder(decoder).map_err(|source| DecodeError::Pixels { source })?;
        // Shrunk before the turn ends, so only one full-size image is held at a time.
        fit(image, max_side)
    };
    if let Some(orientation) = orientation {
        small.apply_orientation(orientation);
    }
    let rgba = small.into_rgba8();
    Ok(Photo {
        image: Thumbnail {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        },
        width,
        height,
        info,
    })
}

/// `image` shrunk to fit in `max_side` × `max_side`; never enlarged.
fn fit(image: DynamicImage, max_side: u32) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if w.max(h) <= max_side {
        return image;
    }
    // The common RGB(A) case can average contiguous rows directly. Leave
    // wide-gamut, grayscale and unusual dimensions on image's general path.
    if max_side > 0 && w.min(h) > 0 && w.max(h) <= 65_535 {
        let (tw, th) = fitted(w, h, max_side);
        let reduced = match &image {
            DynamicImage::ImageRgb8(src) => shrink::<3>(src, w, h, tw, th)
                .and_then(|data| image::RgbImage::from_raw(tw, th, data))
                .map(DynamicImage::ImageRgb8),
            DynamicImage::ImageRgba8(src) => shrink::<4>(src, w, h, tw, th)
                .and_then(|data| image::RgbaImage::from_raw(tw, th, data))
                .map(DynamicImage::ImageRgba8),
            _ => None,
        };
        if let Some(smaller) = reduced {
            return smaller;
        }
    }
    image.thumbnail(max_side, max_side)
}

/// `w` × `h` fitted in `max_side`, rounded like `image::thumbnail`.
fn fitted(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let scale = f64::from(max_side) / f64::from(w.max(h));
    let scaled = |n: u32| (f64::from(n) * scale).round().max(1.) as u32;
    (scaled(w), scaled(h))
}

/// Averages an image down to `tw` × `th` as its rows arrive, so the whole of it is never needed.
/// Same cell boundaries and round-to-nearest rule as `image::thumbnail`; summing packed bytes
/// avoids a pixel lookup and conversion for every sample.
struct Shrink<const C: usize> {
    columns: Vec<Range<usize>>,
    rows: Vec<Range<usize>>,
    /// The row expected next, and the first output row that still takes any.
    row: usize,
    open: usize,
    /// Sums of the open output row and the next: rounding can let their cells share a source row.
    sums: [Vec<[u32; C]>; 2],
    output: Vec<u8>,
}

impl<const C: usize> Shrink<C> {
    /// `None` for a shape whose sums could overflow or whose cells could be empty.
    fn new(w: u32, h: u32, tw: u32, th: u32) -> Option<Self> {
        let cells = |n: u32, out: u32| -> Vec<Range<usize>> {
            let step = n as f32 / out as f32;
            (0..out)
                .map(|i| {
                    let start = i as f32 * step;
                    let end = (start + step).ceil().min(n as f32);
                    start.ceil() as usize..end as usize
                })
                .collect()
        };
        let (columns, rows) = (cells(w, tw), cells(h, th));
        let widest = |cells: &[Range<usize>]| cells.iter().map(ExactSizeIterator::len).max().unwrap_or(0);
        let empty = columns.iter().chain(&rows).any(Range::is_empty);
        // Allow for both the sum and the rounding bias, including thin panoramas.
        if empty || (widest(&columns) * widest(&rows)) as u64 > u64::from(u32::MAX / 256) {
            return None;
        }
        let sums = std::array::from_fn(|_| vec![[0; C]; columns.len()]);
        let output = Vec::with_capacity(tw as usize * th as usize * C);
        Some(Self { columns, rows, row: 0, open: 0, sums, output })
    }

    fn push(&mut self, pixels: &[[u8; C]]) {
        for (at, rows) in self.rows.iter().enumerate().skip(self.open).take(2) {
            if rows.contains(&self.row) {
                for (sum, columns) in self.sums[at % 2].iter_mut().zip(&self.columns) {
                    // Kept in registers while a cell is summed.
                    let mut cell = *sum;
                    for pixel in &pixels[columns.clone()] {
                        for i in 0..C {
                            cell[i] += u32::from(pixel[i]);
                        }
                    }
                    *sum = cell;
                }
            }
        }
        self.row += 1;
        while let Some(rows) = self.rows.get(self.open).filter(|rows| rows.end <= self.row) {
            let height = rows.len();
            for (sum, columns) in self.sums[self.open % 2].iter_mut().zip(&self.columns) {
                let count = (height * columns.len()) as u32;
                self.output.extend_from_slice(&sum.map(|v| ((v + count / 2) / count) as u8));
                *sum = [0; C];
            }
            self.open += 1;
        }
    }

    /// The small image, once every row has come.
    fn finish(self) -> Option<Vec<u8>> {
        (self.open == self.rows.len()).then_some(self.output)
    }
}

fn shrink<const C: usize>(src: &[u8], w: u32, h: u32, tw: u32, th: u32) -> Option<Vec<u8>> {
    let mut small = Shrink::<C>::new(w, h, tw, th)?;
    for row in src.as_chunks::<C>().0.chunks_exact(w as usize) {
        small.push(row);
    }
    small.finish()
}

/// A PNG shrunk while it is read, holding a few rows instead of the whole picture (33 MB for a 4K
/// screenshot), so several can be read at once. `None` for what needs all of it (interlaced), other
/// pixel types and broken files; the usual decoder takes those.
fn png_scaled(bytes: &[u8], max_side: u32) -> Option<DynamicImage> {
    let limits = png::Limits { bytes: MAX_DECODE_ALLOC as usize };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
    // Text and color profiles are not used here.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = reader.info().size();
    let longest = w.max(h);
    if reader.info().interlaced || max_side == 0 || longest <= max_side || longest > 65_535 {
        return None;
    }
    let (tw, th) = fitted(w, h, max_side);
    match reader.output_color_type() {
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            let data = png_rows::<3>(&mut reader, w, h, tw, th)?;
            image::RgbImage::from_raw(tw, th, data).map(DynamicImage::ImageRgb8)
        }
        (png::ColorType::Rgba, png::BitDepth::Eight) => {
            let data = png_rows::<4>(&mut reader, w, h, tw, th)?;
            image::RgbaImage::from_raw(tw, th, data).map(DynamicImage::ImageRgba8)
        }
        _ => None,
    }
}

fn png_rows<const C: usize>(
    reader: &mut png::Reader<Cursor<&[u8]>>, w: u32, h: u32, tw: u32, th: u32,
) -> Option<Vec<u8>> {
    let mut small = Shrink::<C>::new(w, h, tw, th)?;
    for _ in 0..h {
        let row = reader.next_row().ok()??;
        small.push(row.data().as_chunks::<C>().0.get(..w as usize)?);
    }
    small.finish()
}

/// An orientation that swaps width and height.
const fn turns_sideways(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Use only Microsoft's JPEG codec, never a registered shell thumbnail provider.
/// Return to the portable path for unsupported formats, large buffers or COM failures.
#[cfg(windows)]
fn windows_jpeg(
    worker: &ThumbnailDecoder, bytes: &[u8], width: u32, height: u32, side: u32,
) -> Option<DynamicImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::Interface;

    let longest = width.max(height);
    if side == 0 || side > 512 || longest < side * 2 || bytes.len() > u32::MAX as usize {
        return None;
    }
    // Progressive files can need full-size coefficient buffers. Leave them
    // and unusually large images under the existing Rust decoder's limits.
    if u64::from(width) * u64::from(height) > 50_000_000 {
        return None;
    }
    let mut header = jpeg_decoder::Decoder::new(bytes);
    header.read_info().ok()?;
    if header.info()?.coding_process != jpeg_decoder::CodingProcess::DctSequential {
        return None;
    }
    let target = |n: u32| (u64::from(n) * u64::from(side)).div_ceil(u64::from(longest)) as u32;
    let (mut w, mut h) = (target(width), target(height));
    let imaging = worker.imaging.get_or_init(Imaging::new).as_ref()?;

    // SAFETY: the stream borrows bytes only within this block. The decoder reads
    // synchronously and all COM objects drop before the stream's buffer expires.
    // CopyPixels receives a checked, tightly packed BGR buffer of the requested size.
    unsafe {
        let stream = imaging.factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder: IWICBitmapDecoder =
            CoCreateInstance(&CLSID_WICJpegDecoder, None, CLSCTX_INPROC_SERVER).ok()?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut fw, mut fh) = (0, 0);
        frame.GetSize(&mut fw, &mut fh).ok()?;
        if (fw, fh) != (width, height) || frame.GetPixelFormat().ok()? != GUID_WICPixelFormat24bppBGR {
            return None;
        }
        let transform = frame.cast::<IWICBitmapSourceTransform>().ok()?;
        transform.GetClosestSize(&mut w, &mut h).ok()?;
        if w < target(width) || h < target(height) || w.max(h) >= longest
            || w == 0 || h == 0 || u64::from(w) * u64::from(h) > 4_194_304
        {
            return None;
        }
        let mut data = vec![0; (w * h * 3) as usize];
        transform.CopyPixels(
            std::ptr::null(), w, h, &GUID_WICPixelFormat24bppBGR,
            WICBitmapTransformRotate0, w * 3, &mut data,
        ).ok()?;
        Some(fit_bgr(image::RgbImage::from_raw(w, h, data)?, side))
    }
}

// The box filter averages channels independently. Swap red and blue
// only on the final grid tile, not on every intermediate pixel.
#[cfg(windows)]
fn fit_bgr(bgr: image::RgbImage, side: u32) -> DynamicImage {
    let mut rgb = fit(DynamicImage::ImageRgb8(bgr), side).into_rgb8();
    for pixel in rgb.as_chunks_mut::<3>().0 {
        let [b, g, r] = *pixel;
        *pixel = [r, g, b];
    }
    DynamicImage::ImageRgb8(rgb)
}

/// A `width`×`height` JPEG decoded at 1/2, 1/4 or 1/8 of its size (scaled in the DCT, so the
/// full-size pixels never exist), the smallest of those that still covers the thumbnail fitting
/// `max_side`. `None` when no reduction covers it, or that decoder can't (CMYK, 12-bit, or a
/// file it rejects); the full-size decoder does it then.
fn jpeg_scaled(bytes: &[u8], width: u32, height: u32, max_side: u32) -> Option<DynamicImage> {
    let fit = f64::from(max_side) / f64::from(width.max(height));
    let want = |side: u32| ((f64::from(side) * fit).ceil() as u16).max(1);
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(MAX_DECODE_ALLOC as usize);
    decoder.read_info().ok()?;
    let (w, h) = decoder.scale(want(width), want(height)).ok()?;
    // Not reduced at all: the usual decoder is faster for that.
    if u32::from(w) >= width {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    let (w, h) = (u32::from(w), u32::from(h));
    match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            image::RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8)
        }
        jpeg_decoder::PixelFormat::L8 => {
            image::GrayImage::from_raw(w, h, pixels).map(DynamicImage::ImageLuma8)
        }
        _ => None,
    }
}

/// Full-size decodes at least this large (decoded bytes, about 8 megapixels of RGB) take turns.
const BIG_DECODE: u64 = 24 * 1024 * 1024;

/// Held by a big full-size decode, until its image is shrunk.
static BIG_DECODES: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Counts full-size decodes of big images running at once (tests check they take turns).
#[cfg(test)]
mod probe {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NOW: AtomicUsize = AtomicUsize::new(0);
    pub(super) static MOST: AtomicUsize = AtomicUsize::new(0);

    pub(super) struct Running;

    pub(super) fn enter() -> Running {
        let now = NOW.fetch_add(1, Ordering::SeqCst) + 1;
        MOST.fetch_max(now, Ordering::SeqCst);
        Running
    }

    impl Drop for Running {
        fn drop(&mut self) {
            NOW.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};

    /// Every picture is as sharp as its column is wide, however long it is.
    #[test]
    fn wall_pictures_are_sized_by_width_and_cut_to_shape() {
        let _turn = BIG.lock();
        let worker = ThumbnailDecoder::default();
        let size = |bytes: &[u8], width| {
            let t = worker.decode_wall(bytes, width).unwrap();
            assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize);
            (t.width, t.height)
        };
        assert_eq!(size(&png_bytes(1012, 4960), 256), (256, 569), "a long screenshot");
        assert_eq!(size(&png_bytes(3000, 300), 256), (257, 107), "a panorama");
        assert_eq!(size(&png_bytes(600, 900), 256), (256, 384));
        assert_eq!(size(&jpeg_bytes(1600, 1200, Some(6)), 256), (257, 342), "turned upright");
        assert_eq!(size(&png_bytes(40, 30), 256), (40, 30), "never enlarged");

        // The top of a tall picture, the middle of a wide one.
        let paint = |w: u32, h: u32| {
            let rgba = (0..h).flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 0, 255]));
            crop_to_wall(Thumbnail { width: w, height: h, rgba: rgba.collect() })
        };
        assert_eq!(paint(45, 200).rgba[..2], [0, 0]);
        assert_eq!(paint(200, 50).rgba[..2], [40, 0]);
    }

    /// The wall places pictures by [`shape`], so it has to agree with the decoded picture.
    #[test]
    fn shape_matches_the_picture_for_every_format_and_turn() {
        let of = |bytes: &[u8]| shape(Cursor::new(bytes));
        assert_eq!(of(&png_bytes(40, 30)), Some((40, 30)));
        assert_eq!(of(&jpeg_bytes(64, 32, None)), Some((64, 32)));
        for turn in 1..=8 {
            let bytes = jpeg_bytes(64, 32, Some(turn));
            let photo = decode_photo(&bytes, 512).unwrap();
            assert_eq!(of(&bytes), Some((photo.width, photo.height)), "orientation {turn}");
        }
        for format in [ImageFormat::Gif, ImageFormat::Bmp, ImageFormat::WebP, ImageFormat::Tiff] {
            let mut out = Cursor::new(Vec::new());
            RgbaImage::new(21, 34).write_to(&mut out, format).unwrap();
            assert_eq!(of(out.get_ref()), Some((21, 34)), "{format:?}");
        }
        let mut heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec();
        for (w, h) in [(512u32, 512u32), (4032, 3024)] {
            heic.extend(b"\0\0\0\x14ispe\0\0\0\0");
            heic.extend(w.to_be_bytes());
            heic.extend(h.to_be_bytes());
        }
        assert_eq!(of(&heic), Some((4032, 3024)));
        heic.extend(b"\0\0\0\x09irot\x03");
        assert_eq!(of(&heic), Some((3024, 4032)));
        let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
        psd.extend(200u32.to_be_bytes());
        psd.extend(300u32.to_be_bytes());
        assert_eq!(of(&psd), Some((300, 200)));
        for bad in [&b""[..], b"hello", b"\xFF\xD8\xFF\xE1\0", b"\xFF\xD8\xFF\xDA\0\x08123456789"] {
            assert_eq!(of(bad), None);
        }
    }

    /// Tests that decode big images take turns, so the allocation peak measured is one test's.
    static BIG: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    /// A `w`×`h` JPEG of a gradient, with an EXIF orientation when given.
    fn jpeg_bytes(w: u32, h: u32, orientation: Option<u16>) -> Vec<u8> {
        use image::codecs::jpeg::JpegEncoder;
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 80)
            .encode_image(&img)
            .unwrap();
        let Some(orientation) = orientation else {
            return jpeg;
        };
        // APP1 with a little-endian TIFF holding only IFD0's orientation.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        out.extend(app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    /// A portrait phone photo (landscape pixels, EXIF says turn it): the thumbnail comes out
    /// upright, and decoding it never holds anything near the full-size image.
    #[test]
    fn a_large_portrait_photo_is_shrunk_before_it_is_turned() {
        let _turn = BIG.lock();
        let bytes = jpeg_bytes(4000, 3000, Some(6));
        let full = 4000 * 3000 * 3;
        let (photo, peak) = crate::alloc_peak::during(|| decode_photo(&bytes, 512).unwrap());
        assert_eq!((photo.width, photo.height), (3000, 4000), "upright size");
        assert_eq!((photo.image.width, photo.image.height), (384, 512));
        assert!(
            peak < full / 4,
            "peak {} MB while decoding a {} MB image",
            peak >> 20,
            full >> 20
        );
    }

    #[test]
    fn packed_resize_is_pixel_identical_to_thumbnail() {
        for (w, h, side) in [
            (1024, 768, 128), (500, 375, 192), (389, 701, 256), (215, 137, 192),
            (197, 196, 96), (53, 78, 7), (1, 999, 96), (571, 1, 256), (37, 73, 1),
            (193, 192, 192), (93, 40, 96), (4003, 113, 512),
        ] {
            let rgba = image::RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([x as u8, y as u8, (x ^ y) as u8, (x * y) as u8])
            });
            let rgba = DynamicImage::ImageRgba8(rgba);
            for src in [DynamicImage::ImageRgb8(rgba.to_rgb8()), rgba] {
                let expected = if w.max(h) > side {
                    src.thumbnail(side, side)
                } else {
                    src.clone()
                };
                let actual = fit(src, side);
                assert_eq!(actual, expected, "{w}x{h} at {side}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn converting_after_scaling_is_pixel_identical() {
        for (w, h) in [(500, 375), (379, 593), (192, 144)] {
            let bgr = image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([x as u8, (x ^ y) as u8, y as u8])
            });
            let mut original = bgr.clone();
            for pixel in original.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            let expected = fit(DynamicImage::ImageRgb8(original), 192);
            assert_eq!(fit_bgr(bgr, 192), expected);
        }
    }

    #[cfg(windows)]
    #[test]
    fn borrowed_headers_match_original_grid_for_every_orientation() {
        let worker = ThumbnailDecoder::default();
        for exif in (1..=8).map(Some).chain([None]) {
            let bytes = jpeg_bytes(512, 384, exif);
            let mut decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&bytes)).unwrap();
            let mut expected = windows_jpeg(&worker, &bytes, 512, 384, 96).unwrap();
            expected.apply_orientation(decoder.orientation().unwrap());
            let actual = grid_jpeg(&worker, &bytes, 96).unwrap();
            assert_eq!((actual.width, actual.height), (expected.width(), expected.height()));
            assert_eq!(actual.rgba, expected.into_rgba8().into_raw());
            assert!(grid_jpeg(&worker, &bytes[..16], 96).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn worker_recovers_from_bad_input_without_carrying_over_rotation() {
        let worker = ThumbnailDecoder::default();
        let portrait = jpeg_bytes(1024, 768, Some(6));
        let plain = jpeg_bytes(651, 319, None);
        assert!(worker.imaging.get().is_none());
        let first = worker.decode(&portrait, 128).unwrap();
        assert_eq!((first.width, first.height), (96, 128));
        assert!(matches!(worker.imaging.get(), Some(Some(_))));
        assert!(worker.decode(&portrait[..16], 128).is_err());
        assert_eq!(worker.decode(&plain, 192).unwrap(), decode_thumbnail(&plain, 192).unwrap());
        assert_eq!(worker.decode(&portrait, 128).unwrap(), first);
    }

    #[cfg(windows)]
    #[test]
    fn native_grid_jpeg_keeps_color_size_and_orientation() {
        let worker = ThumbnailDecoder::default();
        let bytes = jpeg_bytes(1024, 768, Some(6));
        let fast = windows_jpeg(&worker, &bytes, 1024, 768, 128).expect("Windows scaled JPEG");
        assert_eq!((fast.width(), fast.height()), (128, 96));
        let grid = decode_thumbnail(&bytes, 128).unwrap();
        let reference = decode_photo(&bytes, 128).unwrap().image;
        assert_eq!((grid.width, grid.height), (96, 128));
        assert_eq!(grid.rgba.len(), reference.rgba.len());
        let difference: usize = grid.rgba.iter().zip(&reference.rgba)
            .map(|(&a, &b)| usize::from(a.abs_diff(b))).sum();
        assert!(difference < 5 * reference.rgba.len());
        assert!(windows_jpeg(&worker, &bytes, 1024, 768, 960).is_none());
        assert!(windows_jpeg(&worker, &bytes[..16], 1024, 768, 128).is_none());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "manual 12 MP JPEG thumbnail timing"]
    fn grid_camera_speed() {
        let worker = ThumbnailDecoder::default();
        let bytes = jpeg_bytes(4000, 3000, Some(6));
        for _ in 0..4 {
            let start = std::time::Instant::now();
            let old = fit(jpeg_scaled(&bytes, 4000, 3000, 192).unwrap(), 192);
            let before = start.elapsed();
            let start = std::time::Instant::now();
            let new = fit(windows_jpeg(&worker, &bytes, 4000, 3000, 192).unwrap(), 192);
            eprintln!("12 MP scaled JPEG: Rust {before:?}, native {:?}", start.elapsed());
            assert_eq!((old.width(), old.height()), (new.width(), new.height()));
        }
    }

    /// A big JPEG is decoded at a quarter of its size here, the smallest reduction that still
    /// covers a 512 px thumbnail.
    #[test]
    fn large_jpegs_decode_at_a_reduced_size() {
        let _turn = BIG.lock();
        let bytes = jpeg_bytes(4000, 3000, Some(6));
        let image = jpeg_scaled(&bytes, 4000, 3000, 512).expect("a reduced decode");
        assert_eq!((image.width(), image.height()), (1000, 750));
    }

    /// The pixels turn too: the top-left of the upright thumbnail is the original's bottom-left.
    #[test]
    fn a_shrunk_photo_is_turned_the_right_way() {
        let mut img = image::RgbImage::from_pixel(1200, 800, image::Rgb([0, 0, 255]));
        for y in 600..800 {
            for x in 0..300 {
                img.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&img)
            .unwrap();
        let mut tagged = jpeg_bytes(8, 8, Some(6));
        // Same EXIF header, this image's data.
        let header = 4 + usize::from(u16::from_be_bytes([tagged[4], tagged[5]]));
        tagged.truncate(header);
        tagged.extend_from_slice(&jpeg[2..]);
        let t = decode_thumbnail(&tagged, 120).unwrap();
        assert_eq!((t.width, t.height), (80, 120));
        let px = &t.rgba[..4];
        assert!(px[0] > 200 && px[2] < 60, "top-left is red: {px:?}");
    }

    /// Shrinking a PNG while it is read gives the very pixels of decoding it whole first.
    #[test]
    fn streamed_png_matches_decoding_it_whole() {
        let noise = |x: u32, y: u32| (x.wrapping_mul(31) ^ y.wrapping_mul(17)) as u8;
        for (w, h, side) in [(800, 600, 192), (613, 977, 256), (1999, 37, 96), (193, 192, 192)] {
            let rgba = RgbaImage::from_fn(w, h, |x, y| {
                Rgba([noise(x, y), x as u8, y as u8, noise(y, x)])
            });
            let rgba = DynamicImage::ImageRgba8(rgba);
            for whole in [DynamicImage::ImageRgb8(rgba.to_rgb8()), rgba] {
                let mut bytes = Cursor::new(Vec::new());
                whole.write_to(&mut bytes, ImageFormat::Png).unwrap();
                let bytes = bytes.into_inner();
                let streamed = png_scaled(&bytes, side).expect("a plain PNG is streamed");
                assert_eq!(streamed, fit(whole, side), "{w}x{h} at {side}");
                assert!(png_scaled(&bytes[..bytes.len() / 2], side).is_none(), "cut short");
                assert!(decode_thumbnail(&bytes[..bytes.len() / 2], side).is_err());
            }
        }
        assert!(png_scaled(&png_bytes(100, 80), 192).is_none(), "small enough already");
    }

    /// A 4K screenshot is never held whole, so several can be read side by side.
    #[test]
    fn a_large_png_takes_little_memory() {
        let _turn = BIG.lock();
        let bytes = png_bytes(3840, 2160);
        let (thumb, peak) = crate::alloc_peak::during(|| decode_thumbnail(&bytes, 192).unwrap());
        assert_eq!((thumb.width, thumb.height), (192, 108));
        let whole = 3840 * 2160 * 4;
        assert!(peak < whole / 4, "peak {} KB of {}", peak >> 10, whole >> 10);
    }

    /// Big images that must be decoded at full size take turns instead of all being held at once.
    #[test]
    fn large_images_decode_one_at_a_time() {
        let _turn = BIG.lock();
        // 16-bit pixels are not shrunk while they are read.
        let img = image::ImageBuffer::from_pixel(2000, 2000, Rgba([9u16, 90, 900, 9000]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba16(img).write_to(&mut bytes, ImageFormat::Png).unwrap();
        let bytes = bytes.into_inner();
        let start = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    start.wait();
                    decode_thumbnail(&bytes, 256).unwrap();
                });
            }
        });
        assert_eq!(probe::MOST.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    pub(crate) fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, _| Rgba([(x % 256) as u8, 10, 200, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn shrinks_keeping_aspect_ratio() {
        let t = decode_thumbnail(&png_bytes(800, 400), THUMBNAIL_SIZE).unwrap();
        assert_eq!((t.width, t.height), (192, 96));
        assert_eq!(t.rgba.len(), 192 * 96 * 4);
    }

    #[test]
    fn photo_keeps_the_original_size() {
        let p = decode_photo(&png_bytes(800, 400), THUMBNAIL_SIZE).unwrap();
        assert_eq!((p.width, p.height), (800, 400));
        assert_eq!((p.image.width, p.image.height), (192, 96));
        assert_eq!(p.info, None);
    }

    /// Portrait phone photo: pixels are landscape and EXIF says rotate 90 degrees.
    #[test]
    fn jpeg_is_turned_upright_and_exif_is_read() {
        use image::codecs::jpeg::JpegEncoder;
        let img = RgbaImage::from_pixel(40, 20, Rgba([200, 30, 30, 255]));
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .encode_image(&DynamicImage::ImageRgba8(img).to_rgb8())
            .unwrap();
        // Insert APP1 (Exif) after SOI: orientation 6 = rotate 90 clockwise, plus camera info.
        let mut exif = crate::exif::tests::sample();
        let tiff = exif.split_off(6);
        let mut tiff = with_orientation(&tiff, 6);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.append(&mut tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        out.extend(app1);
        out.extend_from_slice(&jpeg[2..]);
        let p = decode_photo(&out, 1000).unwrap();
        assert_eq!((p.width, p.height), (20, 40), "portrait after rotation");
        assert_eq!(decode_thumbnail(&out, 1000).unwrap(), p.image);
        assert_eq!(
            p.info.and_then(|i| i.camera).as_deref(),
            Some("Canon EOS R6")
        );
    }

    /// Adds an orientation field to IFD0 of the sample EXIF (big-endian).
    fn with_orientation(tiff: &[u8], orientation: u16) -> Vec<u8> {
        // The sample IFD0 is at offset 8 with 3 entries; making it 4 inserts 12 bytes, shifting
        // every later offset by 12.
        let mut out = tiff[..8].to_vec();
        out.extend_from_slice(&4u16.to_be_bytes());
        let shift = 12u32;
        for i in 0..3 {
            let entry = &tiff[10 + i * 12..22 + i * 12];
            let mut e = entry.to_vec();
            let kind = u16::from_be_bytes([e[2], e[3]]);
            let count = u32::from_be_bytes([e[4], e[5], e[6], e[7]]);
            let inline = kind == 2 && count <= 4;
            if !inline {
                let v = u32::from_be_bytes([e[8], e[9], e[10], e[11]]) + shift;
                e[8..12].copy_from_slice(&v.to_be_bytes());
            }
            out.extend(e);
        }
        out.extend_from_slice(&0x0112u16.to_be_bytes());
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&orientation.to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        // IFD0's next-IFD pointer and the data after it; offsets inside the Exif IFD shift too.
        out.extend_from_slice(&tiff[46..50]);
        let exif_at = 50usize;
        let count = u16::from_be_bytes([tiff[exif_at], tiff[exif_at + 1]]);
        out.extend_from_slice(&tiff[exif_at..exif_at + 2]);
        for i in 0..usize::from(count) {
            let start = exif_at + 2 + i * 12;
            let mut e = tiff[start..start + 12].to_vec();
            let kind = u16::from_be_bytes([e[2], e[3]]);
            let count = u32::from_be_bytes([e[4], e[5], e[6], e[7]]);
            let size = match kind {
                2 => count,
                3 => count * 2,
                _ => count * 8,
            };
            if size > 4 {
                let v = u32::from_be_bytes([e[8], e[9], e[10], e[11]]) + shift;
                e[8..12].copy_from_slice(&v.to_be_bytes());
            }
            out.extend(e);
        }
        out.extend_from_slice(&tiff[exif_at + 2 + usize::from(count) * 12..]);
        out
    }

    #[test]
    fn source_size_covers_the_physical_size() {
        assert_eq!(source_size(48., 1.), 96, "never below the smallest step");
        assert_eq!(source_size(88., 1.), 96);
        assert_eq!(source_size(88., 1.5), 192);
        assert_eq!(source_size(88., 2.), 192);
        assert_eq!(source_size(192., 1.), 192);
        assert_eq!(source_size(192., 1.25), 256);
        assert_eq!(source_size(192., 2.), 384);
        assert_eq!(source_size(256., 3.), 768);
        assert_eq!(source_size(665., 3.), 1024, "capped at the largest step");
        // A scale below 1 still decodes at least the logical size.
        assert_eq!(source_size(120., 0.5), 128);
    }

    #[test]
    fn small_images_are_not_enlarged() {
        let t = decode_thumbnail(&png_bytes(16, 8), THUMBNAIL_SIZE).unwrap();
        assert_eq!((t.width, t.height), (16, 8));
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(matches!(
            decode_thumbnail(b"not an image", THUMBNAIL_SIZE),
            Err(DecodeError::Format { .. })
        ));
        // Garbage after the PNG header.
        let mut bytes = png_bytes(4, 4);
        bytes.truncate(40);
        assert!(decode_thumbnail(&bytes, THUMBNAIL_SIZE).is_err());
    }

    /// Peak memory while three threads (as many as the thumbnail loader runs) make 256 px grid
    /// thumbnails of the JPEGs in `GHO_PHOTOS` (default `%TEMP%\gho-test-d1-photos`). Run with
    /// `cargo nextest run -p arke-core --run-ignored only --no-capture -E 'test(thumbnail_peak_memory)'`.
    #[cfg(windows)]
    #[test]
    #[ignore = "benchmark: decodes a folder of photos of your own"]
    #[allow(
        clippy::print_stderr,
        reason = "a benchmark run by hand prints its numbers"
    )]
    fn thumbnail_peak_memory() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = std::env::var_os("GHO_PHOTOS").map_or_else(
            || std::env::temp_dir().join("gho-test-d1-photos"),
            std::path::PathBuf::from,
        );
        let files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
            .collect();
        assert!(!files.is_empty(), "no photos in {}", dir.display());
        let (_, private_before) = process_memory();
        let next = AtomicUsize::new(0);
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let bytes = std::fs::read(path).unwrap();
                        decode_thumbnail(&bytes, 256).unwrap();
                    }
                });
            }
        });
        let took = started.elapsed();
        let (peak_private, _) = process_memory();
        eprintln!(
            "{} photos, 3 threads, 256 px: {took:?}; peak private {} MB (private {} MB before)",
            files.len(),
            peak_private >> 20,
            private_before >> 20
        );
    }

    /// Peak private bytes and private bytes of this process.
    #[cfg(windows)]
    fn process_memory() -> (u64, u64) {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;
        let cb = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap();
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb,
            ..Default::default()
        };
        // SAFETY: a pseudo handle that needs no closing; `counters` has the size given.
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, cb) }.unwrap();
        (
            counters.PeakPagefileUsage as u64,
            counters.PagefileUsage as u64,
        )
    }
}
