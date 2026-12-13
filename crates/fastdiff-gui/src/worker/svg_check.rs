//! Refuses SVG text that could exhaust the stack or the processor, before the SVG parser sees it.
//!
//! The parser recurses per nested element and overflowing the stack ends the app, so the nesting
//! is measured here without recursion. Documents that declare entities are refused: an entity can
//! hide nesting and text from this scan.

const MAX_DEPTH: usize = 64;
/// Laying out one long run of text takes quadratic time.
const MAX_TEXT_BYTES: usize = 10_000;

/// The end of a tag or `DOCTYPE`, after its `>`. A `>` inside quotes does not close it.
fn markup_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(index + 1),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    None
}

fn after(text: &str, end: &str) -> Option<usize> {
    text.find(end).map(|index| index + end.len())
}

/// Whether a tag, from its name on, is a `text` element, with or without a namespace prefix.
fn is_text(tag: &str) -> bool {
    let name = tag
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .next()
        .unwrap_or_default();
    name.rsplit(':').next() == Some("text")
}

/// Whether the SVG is simple enough to draw; also `false` for text that is not well-formed.
pub(super) fn is_drawable(svg: &str) -> bool {
    scan(svg).is_some()
}

fn scan(svg: &str) -> Option<()> {
    let mut rest = svg;
    let mut depth = 0_usize;
    let mut text_bytes = 0;
    // Depth of the outermost open `text` element.
    let mut text_depth = None;
    while let Some(start) = rest.find('<') {
        if text_depth.is_some() {
            text_bytes += start;
        }
        rest = &rest[start..];
        let end = if let Some(comment) = rest.strip_prefix("<!--") {
            "<!--".len() + after(comment, "-->")?
        } else if rest.starts_with("<![CDATA[") {
            let end = after(rest, "]]>")?;
            if text_depth.is_some() {
                text_bytes += end;
            }
            end
        } else if rest.starts_with("<?") {
            after(rest, "?>")?
        } else if rest.starts_with("<!") {
            let end = markup_end(rest)?;
            if rest[..end].contains('[') {
                return None;
            }
            end
        } else if rest.starts_with("</") {
            depth = depth.checked_sub(1)?;
            if text_depth.is_some_and(|open| depth < open) {
                text_depth = None;
            }
            after(rest, ">")?
        } else {
            let end = markup_end(rest)?;
            if !rest[..end].ends_with("/>") {
                depth += 1;
                if text_depth.is_none() && is_text(&rest[1..end]) {
                    text_depth = Some(depth);
                }
            }
            end
        };
        if depth > MAX_DEPTH || text_bytes > MAX_TEXT_BYTES {
            return None;
        }
        rest = &rest[end..];
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_drawings_pass_and_hidden_nesting_or_long_text_does_not() {
        let doctype = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://w3.org/a.dtd">"#;
        let ordinary = format!(
            r#"<?xml version="1.0"?>{doctype}<!-- <g> --><svg><g a="/>"><path d='>'/></g><style><![CDATA[a<b]]></style><svg:text>hi <tspan>é</tspan></svg:text></svg>"#
        );
        assert!(is_drawable(&ordinary));
        let nest = |open: &str, close: &str, count| {
            format!("<svg>{}{}</svg>", open.repeat(count), close.repeat(count))
        };
        assert!(is_drawable(&nest("<g>", "</g>", MAX_DEPTH - 1)));
        assert!(is_drawable(&format!("<svg>{}</svg>", "<g/>".repeat(1_000))));
        for hidden in [
            "<g>",
            "<g a='/>'>",
            "<g><!-- </g> -->",
            "<g><![CDATA[</g>]]>",
        ] {
            assert!(!is_drawable(&nest(hidden, "</g>", MAX_DEPTH)), "{hidden}");
        }
        assert!(!is_drawable(
            r#"<!DOCTYPE svg [<!ENTITY a "<g>">]><svg>&a;</svg>"#
        ));
        let long = "x".repeat(MAX_TEXT_BYTES + 1);
        assert!(!is_drawable(&format!("<svg><text>{long}</text></svg>")));
        assert!(!is_drawable(&format!(
            "<svg><text><![CDATA[{long}]]></text></svg>"
        )));
        assert!(is_drawable(&format!(
            "<svg><text/><style>{long}</style></svg>"
        )));
    }
}
