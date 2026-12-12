//! Splits Markdown into prose and top-level tables, headings, and lists.
//!
//! egui_commonmark draws a table as an unbounded grid, so a wide table runs past the reading
//! column. Drawing it in a separate horizontal scroll area needs the table as its own document.
//! egui_commonmark also sizes H2 to H6 at fixed points between the body and H1, so every level
//! looks nearly as large as H1. A heading drawn as its own document can get its level's size.
//! It also puts top-level bullets flush with the text; a list drawn on its own can be indented.
//! YAML front matter would read as a rule and a heading, so it becomes a code block instead.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Prose,
    Table,
    /// A heading of level 1 to 6. Its text is rewritten as a level 1 heading, which
    /// egui_commonmark draws at the Heading text size; the preview sets that size per level.
    Heading(u8),
    /// A bullet or numbered list, drawn indented.
    List,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkdownBlock {
    pub(crate) kind: BlockKind,
    pub(crate) text: String,
}

/// Same extensions egui_commonmark enables, so the split agrees with how blocks are drawn.
fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
}

/// A link reference definition: how a block refers to it, as a lowercased `[label]`, and where
/// it sits in the source.
struct Definition {
    needle: String,
    span: Range<usize>,
}

/// The top-level heading or list being scanned.
#[derive(Default)]
struct OpenBlock {
    /// Span of the events inside it seen so far; used for a heading's content.
    content: Option<Range<usize>>,
    /// A footnote reference only renders inside the document that holds its definition, so a
    /// heading or list with one stays in the prose.
    has_footnote: bool,
}

/// A table, heading, or list that is not nested inside another block.
struct Split {
    kind: BlockKind,
    /// The whole block in the source, including heading markers and setext underlines.
    span: Range<usize>,
    /// Source of a heading's inline content: from its first to its last inline event, which
    /// leaves out `#` markers and setext underlines. Empty for an empty heading and for a table.
    content: Range<usize>,
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn split_kind(tag: &Tag) -> Option<BlockKind> {
    match tag {
        Tag::Table(_) => Some(BlockKind::Table),
        Tag::Heading { level, .. } => Some(BlockKind::Heading(heading_level(*level))),
        Tag::List(_) => Some(BlockKind::List),
        _ => None,
    }
}

/// pulldown_cmark leaves the backslash of an escaped character out of its range, so content that
/// starts with an escape is widened to keep it; otherwise `\*a*` would become emphasis.
fn with_leading_escape(text: &str, content: Range<usize>) -> Range<usize> {
    if content.start > 0 && text.as_bytes()[content.start - 1] == b'\\' {
        content.start - 1..content.end
    } else {
        content
    }
}

/// Top-level tables, headings, and lists in source order, plus every link reference definition.
fn scan(text: &str) -> (Vec<Split>, Vec<Definition>) {
    let mut parser = Parser::new_ext(text, parser_options()).into_offset_iter();
    let mut splits: Vec<Split> = Vec::new();
    let mut depth = 0usize;
    let mut open_block: Option<OpenBlock> = None;
    for (event, range) in parser.by_ref() {
        let closes_block = matches!(event, Event::End(_)) && depth == 1;
        if let (Some(open), false) = (open_block.as_mut(), closes_block) {
            let inner = open.content.get_or_insert(range.clone());
            inner.start = inner.start.min(range.start);
            inner.end = inner.end.max(range.end);
            open.has_footnote |= matches!(event, Event::FootnoteReference(_));
        }
        match event {
            Event::Start(tag) => {
                if let Some(kind) = split_kind(&tag).filter(|_| depth == 0) {
                    if matches!(kind, BlockKind::Heading(_) | BlockKind::List) {
                        open_block = Some(OpenBlock::default());
                    }
                    splits.push(Split {
                        kind,
                        span: range.clone(),
                        content: range.start..range.start,
                    });
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth > 0 {
                    continue;
                }
                let Some(open) = open_block.take() else {
                    continue;
                };
                if open.has_footnote {
                    splits.pop();
                } else if let (Some(content), Some(split)) = (open.content, splits.last_mut())
                    && matches!(split.kind, BlockKind::Heading(_))
                {
                    split.content = with_leading_escape(text, content);
                }
            }
            _ => {}
        }
    }
    let mut definitions = parser
        .reference_definitions()
        .iter()
        .map(|(label, definition)| Definition {
            needle: format!("[{}]", label.to_lowercase()),
            span: definition.span.clone(),
        })
        .collect::<Vec<_>>();
    definitions.sort_by_key(|definition| definition.span.start);
    (splits, definitions)
}

/// Source of the definitions a block refers to, as `[label]`, that the block does not already
/// contain. Copying only used definitions keeps the cost proportional to the links in each block.
fn used_definitions(text: &str, block: &Range<usize>, definitions: &[Definition]) -> String {
    // Every heading adds blocks, so skip the definition scan for blocks that cannot refer to one.
    if !text[block.clone()].contains('[') {
        return String::new();
    }
    let lowered = text[block.clone()].to_lowercase();
    definitions
        .iter()
        .filter(|definition| {
            !(block.start <= definition.span.start && definition.span.end <= block.end)
                && lowered.contains(&definition.needle)
        })
        .filter_map(|definition| text.get(definition.span.clone()))
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Drops a backslash hard break from the end of a setext content line: on one line it would show
/// as a literal backslash.
fn without_hard_break(line: &str) -> &str {
    let backslashes = line.len() - line.trim_end_matches('\\').len();
    if backslashes % 2 == 1 {
        &line[..line.len() - 1]
    } else {
        line
    }
}

/// Escapes a trailing run of `#` that an ATX heading would read as its closing sequence, such as
/// the end of the setext heading `Title #`.
fn escape_closing_hashes(line: &str) -> String {
    let kept = line.trim_end_matches('#');
    let closes =
        kept.len() < line.len() && (kept.is_empty() || kept.ends_with(char::is_whitespace));
    if closes {
        format!("{kept}\\{}", &line[kept.len()..])
    } else {
        line.to_owned()
    }
}

/// A heading's inline source as a level 1 ATX heading on one line, or empty when it has no text.
/// Setext content may span several lines.
fn heading_text(content: &str) -> String {
    let lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    let last = lines.len().saturating_sub(1);
    let line = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            if index < last {
                without_hard_break(line)
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if line.is_empty() {
        line
    } else {
        format!("# {}", escape_closing_hashes(&line))
    }
}

/// Splits YAML front matter off the start of a document: the source between the `---` line that
/// opens the file and the next `---` or `...` line, then the rest of the document. The first line
/// that is not a comment must look like `key:`, so a document that opens with a rule stays Markdown.
///
/// pulldown_cmark's own metadata option is not used: it also matches between rules further down.
fn split_front_matter(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let opening = lines.next().filter(|line| line.trim_end() == "---")?;
    let mut end = opening.len();
    for line in lines {
        if matches!(line.trim_end(), "---" | "...") {
            let yaml = &text[opening.len()..end];
            let first = yaml.lines().find(|line| !line.starts_with('#'))?.trim_end();
            let has_key = first.ends_with(':') || first.contains(": ");
            return has_key.then_some((yaml, &text[end + line.len()..]));
        }
        end += line.len();
    }
    None
}

/// Front matter as a fenced code block, with a fence longer than any run of backticks inside it.
fn front_matter_block(yaml: &str) -> MarkdownBlock {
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

/// Returns the document as prose, table, heading, and list blocks in order, after its front matter
/// if it has any.
pub(crate) fn split_blocks(text: &str) -> Vec<MarkdownBlock> {
    match split_front_matter(text) {
        Some((yaml, body)) => std::iter::once(front_matter_block(yaml))
            .chain(split_body(body))
            .collect(),
        None => split_body(text),
    }
}

/// Splits Markdown without front matter. Link reference definitions that a block uses are copied
/// into it so reference links keep resolving after the split.
fn split_body(text: &str) -> Vec<MarkdownBlock> {
    let (splits, definitions) = scan(text);
    if splits.is_empty() {
        return if text.trim().is_empty() {
            Vec::new()
        } else {
            vec![MarkdownBlock {
                kind: BlockKind::Prose,
                text: text.to_owned(),
            }]
        };
    }
    let mut blocks = Vec::new();
    let mut push = |kind, range: Range<usize>, mut block: String| {
        if block.trim().is_empty() {
            return;
        }
        let copied = used_definitions(text, &range, &definitions);
        if !copied.is_empty() {
            block.push_str("\n\n");
            block.push_str(&copied);
        }
        blocks.push(MarkdownBlock { kind, text: block });
    };
    let mut cursor = 0;
    for split in splits {
        let before = cursor..split.span.start;
        push(BlockKind::Prose, before.clone(), text[before].to_owned());
        let block = match split.kind {
            BlockKind::Heading(_) => heading_text(&text[split.content]),
            BlockKind::Prose | BlockKind::Table | BlockKind::List => {
                text[split.span.clone()].to_owned()
            }
        };
        cursor = split.span.end;
        push(split.kind, split.span, block);
    }
    let rest = cursor..text.len();
    push(BlockKind::Prose, rest.clone(), text[rest].to_owned());
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(blocks: &[MarkdownBlock]) -> Vec<BlockKind> {
        blocks.iter().map(|block| block.kind).collect()
    }

    const TABLE: &str = "| a | b |\n|---|---|\n| 1 | 2 |\n";

    fn texts(blocks: &[MarkdownBlock]) -> Vec<&str> {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }

    #[test]
    fn a_document_without_tables_or_headings_is_one_unchanged_prose_block() {
        let text = "Title line\n\nbody [x]\n\n[x]: https://a.io\n";
        assert_eq!(
            split_blocks(text),
            vec![MarkdownBlock {
                kind: BlockKind::Prose,
                text: text.into()
            }]
        );
    }

    #[test]
    fn an_empty_or_blank_document_has_no_blocks() {
        assert!(split_blocks("").is_empty());
        assert!(split_blocks(" \n\n").is_empty());
    }

    #[test]
    fn a_table_between_prose_gives_prose_table_prose() {
        let text = format!("before\n\n{TABLE}\nafter\n");
        let blocks = split_blocks(&text);
        assert_eq!(
            kinds(&blocks),
            [BlockKind::Prose, BlockKind::Table, BlockKind::Prose]
        );
        assert_eq!(blocks[0].text.trim(), "before");
        assert_eq!(blocks[1].text, TABLE);
        assert_eq!(blocks[2].text.trim(), "after");
    }

    #[test]
    fn a_table_at_the_start_or_end_has_no_empty_prose_neighbour() {
        assert_eq!(kinds(&split_blocks(TABLE)), [BlockKind::Table]);
        let blocks = split_blocks(&format!("{TABLE}\ntail"));
        assert_eq!(kinds(&blocks), [BlockKind::Table, BlockKind::Prose]);
        let blocks = split_blocks(&format!("head\n\n{TABLE}"));
        assert_eq!(kinds(&blocks), [BlockKind::Prose, BlockKind::Table]);
    }

    #[test]
    fn consecutive_tables_become_separate_blocks() {
        let text = format!("{TABLE}\n{TABLE}");
        let blocks = split_blocks(&text);
        assert_eq!(kinds(&blocks), [BlockKind::Table, BlockKind::Table]);
    }

    #[test]
    fn a_table_inside_a_list_or_quote_is_not_split_out() {
        for (text, kind) in [
            (
                "- item\n\n  | a | b |\n  |---|---|\n  | 1 | 2 |\n",
                BlockKind::List,
            ),
            ("> | a | b |\n> |---|---|\n> | 1 | 2 |\n", BlockKind::Prose),
        ] {
            let blocks = split_blocks(text);
            assert_eq!(kinds(&blocks), [kind], "{text}");
            assert_eq!(blocks[0].text, text);
        }
    }

    #[test]
    fn top_level_lists_become_their_own_blocks_with_their_source() {
        let text = "intro\n\n- a\n- b\n\nmiddle\n\n3. c\n4. d\n";
        let blocks = split_blocks(text);
        assert_eq!(
            kinds(&blocks),
            [
                BlockKind::Prose,
                BlockKind::List,
                BlockKind::Prose,
                BlockKind::List
            ]
        );
        // A list's span takes the blank line after it.
        assert_eq!(blocks[1].text.trim_end(), "- a\n- b");
        // The list keeps its own numbering.
        assert_eq!(blocks[3].text.trim_end(), "3. c\n4. d");
    }

    #[test]
    fn a_list_in_a_quote_or_with_a_footnote_stays_in_the_prose() {
        for text in ["> - a\n> - b\n", "- a[^1]\n- b\n\n[^1]: note\n"] {
            assert_eq!(kinds(&split_blocks(text)), [BlockKind::Prose], "{text}");
        }
    }

    #[test]
    fn a_fenced_table_is_code_not_a_table() {
        let text = format!("```\n{TABLE}```\n");
        assert_eq!(kinds(&split_blocks(&text)), [BlockKind::Prose]);
    }

    #[test]
    fn a_block_gets_only_the_definitions_it_uses_and_lacks() {
        let text = format!(
            "see [x] and [Y][]\n\n{TABLE}\n[x]: https://a.io\n[y]: https://b.io\n[z]: https://c.io\n"
        );
        let blocks = split_blocks(&text);
        assert_eq!(blocks.len(), 3);
        // The first block uses x and y and contains neither definition.
        assert!(blocks[0].text.contains("[x]: https://a.io"));
        assert!(blocks[0].text.contains("[y]: https://b.io"));
        assert!(!blocks[0].text.contains("[z]:"));
        // The table uses no links, so it stays exactly the table.
        assert_eq!(blocks[1].text, TABLE);
        // The last block holds all three definitions itself and gets no copies.
        assert_eq!(blocks[2].text.matches("[x]: https://a.io").count(), 1);
    }

    #[test]
    fn top_level_headings_become_level_one_headings_that_keep_their_level() {
        let blocks = split_blocks("# One\n\npara\n\n## Two ##\n\n###### Six\n");
        assert_eq!(
            kinds(&blocks),
            [
                BlockKind::Heading(1),
                BlockKind::Prose,
                BlockKind::Heading(2),
                BlockKind::Heading(6)
            ]
        );
        // An ATX heading ends at its line break, so the blank line before `para` stays in the prose.
        assert_eq!(texts(&blocks), ["# One", "\npara\n\n", "# Two", "# Six"]);
    }

    #[test]
    fn setext_headings_lose_their_underline_and_join_their_lines() {
        let blocks = split_blocks("Title\n=====\n\nSub\nline\n---\n");
        assert_eq!(
            kinds(&blocks),
            [BlockKind::Heading(1), BlockKind::Heading(2)]
        );
        assert_eq!(texts(&blocks), ["# Title", "# Sub line"]);
    }

    #[test]
    fn a_heading_keeps_its_inline_markup_and_the_definitions_it_uses() {
        let text = "## Run `dff`, *now* and [docs][d]\n\nbody\n\n[d]: https://a.io\n";
        let blocks = split_blocks(text);
        assert_eq!(blocks[0].kind, BlockKind::Heading(2));
        assert_eq!(
            blocks[0].text,
            "# Run `dff`, *now* and [docs][d]\n\n[d]: https://a.io"
        );
    }

    /// A heading's inline events, with line breaks read as spaces and whitespace collapsed, since
    /// the rewrite joins setext lines.
    fn inline_events(markdown: &str) -> Vec<String> {
        let mut events: Vec<String> = Vec::new();
        for event in Parser::new_ext(markdown, parser_options()) {
            let item = match event {
                Event::Start(Tag::Heading { .. })
                | Event::End(pulldown_cmark::TagEnd::Heading(_)) => {
                    continue;
                }
                Event::Text(text) => format!("text:{text}"),
                Event::SoftBreak | Event::HardBreak => "text: ".to_owned(),
                other => format!("{other:?}"),
            };
            match (events.last_mut(), item.strip_prefix("text:")) {
                (Some(last), Some(text)) if last.starts_with("text:") => last.push_str(text),
                _ => events.push(item),
            }
        }
        events
            .into_iter()
            .map(|event| match event.strip_prefix("text:") {
                Some(text) => format!(
                    "text:{}",
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                ),
                None => event,
            })
            // Whitespace-only text, such as the space before a closing `#`, draws nothing.
            .filter(|event| event != "text:")
            .collect()
    }

    #[test]
    fn a_rewritten_heading_parses_to_the_same_inline_content() {
        for text in [
            "# \\*a* b*",
            "# \\[x](http://a)",
            "# \\<b>x</b>",
            "# \\`a` b`",
            "# \\_a_ b_",
            "# \\~~x~~",
            "# \\\\*a*",
            "\\*a* b*\n===",
            "Title #\n===",
            "Foo\nbar ##\n---",
            "Title\\\nmore\n===",
            "Title  \nmore\n===",
            "# foo ###",
            "# `a` #",
            "# foo \\###",
            "## Run `dff`, *now* and [x](http://a) <b>y</b>",
            "# é ü *ñ*",
            "# C# and F#",
        ] {
            let blocks = split_blocks(text);
            assert_eq!(kinds(&blocks).len(), 1, "{text:?} gave {blocks:?}");
            assert!(matches!(blocks[0].kind, BlockKind::Heading(_)), "{text:?}");
            assert_eq!(
                inline_events(&blocks[0].text),
                inline_events(text),
                "{text:?} rewritten as {:?}",
                blocks[0].text
            );
        }
    }

    #[test]
    fn a_heading_with_a_footnote_reference_stays_with_its_definition() {
        let text = "# note[^1] hi\n\n[^1]: fn\n";
        assert_eq!(kinds(&split_blocks(text)), [BlockKind::Prose]);
    }

    #[test]
    fn nested_and_empty_headings_and_rules_are_not_split_out() {
        for (text, kind) in [
            ("- # item\n", BlockKind::List),
            ("> # quote\n", BlockKind::Prose),
            ("#\n\npara\n", BlockKind::Prose),
            ("para\n\n---\n\nmore\n", BlockKind::Prose),
        ] {
            assert_eq!(kinds(&split_blocks(text)), [kind], "{text}");
        }
    }

    #[test]
    fn front_matter_becomes_a_yaml_code_block_before_the_document() {
        let blocks =
            split_blocks("---\n# note\nname: x\ncolors:\n  ink: \"#181B21\"\n---\n\n# Title\n");
        assert_eq!(kinds(&blocks), [BlockKind::Prose, BlockKind::Heading(1)]);
        assert_eq!(
            texts(&blocks),
            [
                "```yaml\n# note\nname: x\ncolors:\n  ink: \"#181B21\"\n```\n",
                "# Title"
            ]
        );
        // Backticks in the YAML cannot close the fence; `...` also ends front matter.
        assert_eq!(
            texts(&split_blocks("---\na: ```\n...")),
            ["````yaml\na: ```\n````\n"]
        );
    }

    #[test]
    fn rules_and_headings_are_not_front_matter() {
        for text in [
            "---\n\nname: x\n\n---\n",
            "---\nA title\n---\n",
            "---\nname: x\n",
            "---\n---\n",
            "intro\n\n---\nname: x\n---\n",
        ] {
            assert_eq!(split_front_matter(text), None, "{text:?}");
        }
    }

    #[test]
    fn many_definitions_and_tables_do_not_multiply_the_text() {
        let definitions = (0..500)
            .map(|n| format!("[d{n}]: https://a.io/{n}\n"))
            .collect::<String>();
        let tables = (0..200).map(|_| format!("{TABLE}\n")).collect::<String>();
        let text = format!("{tables}{definitions}");
        let total: usize = split_blocks(&text).iter().map(|b| b.text.len()).sum();
        assert!(total <= text.len() + 64, "{total} vs {}", text.len());
    }
}
