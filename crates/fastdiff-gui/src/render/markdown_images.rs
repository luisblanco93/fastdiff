//! Finds the local images of a Markdown document and hands loaded ones to `egui_commonmark`.
//!
//! The viewer gives every image without a scheme the `PREVIEW_SCHEME` prefix. `PreviewLoader`
//! answers exactly those addresses, only from pictures the worker already loaded, so drawing a
//! preview never reads a file. Images from the web keep their own scheme and stay placeholders.

use super::{markdown::is_local_link, markdown_blocks::parser_options};
use crate::worker::image::LoadedImage;
use egui::{
    load::{LoadError, SizeHint, SizedTexture, TextureLoadResult, TextureLoader, TexturePoll},
    mutex::Mutex,
};
use pulldown_cmark::{Event, Parser, Tag};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

pub(crate) const PREVIEW_SCHEME: &str = "fastdiff-preview://";

/// The loaded pictures of one document by `ImageRef::key`. A missing key draws a placeholder.
pub(crate) type PreviewImages = HashMap<String, LoadedImage>;

/// One local image a document shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageRef {
    /// The address the viewer asks for, without the scheme.
    pub(crate) key: String,
    /// The path as written in the document.
    pub(crate) link: String,
}

/// An `<img>` tag: where it is, and the attributes that matter here.
#[derive(Debug, PartialEq)]
struct ImgTag {
    span: Range<usize>,
    src: String,
    alt: String,
    /// The `width` attribute, when it is a number of pixels.
    width: Option<u32>,
}

impl ImgTag {
    /// Holds only characters that mean nothing in Markdown, and the width the picture is shown at.
    fn key(&self) -> String {
        let encoded = self
            .src
            .bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'/' | b'-' => {
                    char::from(byte).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect::<String>();
        format!("img:{}:{encoded}", self.width.unwrap_or(0))
    }
}

fn key_width(key: &str) -> Option<f32> {
    let width = key.strip_prefix("img:")?.split(':').next()?;
    width.parse().ok().filter(|width| *width > 0.0)
}

fn find_ignoring_case(text: &str, needle: &str) -> Option<usize> {
    text.as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// The attributes of a tag, after its name, and the length up to and including its `>`.
fn attributes(text: &str) -> Option<(Vec<(String, String)>, usize)> {
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some((found, text.len() - after.len()));
        }
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))?;
        let name = rest[..end].to_ascii_lowercase();
        // A stray `=` is not a name; step over it.
        rest = &rest[end.max(usize::from(end == 0))..];
        let Some(value) = rest.trim_start().strip_prefix('=').filter(|_| end > 0) else {
            found.push((name, String::new()));
            continue;
        };
        let value = value.trim_start();
        let (value, after) = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split_once(quote)?,
            _ => value.split_at(value.find(|c: char| c.is_whitespace() || c == '>')?),
        };
        let value = value.replace("&quot;", "\"").replace("&amp;", "&");
        found.push((name, value));
        rest = after;
    }
}

/// The `<img>` tags in HTML source that name a local file. Comments are skipped.
fn local_tags(html: &str) -> Vec<ImgTag> {
    const NAME: &str = "<img";
    const COMMENT: &str = "<!--";
    let mut tags = Vec::new();
    let mut at = 0;
    while let Some(offset) = html[at..].find('<') {
        let start = at + offset;
        let rest = &html[start..];
        at = start + 1;
        if rest.starts_with(COMMENT) {
            let Some(end) = rest.find("-->") else { break };
            at = start + end;
            continue;
        }
        let is_img = rest
            .get(..NAME.len())
            .is_some_and(|name| name.eq_ignore_ascii_case(NAME))
            && rest[NAME.len()..].starts_with(|c: char| c.is_whitespace() || c == '/');
        if !is_img {
            continue;
        }
        // An unfinished tag runs to the end of the source, so no tag can follow it.
        let Some((found, length)) = attributes(&rest[NAME.len()..]) else {
            break;
        };
        let value = |name: &str| {
            found
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.trim().to_owned())
        };
        let end = start + NAME.len() + length;
        at = end;
        let Some(src) = value("src").filter(|src| is_local_link(src)) else {
            continue;
        };
        let width = value("width").and_then(|width| width.trim_end_matches("px").parse().ok());
        tags.push(ImgTag {
            span: start..end,
            src,
            alt: value("alt").unwrap_or_default(),
            width,
        });
    }
    tags
}

pub(crate) fn has_local_tags(text: &str) -> bool {
    find_ignoring_case(text, "<img").is_some() && !local_tags(text).is_empty()
}

/// The document with each inline local `<img>` written as a Markdown image, which the viewer can
/// draw, and every local image of the document once. A tag in an HTML block stays in the text,
/// because Markdown is not read there; `show_html` draws it. Tags in code are not tags.
pub(crate) fn scan(text: &str) -> (String, Vec<ImageRef>) {
    let mut images: Vec<ImageRef> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |key: String, link: String| {
        if seen.insert(key.clone()) {
            images.push(ImageRef { key, link });
        }
    };
    let mut rewritten = String::with_capacity(text.len());
    let mut copied = 0;
    for (event, range) in Parser::new_ext(text, parser_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) if is_local_link(&dest_url) => {
                add(dest_url.to_string(), dest_url.to_string());
            }
            Event::Start(Tag::HtmlBlock) => {
                for tag in local_tags(&text[range]) {
                    add(tag.key(), tag.src);
                }
            }
            Event::InlineHtml(_) => {
                for tag in local_tags(&text[range.clone()]) {
                    rewritten.push_str(&text[copied..range.start + tag.span.start]);
                    let alt = tag
                        .alt
                        .replace(|c: char| c.is_ascii_punctuation() || c.is_whitespace(), " ");
                    rewritten.push_str(&format!("![{}]({})", alt.trim(), tag.key()));
                    copied = range.start + tag.span.end;
                    add(tag.key(), tag.src);
                }
            }
            _ => {}
        }
    }
    rewritten.push_str(&text[copied..]);
    (rewritten, images)
}

/// Draws an HTML block: its local images as pictures and everything else as text, as before.
pub(crate) fn show_html(ui: &mut egui::Ui, html: &str) {
    let text = |ui: &mut egui::Ui, part: &str| {
        let part = part.trim();
        if !part.is_empty() {
            ui.label(part);
        }
    };
    ui.vertical(|ui| {
        let mut shown = 0;
        for tag in local_tags(html) {
            text(ui, &html[shown..tag.span.start]);
            shown = tag.span.end;
            let width = ui.available_width();
            let image = ui.add(
                egui::Image::from_uri(format!("{PREVIEW_SCHEME}{}", tag.key()))
                    .fit_to_original_size(1.0)
                    .max_width(width),
            );
            if !tag.alt.is_empty() {
                image.on_hover_text(&tag.alt);
            }
        }
        text(ui, &html[shown..]);
    });
}

/// Serves the pictures of the document being drawn. Only one preview draws at a time, so the
/// pictures are set right before it and taken away right after.
#[derive(Default)]
pub(crate) struct PreviewLoader {
    current: Mutex<Option<Arc<PreviewImages>>>,
}

impl PreviewLoader {
    fn shared(context: &egui::Context) -> Arc<Self> {
        let id = egui::Id::new("fastdiff-preview-loader");
        if let Some(loader) = context.data(|data| data.get_temp::<Arc<Self>>(id)) {
            return loader;
        }
        let loader = Arc::new(Self::default());
        context.data_mut(|data| data.insert_temp(id, Arc::clone(&loader)));
        context.add_texture_loader(loader.clone());
        loader
    }

    /// Runs `draw` with `images` available to the viewer.
    pub(crate) fn with<R>(
        context: &egui::Context,
        images: Option<Arc<PreviewImages>>,
        draw: impl FnOnce() -> R,
    ) -> R {
        let loader = Self::shared(context);
        *loader.current.lock() = images;
        let result = draw();
        *loader.current.lock() = None;
        result
    }
}

impl TextureLoader for PreviewLoader {
    fn id(&self) -> &str {
        egui::generate_loader_id!(PreviewLoader)
    }

    /// Every preview address is answered here. `NotSupported` would pass it on to the SVG loader
    /// of the bundled icons, which must not see repository files.
    fn load(
        &self,
        _: &egui::Context,
        uri: &str,
        _: egui::TextureOptions,
        _: SizeHint,
    ) -> TextureLoadResult {
        let key = uri
            .strip_prefix(PREVIEW_SCHEME)
            .ok_or(LoadError::NotSupported)?;
        let current = self.current.lock();
        let image = current
            .as_ref()
            .and_then(|images| images.get(key))
            .ok_or_else(|| LoadError::Loading("Image not shown".into()))?;
        let own = egui::vec2(image.width as f32, image.height as f32);
        let size = key_width(key).map_or(own, |width| own * (width / own.x));
        Ok(TexturePoll::Ready {
            texture: SizedTexture::new(image.texture.id(), size),
        })
    }

    fn forget(&self, _: &str) {}

    fn forget_all(&self) {}

    fn byte_size(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_local_images_and_rewrites_only_inline_tags() {
        let text = concat!(
            "![a](docs/a.png) ![ref][logo] ![web](https://x.test/b.png) ![a](docs/a.png)\n\n",
            "Text <IMG alt=\"A [b] | *c*\" width='40' src='my pic(1).png' /> end <b>x</b>\n\n",
            "`<img src=\"code.png\">` <img src=\"https://x.test/c.svg\"> <img alt=none>\n\n",
            "```html\n<img src=\"fence.png\">\n```\n\n",
            "<p align=\"center\">\n  <!-- <img src=\"off.png\"> -->\n",
            "  <img width=\"50%\" src=\"a&amp;b.svg\">é\n</p>\n\n",
            "[logo]: /logo.svg\n",
        );
        let (rewritten, images) = scan(text);
        let links = images
            .iter()
            .map(|image| image.link.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            links,
            ["docs/a.png", "/logo.svg", "my pic(1).png", "a&b.svg"]
        );
        assert_eq!(images[0].key, "docs/a.png");
        assert_eq!(key_width(&images[2].key), Some(40.0));
        assert_eq!(key_width(&images[3].key), None, "a percentage is ignored");
        let key = "img:40:my%20pic%281%29.png";
        assert!(rewritten.contains(&format!("Text ![A  b     c]({key}) end <b>x</b>")));
        assert_eq!(
            rewritten.replace(&format!("![A  b     c]({key})"), ""),
            text.replace(
                "<IMG alt=\"A [b] | *c*\" width='40' src='my pic(1).png' />",
                ""
            )
        );
        for broken in [
            "<img",
            "<img src",
            "<img src=\"a.png",
            "<img = src=a.png",
            "<!-- <img",
        ] {
            assert!(local_tags(broken).is_empty(), "{broken}");
        }
    }
}
