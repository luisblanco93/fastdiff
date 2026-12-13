//! Pictures for the viewer. Fetching and decoding happen on the worker thread; the helper only
//! moves bytes. Decoding is bounded before any pixel is allocated, because release builds abort
//! on a panic and a hostile or damaged file must end as a message for its own side.
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Cursor,
};

use ::image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Limits, metadata::Orientation};
use fastdiff_cli::{Backend, Error as BackendError};
use fastdiff_core::{
    CancelToken, Comparison, DiffDocument, IMAGE_TOO_LARGE, ImageSource, MAX_IMAGE_BYTES,
};

use std::sync::Arc;

use super::{Event, PreparedDocument, Shared, emit};

const MAX_PIXELS: u64 = 64_000_000;
const DECODE_ALLOC_BYTES: u64 = 512 * 1024 * 1024;
/// Longest side kept for a single picture and for each picture of a comparison.
const SINGLE_SIDE: u32 = 4096;
const COMPARISON_SIDE: u32 = 2048;
pub(super) const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1";
pub(super) const LFS_MESSAGE: &str =
    "This file is a Git LFS pointer, not the image. Run git lfs pull.";

/// A decoded picture on the GPU, with the facts of the original shown in its caption.
pub struct LoadedImage {
    pub texture: egui::TextureHandle,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

pub enum ImageContent {
    Loaded(LoadedImage),
    Message(String),
}

/// The pictures of one comparison. `single` marks a picture shown on its own (Source), whose
/// caption has no Before or After prefix.
#[derive(Default)]
pub struct ComparisonImages {
    pub before: Option<ImageContent>,
    pub after: Option<ImageContent>,
    pub single: bool,
}

impl ComparisonImages {
    pub fn is_empty(&self) -> bool {
        self.before.is_none() && self.after.is_none()
    }
}

/// Identity of an image document; the bytes themselves are not retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageKey {
    path: String,
    len: usize,
    hash: u64,
}

impl ImageKey {
    pub(crate) fn new(path: &str, bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self {
            path: path.to_owned(),
            len: bytes.len(),
            hash: hasher.finish(),
        }
    }
}

struct Decoded {
    pixels: egui::ColorImage,
    width: u32,
    height: u32,
}

/// Fetch and decode every picture a diff names. `None` when the work was cancelled.
pub(super) fn prepare_diff(
    backend: &Backend,
    document: DiffDocument,
    context: &egui::Context,
    token: &CancelToken,
) -> Option<PreparedDocument> {
    let mut retry = false;
    let mut images = Vec::with_capacity(document.comparisons.len());
    for comparison in &document.comparisons {
        let mut slots = ComparisonImages::default();
        let (before, after) = comparison.images.as_ref().map_or((None, None), |sides| {
            (sides.before.as_ref(), sides.after.as_ref())
        });
        for (source, side, slot) in [
            (before, "before", &mut slots.before),
            (after, "after", &mut slots.after),
        ] {
            let Some(source) = source else { continue };
            let name = format!("{} {side}", comparison.label);
            let (content, transient) = load(backend, source, &name, context, token);
            *slot = Some(content);
            retry |= transient;
            if token.is_cancelled() {
                return None;
            }
        }
        images.push(slots);
    }
    let mut prepared = PreparedDocument::new(document, token);
    prepared.images = images;
    prepared.retry_images = retry;
    (!token.is_cancelled()).then_some(prepared)
}

/// Content and whether an explicit refresh should read it again. The automatic poll never does:
/// an edit changes the patch and a reconnect drops the document, so both already reload it.
fn load(
    backend: &Backend,
    source: &ImageSource,
    name: &str,
    context: &egui::Context,
    token: &CancelToken,
) -> (ImageContent, bool) {
    match backend.image(source, token) {
        Ok(data) => (
            decode_to_content(&data.bytes, name, COMPARISON_SIDE, context),
            false,
        ),
        Err(error) => read_failure(&error),
    }
}

fn read_failure(error: &BackendError) -> (ImageContent, bool) {
    let text = error.to_string();
    if text.contains(IMAGE_TOO_LARGE) {
        return (ImageContent::Message(IMAGE_TOO_LARGE.into()), false);
    }
    (
        ImageContent::Message(format!("Image unavailable: {text}")),
        true,
    )
}

/// Reload a picture opened by itself and publish it. The same `Arc` is kept while the path, the
/// length and a hash of the bytes are unchanged, so the poll does not decode it again. Returns
/// whether a document was published.
pub(super) fn poll_document(
    backend: &Backend,
    path: &str,
    generation: u64,
    shared: &Shared,
    context: &egui::Context,
    token: &CancelToken,
    current: &mut Option<Arc<PreparedDocument>>,
) -> bool {
    let source = ImageSource::File { path: path.into() };
    let data = match backend.image(&source, token) {
        Ok(data) if !token.is_cancelled() => data,
        Err(error) if !token.is_cancelled() => {
            let message = error.to_string();
            emit(
                shared,
                context,
                Event::Error {
                    generation,
                    message,
                },
            );
            return false;
        }
        _ => return false,
    };
    let canonical = data.path.unwrap_or_else(|| path.to_owned());
    emit(
        shared,
        context,
        Event::Availability {
            generation,
            available: true,
        },
    );
    emit(
        shared,
        context,
        Event::DocumentPath {
            generation,
            path: canonical.clone(),
        },
    );
    let key = ImageKey::new(&canonical, &data.bytes);
    let document = match current {
        Some(current) if current.is_document && current.image_key.as_ref() == Some(&key) => {
            Arc::clone(current)
        }
        _ => Arc::new(single_document(&canonical, &data.bytes, context, token)),
    };
    if token.is_cancelled() {
        return false;
    }
    *current = Some(Arc::clone(&document));
    emit(
        shared,
        context,
        Event::Diff {
            generation,
            document,
        },
    );
    true
}

/// A picture opened by itself (`fastdiff logo.png`).
pub(super) fn single_document(
    path: &str,
    bytes: &[u8],
    context: &egui::Context,
    token: &CancelToken,
) -> PreparedDocument {
    let content = decode_to_content(bytes, "full file", SINGLE_SIDE, context);
    let document = DiffDocument {
        comparisons: vec![Comparison {
            label: "Full file".into(),
            patch: String::new(),
            rows: Vec::new(),
            summary: None,
            images: Some(fastdiff_core::ImageSides {
                before: None,
                after: Some(ImageSource::File { path: path.into() }),
            }),
        }],
    };
    let mut prepared = PreparedDocument::new(document, token);
    prepared.is_document = true;
    prepared.images = vec![ComparisonImages {
        before: None,
        after: Some(content),
        single: true,
    }];
    prepared.image_key = Some(ImageKey::new(path, bytes));
    prepared
}

pub(super) fn decode_to_content(
    bytes: &[u8],
    name: &str,
    long_side: u32,
    context: &egui::Context,
) -> ImageContent {
    let texture_side = context.input(|input| input.max_texture_side) as u32;
    match decode(bytes, long_side.min(texture_side.max(1))) {
        Ok(decoded) => ImageContent::Loaded(LoadedImage {
            texture: context.load_texture(name, decoded.pixels, egui::TextureOptions::LINEAR),
            width: decoded.width,
            height: decoded.height,
            bytes: bytes.len(),
        }),
        Err(message) => ImageContent::Message(message),
    }
}

/// Decode within the limits and shrink to `long_side`. The reported size is the original one,
/// after the EXIF orientation is applied.
fn decode(bytes: &[u8], long_side: u32) -> Result<Decoded, String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(IMAGE_TOO_LARGE.into());
    }
    if bytes.starts_with(LFS_POINTER) {
        return Err(LFS_MESSAGE.into());
    }
    let unsupported = || "This image is damaged or in an unsupported format".to_owned();
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| unsupported())?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| unsupported())?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(unsupported());
    }
    if pixels > MAX_PIXELS {
        return Err(format!(
            "Image is {width} × {height}, over the 64 megapixel limit"
        ));
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| match error {
        ImageError::Limits(_) => "Image needs too much memory to show".to_owned(),
        _ => unsupported(),
    })?;
    // Shrink first: turning the picture copies it, and the copy should be the small one.
    if width.max(height) > long_side {
        image = image.thumbnail(long_side, long_side);
    }
    image.apply_orientation(orientation);
    let (width, height) = if turns_sideways(orientation) {
        (height, width)
    } else {
        (width, height)
    };
    let rgba = image.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(Decoded {
        pixels: egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
        width,
        height,
    })
}

fn turns_sideways(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::image::{ImageBuffer, ImageFormat, Rgba};

    fn encoded(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let rgba = ImageBuffer::from_fn(width, height, |x, y| {
            Rgba([(x * 7) as u8, (y * 11) as u8, 128, 255])
        });
        let image = match format {
            // JPEG has no alpha channel.
            ImageFormat::Jpeg => DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8()),
            _ => DynamicImage::ImageRgba8(rgba),
        };
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for byte in data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// A PNG that declares its size but carries no pixels: enough to reach the size check.
    fn declared_png(width: u32, height: u32) -> Vec<u8> {
        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        header.extend([8, 0, 0, 0, 0]);
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [(b"IHDR", header), (b"IDAT", vec![0x78, 0x9c])] {
            bytes.extend((data.len() as u32).to_be_bytes());
            let body = [kind.as_slice(), &data].concat();
            bytes.extend(&body);
            bytes.extend(crc32(&body).to_be_bytes());
        }
        bytes
    }

    #[test]
    fn every_format_decodes_and_unusable_data_becomes_a_message() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Bmp,
            ImageFormat::Ico,
        ] {
            let decoded = decode(&encoded(format, 24, 16), 4096)
                .unwrap_or_else(|message| panic!("{format:?}: {message}"));
            assert_eq!((decoded.width, decoded.height), (24, 16), "{format:?}");
            assert_eq!(decoded.pixels.size, [24, 16], "{format:?}");
        }
        // Shrunk to fit the cap, but captioned with the original size.
        let decoded = decode(&encoded(ImageFormat::Png, 300, 100), 128).unwrap();
        assert_eq!((decoded.width, decoded.height), (300, 100));
        assert_eq!(decoded.pixels.size, [128, 43]);
        let small = decode(&encoded(ImageFormat::Png, 8, 8), 128).unwrap();
        assert_eq!(small.pixels.size, [8, 8], "never enlarged");
        // A photo tagged "turn right" is turned, also when it is shrunk first.
        let jpeg = encoded(ImageFormat::Jpeg, 300, 100);
        let exif = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let turned = [&jpeg[..2], exif.as_slice(), &jpeg[2..]].concat();
        let decoded = decode(&turned, 128).unwrap();
        assert_eq!((decoded.width, decoded.height), (100, 300));
        assert_eq!(decoded.pixels.size, [43, 128]);
        let lfs = b"version https://git-lfs.github.com/spec/v1\noid sha256:ab\nsize 9\n";
        let broken = [b"\x89PNG\r\n\x1a\nGARBAGE".as_slice(), b"", b"plain text"];
        let messages = [lfs.as_slice()]
            .into_iter()
            .chain(broken)
            .map(|bytes| decode(bytes, 4096).err().expect("must fail"))
            .collect::<Vec<_>>();
        assert!(messages[0].contains("LFS"), "{}", messages[0]);
        assert!(
            messages[1..].iter().all(|m| m.contains("damaged")),
            "{messages:?}"
        );
        let huge = decode(&declared_png(9_000, 8_000), 4096).err().unwrap();
        assert!(huge.contains("64 megapixel"), "{huge}");
        let limit = decode(&vec![0; MAX_IMAGE_BYTES + 1], 4096).err().unwrap();
        assert!(limit.contains("10 MiB"), "{limit}");
        // The documented 64 megapixel boundary itself is allowed to start decoding.
        let edge = decode(&declared_png(8_000, 8_000), 4096).err().unwrap();
        assert!(!edge.contains("megapixel"), "{edge}");
    }
}
