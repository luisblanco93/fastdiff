//! Pictures from SVG text. An SVG comes from a repository, so it is untrusted: it may not name
//! other files or embed pictures, and its source, nesting, text, layers, size and drawing time
//! are bounded. A release build ends on a panic or a stack overflow, so nothing here can recover
//! from one; `svg_check` refuses what would cause it. An SVG must never reach the SVG loader of
//! `egui_extras`, whose options let it open any file.
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::Duration,
};

use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Group, ImageHrefResolver, Node, Options, Tree, fontdb},
};

use super::{
    image::{ImageContent, LFS_MESSAGE, LFS_POINTER, LoadedImage},
    svg_check::is_drawable,
};

const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
const TOO_LARGE: &str = "SVG exceeds the 2 MiB preview limit";
const UNREADABLE: &str = "This SVG is damaged or not supported";
const TOO_COMPLEX: &str = "This SVG is too complex to preview";
/// Drawing cannot be interrupted. After this long its thread is left to finish on its own.
const TIME_LIMIT: Duration = Duration::from_secs(5);
/// Drawings that may run at once, over all tabs and including abandoned ones.
const MAX_RUNNING: usize = 4;
/// Each nested layer needs a canvas of its own, up to 16 MiB.
const MAX_LAYERS: usize = 16;
const MAX_FILTERS: usize = 64;
/// Drawn at twice its size, so it stays sharp on dense screens and when the interface is zoomed.
const SHARPNESS: f32 = 2.0;
/// Longest side of the drawn picture.
const MAX_SIDE: u32 = 2048;
/// Nested groups recurse in the parser and the renderer.
const STACK_BYTES: usize = 32 * 1024 * 1024;
/// Families that stand in for the generic ones when the system has none of the usual fonts.
const SANS_FAMILIES: [&str; 6] = [
    "Arial",
    "Liberation Sans",
    "DejaVu Sans",
    "Noto Sans",
    "Ubuntu",
    "Helvetica",
];

struct Drawn {
    pixels: egui::ColorImage,
    width: u32,
    height: u32,
}

pub(crate) fn is_svg_path(path: &str) -> bool {
    path.rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("svg"))
}

pub(super) fn draw_to_content(bytes: &[u8], name: &str, context: &egui::Context) -> ImageContent {
    let texture_side = context.input(|input| input.max_texture_side) as u32;
    match draw(bytes, MAX_SIDE.min(texture_side.max(1))) {
        Ok(drawn) => ImageContent::Loaded(LoadedImage {
            texture: context.load_texture(name, drawn.pixels, egui::TextureOptions::LINEAR),
            width: drawn.width,
            height: drawn.height,
            bytes: bytes.len(),
        }),
        Err(message) => ImageContent::Message(message.into()),
    }
}

fn draw(bytes: &[u8], max_side: u32) -> Result<Drawn, &'static str> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(TOO_LARGE);
    }
    if bytes.starts_with(LFS_POINTER) {
        return Err(LFS_MESSAGE);
    }
    // Text only: `Tree::from_data` would also unpack a compressed SVG, without a size limit.
    let text = std::str::from_utf8(bytes).map_err(|_| UNREADABLE)?;
    let text = text.trim_start_matches('\u{feff}');
    if !is_drawable(text) {
        return Err(TOO_COMPLEX);
    }
    let text = text.to_owned();
    run_bounded(TIME_LIMIT, move || render(&text, max_side))
}

/// Runs `work` on a thread with a larger stack and gives up on it after `limit`.
fn run_bounded<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
) -> Result<T, &'static str> {
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    if RUNNING.fetch_add(1, Ordering::AcqRel) >= MAX_RUNNING {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        return Err(TOO_COMPLEX);
    }
    let running = Running;
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("fastdiff-svg".into())
        .stack_size(STACK_BYTES)
        .spawn(move || {
            let _running = running;
            let _ = sender.send(work());
        })
        .map_err(|_| UNREADABLE)?;
    receiver.recv_timeout(limit).map_err(|error| match error {
        RecvTimeoutError::Timeout => TOO_COMPLEX,
        RecvTimeoutError::Disconnected => UNREADABLE,
    })?
}

/// The deepest nesting of layers, and the number of filters, including those inside masks.
fn layers(group: &Group) -> (usize, usize) {
    let masked = group.mask().map(|mask| layers(mask.root()));
    let (depth, filters) = group
        .children()
        .iter()
        .filter_map(|node| match node {
            Node::Group(child) => Some(layers(child)),
            _ => None,
        })
        .chain(masked)
        .fold((0, 0), |(depth, filters), (inner, more)| {
            (depth.max(inner), filters + more)
        });
    (
        depth + usize::from(group.should_isolate()),
        filters + group.filters().len(),
    )
}

fn render(text: &str, max_side: u32) -> Result<Drawn, &'static str> {
    let tree = Tree::from_str(text, &options(text)).map_err(|_| UNREADABLE)?;
    let (depth, filters) = layers(tree.root());
    if depth > MAX_LAYERS || filters > MAX_FILTERS {
        return Err(TOO_COMPLEX);
    }
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = SHARPNESS.min(max_side as f32 / width.max(height));
    let pixels = |side: f32| ((side * scale).round() as u32).clamp(1, max_side);
    let size = [pixels(width), pixels(height)];
    let mut pixmap = Pixmap::new(size[0], size[1]).ok_or(UNREADABLE)?;
    let transform = Transform::from_scale(size[0] as f32 / width, size[1] as f32 / height);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(Drawn {
        pixels: egui::ColorImage::from_rgba_premultiplied(
            size.map(|side| side as usize),
            pixmap.data(),
        ),
        width: (width.round() as u32).max(1),
        height: (height.round() as u32).max(1),
    })
}

/// No `<image>` is drawn: one that names a file would read it, and embedded data would be unpacked
/// without a limit.
fn options(text: &str) -> Options<'static> {
    Options {
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        fontdb: if text.contains("text") {
            system_fonts()
        } else {
            Arc::default()
        },
        ..Options::default()
    }
}

/// The fonts of the computer, listed once, when the first SVG with text is drawn.
fn system_fonts() -> Arc<fontdb::Database> {
    static FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    Arc::clone(FONTS.get_or_init(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        fill_generic_families(&mut fonts);
        Arc::new(fonts)
    }))
}

/// Text is dropped when no font matches, so every generic family must name an installed font.
fn fill_generic_families(fonts: &mut fontdb::Database) {
    let installed = |fonts: &fontdb::Database, family| {
        fonts
            .query(&fontdb::Query {
                families: &[family],
                ..Default::default()
            })
            .is_some()
    };
    let fallback = SANS_FAMILIES
        .into_iter()
        .find(|name| installed(fonts, fontdb::Family::Name(name)))
        .map(str::to_owned)
        .or_else(|| {
            let face = fonts.faces().next()?;
            face.families.first().map(|(name, _)| name.clone())
        });
    let Some(fallback) = fallback else { return };
    if !installed(fonts, fontdb::Family::Serif) {
        fonts.set_serif_family(fallback.clone());
    }
    if !installed(fonts, fontdb::Family::SansSerif) {
        fonts.set_sans_serif_family(fallback.clone());
    }
    if !installed(fonts, fontdb::Family::Monospace) {
        fonts.set_monospace_family(fallback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(attributes: &str, body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attributes}>{body}</svg>"#
        )
    }

    fn is_blank(drawn: &Drawn) -> bool {
        drawn.pixels.pixels.iter().all(|pixel| pixel.a() == 0)
    }

    #[test]
    fn svg_draws_within_limits_and_never_opens_the_files_it_names() {
        let rect = r#"<rect width="100%" height="100%" fill="red"/>"#;
        let icon = draw(svg(r#"width="16" height="8""#, rect).as_bytes(), 2048).unwrap();
        assert_eq!((icon.width, icon.height), (16, 8));
        assert_eq!(icon.pixels.size, [32, 16]);
        assert_eq!(icon.pixels.pixels[0], egui::Color32::RED);
        // A huge or very thin picture is capped, and captioned with its own size.
        let huge = draw(svg(r#"width="90000" height="3""#, rect).as_bytes(), 512).unwrap();
        assert_eq!((huge.width, huge.height), (90_000, 3));
        assert_eq!(huge.pixels.size, [512, 1]);

        // The named file is a valid picture, so only the switched-off lookup keeps it out.
        let directory = tempfile::tempdir().unwrap();
        let secret = directory.path().join("secret.svg");
        std::fs::write(&secret, svg(r#"width="16" height="16""#, rect)).unwrap();
        for link in ["href", "xlink:href"] {
            let image = format!(
                r#"<image {link}="{}" width="16" height="16"/>"#,
                secret.display()
            );
            let drawn = draw(svg(r#"width="16" height="16""#, &image).as_bytes(), 64).unwrap();
            assert!(is_blank(&drawn), "{link}");
        }

        // Enough nesting to overflow any stack, and layers that would each need a large canvas.
        let nest = |open: &str, count| {
            let body = format!("{}{rect}{}", open.repeat(count), "</g>".repeat(count));
            draw(svg(r#"width="16" height="16""#, &body).as_bytes(), 64).err()
        };
        assert_eq!(nest("<g>", 200_000), Some(TOO_COMPLEX));
        assert_eq!(nest(r#"<g opacity="0.5">"#, MAX_LAYERS), None);
        assert_eq!(
            nest(r#"<g opacity="0.5">"#, MAX_LAYERS + 1),
            Some(TOO_COMPLEX)
        );
        // A drawing that takes too long is given up.
        let (_open, wait) = mpsc::channel::<()>();
        let stuck = move || wait.recv().map_err(|_| UNREADABLE);
        assert_eq!(
            run_bounded(Duration::from_millis(20), stuck),
            Err(TOO_COMPLEX)
        );
        for broken in [b"".as_slice(), b"<svg", b"plain", b"\x1f\x8b\x08", b"\xff"] {
            assert!(draw(broken, 64).is_err());
        }
        assert_eq!(draw(LFS_POINTER, 64).err(), Some(LFS_MESSAGE));
        assert_eq!(
            draw(&vec![b' '; MAX_SVG_BYTES + 1], 64).err(),
            Some(TOO_LARGE)
        );

        // A computer without any font draws no words; everywhere else an unknown family falls back.
        let words = r#"<text x="2" y="20" font-family="No Such Font">build</text>"#;
        let drawn = draw(svg(r#"width="80" height="30""#, words).as_bytes(), 256).unwrap();
        assert_eq!(is_blank(&drawn), system_fonts().is_empty());
    }
}
