//! Pull request review threads prepared for display: who wrote what, how long ago, and comment
//! text split into Markdown and suggested changes.
use fastdiff_core::ReviewThreads;
use std::{collections::BTreeSet, sync::Arc, time::SystemTime};

const SECONDS_PER_DAY: i64 = 86_400;
/// Longer comments are cut: every open card is laid out, also the ones out of view.
const MAX_BODY_CHARS: usize = 16_000;

#[derive(Debug)]
pub struct ReviewComment {
    pub author: String,
    /// The person who opened the pull request wrote it.
    pub by_pull_author: bool,
    pub body: Vec<BodyPart>,
    /// The end of the comment is only on GitHub.
    pub cut: bool,
    /// The first line of the body, for a collapsed card.
    pub summary: String,
    pub age: String,
}

/// A comment's Markdown, with GitHub's "suggested change" blocks apart: they are code to add.
#[derive(Debug, PartialEq, Eq)]
pub enum BodyPart {
    Markdown(String),
    /// Without lines, the suggestion is to remove the commented ones.
    Suggestion(Vec<String>),
}

#[derive(Debug)]
pub struct ReviewThread {
    /// Its position in the pull request's list.
    pub id: usize,
    pub path: String,
    /// The commented line in the current diff; `None` when outdated or about the whole file.
    pub line: Option<usize>,
    pub start_line: Option<usize>,
    pub original_line: Option<usize>,
    /// The comment is on the old side of the diff.
    pub old_side: bool,
    pub whole_file: bool,
    pub resolved: bool,
    pub outdated: bool,
    /// The code an outdated thread was written on, `+`/`-`/space prefixed.
    pub excerpt: Vec<String>,
    pub url: String,
    /// Never empty.
    pub comments: Vec<ReviewComment>,
    /// Comments GitHub has beyond `comments`.
    pub omitted: usize,
}

/// `pull_author` is the login of whoever opened the pull request.
pub fn prepare(review: &ReviewThreads, pull_author: Option<&str>) -> Vec<Arc<ReviewThread>> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let people: BTreeSet<String> = review
        .threads
        .iter()
        .flat_map(|thread| &thread.comments)
        .map(|comment| comment.author.as_str())
        .chain(pull_author)
        .map(str::to_ascii_lowercase)
        .collect();
    let comment = |comment: &fastdiff_core::ReviewComment| {
        let end = comment.body.char_indices().nth(MAX_BODY_CHARS);
        let shown = end.map_or(comment.body.as_str(), |(end, _)| &comment.body[..end]);
        let body = body_parts(shown);
        ReviewComment {
            author: comment.author.clone(),
            by_pull_author: Some(comment.author.as_str()) == pull_author,
            summary: summary(&body),
            cut: end.is_some(),
            body: body
                .into_iter()
                .map(|part| match part {
                    BodyPart::Markdown(text) => BodyPart::Markdown(readable(&text, &people)),
                    part => part,
                })
                .collect(),
            age: age(&comment.created_at, now).unwrap_or_default(),
        }
    };
    review
        .threads
        .iter()
        .filter(|thread| !thread.comments.is_empty())
        .enumerate()
        .map(|(id, thread)| {
            Arc::new(ReviewThread {
                id,
                path: thread.path.clone(),
                line: thread.line,
                start_line: thread.start_line,
                original_line: thread.original_line,
                old_side: thread.old_side,
                whole_file: thread.whole_file,
                resolved: thread.resolved,
                outdated: thread.outdated,
                excerpt: thread.excerpt.clone(),
                url: thread.url.clone(),
                comments: thread.comments.iter().map(comment).collect(),
                omitted: thread.total_comments.saturating_sub(thread.comments.len()),
            })
        })
        .collect()
}

/// Changes what the Markdown view shows badly, except in code. `@name` of one of `people`
/// (lowercase) becomes a link to their GitHub page; other names are usually code, such as
/// `@Component`. An image becomes a link, because fastdiff loads nothing from the network for a
/// comment. Hidden HTML comments, which bots add, are dropped.
fn readable(markdown: &str, people: &BTreeSet<String>) -> String {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let mut result = String::with_capacity(markdown.len());
    let (mut fenced, mut hidden) = (false, false);
    for line in markdown.split_inclusive('\n') {
        let fence = !hidden && line.trim_start().starts_with("```");
        fenced ^= fence;
        if fenced || fence {
            result.push_str(line);
            continue;
        }
        let (mut in_code, mut previous) = (false, ' ');
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            let after = &rest[c.len_utf8()..];
            if hidden {
                hidden = !rest.starts_with("-->");
                rest = if hidden { after } else { &rest[3..] };
                continue;
            }
            if !in_code && rest.starts_with("<!--") {
                hidden = true;
                rest = &rest[4..];
                continue;
            }
            if !in_code && rest.starts_with("![") {
                result.push_str("[Image: ");
                rest = &rest[2..];
                previous = ' ';
                continue;
            }
            in_code ^= c == '`';
            let name = &after[..after.find(|c| !is_name(c)).unwrap_or(after.len())];
            let starts = !is_name(previous) && !matches!(previous, '/' | '[' | '.' | '_');
            // `@name/…` is a package or a team.
            let ends = !after[name.len()..].starts_with('/');
            if c == '@' && !in_code && starts && ends && people.contains(&name.to_ascii_lowercase())
            {
                result.push_str(&format!("[@{name}](https://github.com/{name})"));
                rest = &after[name.len()..];
                previous = ')';
                continue;
            }
            result.push(c);
            previous = c;
            rest = after;
        }
    }
    result
}

/// Splits the ` ```suggestion ` blocks out of a comment. A block without its end runs to the end.
pub(crate) fn body_parts(body: &str) -> Vec<BodyPart> {
    let body = body.replace('\r', "");
    let mut parts = Vec::new();
    let mut markdown = String::new();
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        let start = line.trim_start();
        let fence = &start[..start.len() - start.trim_start_matches('`').len()];
        if fence.len() < 3 || start[fence.len()..].trim() != "suggestion" {
            markdown.push_str(line);
            markdown.push('\n');
            continue;
        }
        if !markdown.trim().is_empty() {
            parts.push(BodyPart::Markdown(std::mem::take(&mut markdown)));
        }
        markdown.clear();
        let is_end = |line: &&str| {
            let line = line.trim();
            line.len() >= fence.len() && line.bytes().all(|byte| byte == b'`')
        };
        let code = lines.by_ref().take_while(|line| !is_end(line));
        parts.push(BodyPart::Suggestion(
            code.map(|line| line.replace('\t', "    ")).collect(),
        ));
    }
    if !markdown.trim().is_empty() {
        parts.push(BodyPart::Markdown(markdown));
    }
    parts
}

fn summary(body: &[BodyPart]) -> String {
    match body.first() {
        Some(BodyPart::Markdown(text)) => {
            let text = readable(text, &BTreeSet::new());
            let line = text.lines().find(|line| !line.trim().is_empty());
            line.unwrap_or_default().replace(['`', '*'], "")
        }
        Some(BodyPart::Suggestion(_)) => "Suggested change".into(),
        None => String::new(),
    }
}

/// `2026-12-10T09:00:00Z` as "2 days ago".
fn age(date: &str, now: i64) -> Option<String> {
    let mut parts = date.get(..10)?.split('-').map(str::parse::<i64>);
    let (year, month, day) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 in the proleptic Gregorian calendar, with March as the first month.
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
        + day_of_year
        - 719_468;
    let ago = now.div_euclid(SECONDS_PER_DAY) - days;
    let plural =
        |count: i64, unit: &str| format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
    Some(match ago {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        2..=29 => plural(ago, "day"),
        30..=364 => plural(ago / 30, "month"),
        _ => plural(ago / 365, "year"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_name_the_author_and_tell_the_age_in_words() {
        let comment = |author: &str| fastdiff_core::ReviewComment {
            author: author.into(),
            body: "cc @octo".into(),
            created_at: "bad".into(),
        };
        let review = ReviewThreads {
            threads: vec![fastdiff_core::ReviewThread {
                path: "a.rs".into(),
                line: Some(1),
                start_line: None,
                original_line: None,
                old_side: false,
                whole_file: false,
                resolved: false,
                outdated: false,
                excerpt: Vec::new(),
                url: String::new(),
                comments: vec![comment("ana"), comment("octo")],
                total_comments: 5,
            }],
            ..ReviewThreads::default()
        };
        let threads = prepare(&review, Some("octo"));
        let [first, reply] = &threads[0].comments[..] else {
            panic!("two comments")
        };
        assert!(!first.by_pull_author && reply.by_pull_author);
        assert_eq!(
            (first.summary.as_str(), first.age.as_str()),
            ("cc @octo", "")
        );
        assert_eq!(
            first.body,
            [BodyPart::Markdown(
                "cc [@octo](https://github.com/octo)\n".into()
            )]
        );
        assert_eq!((threads[0].omitted, first.cut), (3, false));
        let mut long = review.clone();
        long.threads[0].comments[0].body = "é".repeat(MAX_BODY_CHARS + 1);
        assert!(prepare(&long, None)[0].comments[0].cut);
        // 2026-12-12T00:00:00Z
        let age = |date| age(date, 1_797_033_600);
        assert_eq!(age("2026-12-10T09:00:00Z").as_deref(), Some("2 days ago"));
        assert_eq!(age("2025-11-10T09:00:00Z").as_deref(), Some("1 year ago"));
        assert_eq!((age("bad"), age("2026-99-99T")), (None, None));
    }

    #[test]
    fn mentions_and_images_are_links_outside_code_and_hidden_text_is_dropped() {
        let people = BTreeSet::from(["ana".to_owned(), "octo-cat".to_owned()]);
        let linked = |text| readable(text, &people);
        assert_eq!(
            linked("@Ana, and @octo-cat."),
            "[@Ana](https://github.com/Ana), and [@octo-cat](https://github.com/octo-cat)."
        );
        assert_eq!(
            linked("a<!-- @ana\n```\n-->b ![shot](https://e.test/i.png)"),
            "ab [Image: shot](https://e.test/i.png)"
        );
        for unchanged in [
            "`@ana <!-- ![a](b)` x@ana.com @ana/forms @Component @anabel [@ana](u)",
            "```\n@ana\n```\n",
            "漢字 @",
        ] {
            assert_eq!(linked(unchanged), unchanged);
        }
    }

    #[test]
    fn suggested_changes_are_split_from_the_text_around_them() {
        let markdown = |text: &str| BodyPart::Markdown(text.into());
        let suggestion = |lines: &[&str]| {
            BodyPart::Suggestion(lines.iter().map(|line| (*line).to_owned()).collect())
        };
        let body =
            "Use `x`:\r\n```suggestion\r\n  a();\r\n\r\n  b();\r\n```\r\nThanks\n```rust\nc\n```";
        assert_eq!(
            body_parts(body),
            [
                markdown("Use `x`:\n"),
                suggestion(&["  a();", "", "  b();"]),
                markdown("Thanks\n```rust\nc\n```\n"),
            ]
        );
        assert_eq!(summary(&body_parts(body)), "Use x:");
        // Removing lines, a longer fence around one in the code, and a missing end.
        assert_eq!(body_parts("```suggestion\n```"), [suggestion(&[])]);
        assert_eq!(
            body_parts("````suggestion\n```\n````"),
            [suggestion(&["```"])]
        );
        assert_eq!(body_parts("```suggestion\na"), [suggestion(&["a"])]);
        assert_eq!(summary(&body_parts("```suggestion\na")), "Suggested change");
        assert_eq!(summary(&body_parts("<!-- bot\nid -->\n**Hi**")), "Hi");
    }
}
