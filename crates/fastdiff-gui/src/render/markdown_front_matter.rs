//! YAML front matter at the top of a Markdown document, drawn as a two-column table as in VS Code.
//!
//! Only the top level is read, line by line: each key is a row, and a nested value keeps its source
//! on wrapped lines. Front matter that does not fit that shape is shown as a code block instead, so
//! no YAML parser is needed and nothing is dropped.

use super::markdown_blocks::{BlockKind, MarkdownBlock, split_blocks};
use super::markdown_images::scan;

/// Space between a cell's border and its text.
const CELL_PADDING: egui::Vec2 = egui::vec2(10.0, 6.0);
/// Widest the key column grows, as a share of the table; longer keys wrap.
const MAX_KEY_SHARE: f32 = 0.4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    /// Source of a nested map or list on one line, drawn as inline code.
    Nested(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    key: String,
    value: Value,
}

/// The Markdown of a document, without its front matter.
pub(crate) fn markdown_body(text: &str) -> &str {
    split_source(text).map_or(text, |(_, body)| body)
}

/// Splits a document into the rows of its front matter, empty if it has none, and its blocks.
pub(crate) fn split_document(text: &str) -> (Vec<Row>, Vec<MarkdownBlock>) {
    let Some((yaml, body)) = split_source(text) else {
        return (Vec::new(), split_blocks(&scan(text).0));
    };
    let body = split_blocks(&scan(body).0);
    match parse_rows(yaml) {
        Some(rows) => (rows, body),
        None => {
            let blocks = std::iter::once(code_block(yaml)).chain(body).collect();
            (Vec::new(), blocks)
        }
    }
}

/// The YAML between the `---` line that opens the file and the next `---` or `...` line, then the
/// rest of the document. The first line that is not a comment must look like `key:`, so a document
/// that opens with a rule stays Markdown.
///
/// pulldown_cmark's own metadata option is not used: it also matches between rules further down.
fn split_source(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let opening = lines.next().filter(|line| line.trim_end() == "---")?;
    let mut end = opening.len();
    for line in lines {
        if matches!(line.trim_end(), "---" | "...") {
            let yaml = &text[opening.len()..end];
            let first = yaml.lines().find(|line| !line.starts_with('#'))?;
            split_key(first)?;
            return Some((yaml, &text[end + line.len()..]));
        }
        end += line.len();
    }
    None
}

/// Front matter as a fenced code block, with a fence longer than any run of backticks inside it.
fn code_block(yaml: &str) -> MarkdownBlock {
    let longest_run = yaml
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(3.max(longest_run + 1));
    MarkdownBlock {
        kind: BlockKind::Prose,
        text: format!("{fence}yaml\n{yaml}{fence}\n"),
    }
}

/// Byte length of the quoted string `text` starts with, quotes included, if it starts with one.
fn quoted_len(text: &str) -> Option<usize> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        if c == '\\' && quote == '"' {
            chars.next();
        } else if c == quote {
            // A doubled single quote is an escaped one.
            if quote == '\'' && chars.next_if(|(_, next)| *next == quote).is_some() {
                continue;
            }
            return Some(index + 1);
        }
    }
    None
}

/// Decodes the common escapes of a double-quoted string and leaves the others as written.
fn unescaped(inner: &str) -> String {
    let mut decoded = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            decoded.push(c);
            continue;
        }
        match chars.next() {
            Some(escaped @ ('"' | '\\' | '/')) => decoded.push(escaped),
            Some('n') => decoded.push('\n'),
            Some('t') => decoded.push('\t'),
            Some(other) => decoded.extend(['\\', other]),
            None => decoded.push('\\'),
        }
    }
    decoded
}

/// Text without the quotes around it, if one quoted string is all it holds.
fn unquoted(text: &str) -> String {
    if quoted_len(text) != Some(text.len()) {
        return text.to_owned();
    }
    let inner = &text[1..text.len() - 1];
    if text.starts_with('"') {
        unescaped(inner)
    } else {
        inner.replace("''", "'")
    }
}

/// Splits an unindented `key: value` line into its key and the trimmed source of its value.
fn split_key(line: &str) -> Option<(String, &str)> {
    let line = line.trim_end();
    if line.starts_with([' ', '\t', '-', '[', '{', '}', ']']) {
        return None;
    }
    let searched_from = quoted_len(line).unwrap_or(0);
    let rest = &line[searched_from..];
    let colon = rest
        .find(": ")
        .or_else(|| rest.ends_with(':').then(|| rest.len() - 1))?;
    let key = line[..searched_from + colon].trim_end();
    (!key.is_empty()).then(|| (unquoted(key), rest[colon + 1..].trim()))
}

/// A value's first line without the comment after it. A ` #` in a list, a map, or a string that
/// closes on a later line may be content, so those keep the whole line.
fn without_comment(value: &str) -> &str {
    let quoted = quoted_len(value).unwrap_or(0);
    if quoted == 0 && value.starts_with(['"', '\'', '[', '{']) {
        return value;
    }
    let rest = &value[quoted..];
    if rest.starts_with('#') {
        return &value[..quoted];
    }
    let end = rest.find(" #").map_or(value.len(), |index| quoted + index);
    value[..end].trim_end()
}

/// Reads a value from the source after its key and the lines below it.
fn parse_value(first: &str, below: &[&str]) -> Value {
    // In an open string or a nested block scalar, a line that starts with `#` is content.
    let keeps_hashes = (first.starts_with(['"', '\'']) && quoted_len(first).is_none())
        || below
            .iter()
            .any(|line| line.contains(": |") || line.contains(": >"));
    let join = |first: &str| {
        std::iter::once(first)
            .chain(below.iter().map(|line| line.trim()))
            .filter(|line| !line.is_empty() && (keeps_hashes || !line.starts_with('#')))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if first.starts_with('|') {
        let lines = below.iter().map(|line| line.trim()).collect::<Vec<_>>();
        return Value::Text(lines.join("\n").trim().to_owned());
    }
    if first.starts_with('>') {
        let lines = below.iter().flat_map(|line| line.split_whitespace());
        return Value::Text(lines.collect::<Vec<_>>().join(" "));
    }
    let first = without_comment(first);
    let joined = join(first);
    if first.starts_with(['[', '{']) || (first.is_empty() && !joined.is_empty()) {
        Value::Nested(joined)
    } else {
        Value::Text(unquoted(&joined))
    }
}

/// One row per top-level key, or `None` when a line belongs to no key.
fn parse_rows(yaml: &str) -> Option<Vec<Row>> {
    let mut sources: Vec<(String, &str, Vec<&str>)> = Vec::new();
    for line in yaml.lines().filter(|line| !line.starts_with('#')) {
        // A list may sit at the same indent as its key.
        let continues = line.trim().is_empty()
            || line.starts_with([' ', '\t'])
            || line.starts_with("- ")
            || line.trim_end() == "-";
        if continues {
            match sources.last_mut() {
                Some((_, _, below)) => below.push(line),
                None if line.trim().is_empty() => {}
                None => return None,
            }
        } else {
            let (key, first) = split_key(line)?;
            sources.push((key, first, Vec::new()));
        }
    }
    Some(
        sources
            .into_iter()
            .map(|(key, first, below)| Row {
                key,
                value: parse_value(first, &below),
            })
            .collect(),
    )
}

/// Draws `text` wrapped in a cell of `width` whose top left corner is `min`, and returns the
/// height the cell needs. Does not move the parent's cursor.
fn show_cell(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    min: egui::Pos2,
    width: f32,
    text: egui::RichText,
) -> f32 {
    let inner = egui::vec2((width - 2.0 * CELL_PADDING.x).max(0.0), f32::INFINITY);
    let rect = egui::Rect::from_min_size(min + CELL_PADDING, inner);
    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let response = cell.add(egui::Label::new(text).wrap());
    response.rect.height() + 2.0 * CELL_PADDING.y
}

/// Width of the key column: the widest key, up to a share of the table.
fn key_column_width(ui: &egui::Ui, rows: &[Row], table: f32) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let widest = rows
        .iter()
        .map(|row| {
            let color = egui::Color32::WHITE;
            let galley = ui
                .painter()
                .layout_no_wrap(row.key.clone(), font.clone(), color);
            galley.size().x
        })
        .fold(0.0, f32::max);
    (widest.ceil() + 2.0 * CELL_PADDING.x + 1.0).min(table * MAX_KEY_SHARE)
}

/// Draws the rows as a bordered table as wide as the column.
pub(crate) fn show_table(ui: &mut egui::Ui, rows: &[Row]) {
    if rows.is_empty() {
        return;
    }
    let width = ui.available_width();
    let key_width = key_column_width(ui, rows, width);
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, row) in rows.iter().enumerate() {
            let min = ui.cursor().min;
            let value_min = min + egui::vec2(key_width, 0.0);
            let key = egui::RichText::new(&row.key).strong();
            let value = match &row.value {
                Value::Text(text) => egui::RichText::new(text),
                Value::Nested(source) => egui::RichText::new(source).code(),
            };
            let key_height = show_cell(ui, (index, "key"), min, key_width, key);
            let value_height = show_cell(ui, (index, "value"), value_min, width - key_width, value);
            let size = egui::vec2(width, key_height.max(value_height));
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter()
                .rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Middle);
            ui.painter().vline(value_min.x, rect.y_range(), stroke);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(key: &str, value: &str) -> Row {
        Row {
            key: key.into(),
            value: Value::Text(value.into()),
        }
    }

    fn nested(key: &str, value: &str) -> Row {
        Row {
            key: key.into(),
            value: Value::Nested(value.into()),
        }
    }

    #[test]
    fn each_top_level_key_becomes_a_row_and_the_body_stays_markdown() {
        let (rows, blocks) = split_document(
            "---\n# note\nname: x # why\nurl: \"http://a.io/#b\" # c\n'it''s': 'it''s'\nempty:\n\
             colors:\n  # dark\n  ink: \"#181B21\"\n\n  moss: \"#1B372A\"\ntags:\n- a\n- b\n\
             flow: [\"a #b\", c]\nopen: \"see #1\n  #2\"\npath: \"C:\\\\new \\\"x\\\"\"\nlong: one\n  two\nfolded: >-\n  one\n  # two\nliteral: |\n  a\n  b\n---\n\n# Title\n",
        );
        assert_eq!(
            rows,
            [
                text("name", "x"),
                text("url", "http://a.io/#b"),
                text("it's", "it's"),
                text("empty", ""),
                nested("colors", "ink: \"#181B21\" moss: \"#1B372A\""),
                nested("tags", "- a - b"),
                nested("flow", "[\"a #b\", c]"),
                text("open", "see #1 #2"),
                text("path", "C:\\new \"x\""),
                text("long", "one two"),
                text("folded", "one # two"),
                text("literal", "a\nb"),
            ]
        );
        assert_eq!(blocks, split_blocks("\n# Title\n"));
    }

    #[test]
    fn front_matter_that_is_not_plain_rows_shows_as_a_code_block() {
        // Backticks in the YAML cannot close the fence; `...` also ends front matter.
        let (rows, blocks) = split_document("---\na: {\n}\nb: ```\n...");
        assert!(rows.is_empty());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "````yaml\na: {\n}\nb: ```\n````\n");
    }

    #[test]
    fn rules_and_headings_are_not_front_matter() {
        for text in [
            "---\n\nname: x\n\n---\n",
            "---\nA title\n---\n",
            "---\n- a: b\n---\n",
            "---\nname: x\n",
            "---\n---\n",
            "intro\n\n---\nname: x\n---\n",
        ] {
            assert_eq!(split_source(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_long_value_wraps_inside_the_table_and_pushes_the_next_row_down() {
        use egui_kittest::kittest::Queryable;
        let long = "word ".repeat(80).trim_end().to_owned();
        let rows = vec![nested("colors", &long), text("name", "x")];
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(500.0, 600.0))
            .build_ui(move |ui| show_table(ui, &rows));
        harness.run();
        let rect = |label: &str| harness.get_by_label(label).rect();
        let (value, key, next) = (rect(&long), rect("colors"), rect("name"));
        assert!(value.left() > key.right() && value.right() <= 500.0);
        assert!(
            value.height() > 3.0 * key.height(),
            "not wrapped: {value:?}"
        );
        assert!(next.top() > value.bottom());
        assert_eq!(next.left(), key.left());
    }
}
