use super::tests::viewer;
use super::*;
use crate::{
    render::markdown::{MARKDOWN_LIMIT_NOTICE, MARKDOWN_RENDER_LIMIT_BYTES, PREVIEW_SIDE_MARGIN},
    render::markdown_images::scan,
    worker::{
        PreparedDocument,
        image::{ImageContent, LoadedImage},
    },
};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use fastdiff_core::CancelToken;

const CTRL_SHIFT: egui::Modifiers = egui::Modifiers {
    command: true,
    ctrl: !cfg!(target_os = "macos"),
    mac_cmd: cfg!(target_os = "macos"),
    ..egui::Modifiers::SHIFT
};

fn document(path: &str, text: &str) -> Arc<PreparedDocument> {
    Arc::new(PreparedDocument::from_text(
        path.into(),
        text.into(),
        &CancelToken::default(),
    ))
}

fn document_viewer(path: &str, text: &str) -> Fastdiff {
    let mut app = viewer();
    let tab = &mut app.tabs[0];
    tab.request.target = OpenTarget::Document;
    tab.request.repository = path.into();
    tab.has_repository = false;
    tab.document_mode = true;
    tab.comparison = 0;
    tab.presentation = Some(DiffPresentation::new(document(path, text), false));
    app
}

fn repository_viewer(path: &str) -> Fastdiff {
    let mut app = viewer();
    let tab = &mut app.tabs[0];
    tab.selected = Some(GitPath(path.as_bytes().to_vec()));
    tab.full_available = true;
    app
}

/// Stands in for the worker's document event after the file itself was requested.
fn inject_document(harness: &mut Harness<'static, Fastdiff>, path: &str, text: &str) {
    let tab = &mut harness.state_mut().tabs[0];
    tab.presentation = Some(DiffPresentation::new(document(path, text), false));
    tab.loading = false;
    harness.run();
}

/// An absolute path in the form a local tab uses: unchanged on Linux and macOS, and on Windows,
/// where a tab follows Windows path rules, `/repo/a` becomes `C:\repo\a`.
fn native(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\"))
    } else {
        path.to_owned()
    }
}

fn harness(app: Fastdiff) -> Harness<'static, Fastdiff> {
    let mut harness = Harness::new_state(|context, app| app.show(context), app);
    harness.run();
    harness
}

#[test]
fn markdown_document_defaults_to_rendered_and_toggles_with_the_shortcut() {
    let mut harness = harness(document_viewer("/d/README.md", "# Title\n\nbody"));
    assert!(!harness.state().tabs[0].markdown.is_source());
    assert!(harness.query_by_label("Title").is_some());
    assert!(harness.query_by_label("# Title").is_none());
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run();
    assert!(harness.state().tabs[0].markdown.is_source());
    assert!(harness.query_by_label("# Title").is_some());
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run();
    assert!(!harness.state().tabs[0].markdown.is_source());
}

#[test]
fn markdown_shortcut_works_when_native_input_delivers_only_the_release() {
    let mut harness = harness(document_viewer("/d/README.md", "# Title"));
    harness.input_mut().events = vec![
        egui::Event::Paste("clipboard".into()),
        egui::Event::Key {
            key: egui::Key::V,
            physical_key: Some(egui::Key::V),
            pressed: false,
            repeat: false,
            modifiers: CTRL_SHIFT,
        },
    ];
    harness.step();
    assert!(harness.state().tabs[0].markdown.is_source());
}

#[test]
fn markdown_buttons_switch_between_rendered_and_source() {
    let mut harness = harness(document_viewer("/d/README.md", "# Title"));
    harness.get_by_label("Source").click();
    harness.run();
    assert!(harness.state().tabs[0].markdown.is_source());
    harness.get_by_label("Preview").click();
    harness.run();
    assert!(!harness.state().tabs[0].markdown.is_source());
}

#[test]
fn markdown_search_entry_points_switch_back_to_source() {
    for use_shortcut in [true, false] {
        let mut app = document_viewer("/d/README.md", "# Title");
        app.tabs[0].search_hits = vec![0];
        let mut harness = harness(app);
        if use_shortcut {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
        } else {
            harness.key_press(egui::Key::F3);
        }
        harness.run();
        assert!(harness.state().tabs[0].markdown.is_source());
    }
    let mut harness = harness(document_viewer("/d/README.md", "# Title"));
    harness.get_by_label("Search document").click();
    harness.run();
    assert!(!harness.state().tabs[0].markdown.is_source());
    harness.event(egui::Event::Text("tit".into()));
    harness.run();
    assert_eq!(harness.state().tabs[0].search, "tit");
    assert!(harness.state().tabs[0].markdown.is_source());
}

#[test]
fn markdown_preview_ignores_other_documents_and_the_shortcut() {
    let mut harness = harness(document_viewer("/d/notes.txt", "# Title"));
    assert!(harness.query_by_label("Preview").is_none());
    assert!(harness.query_by_label("# Title").is_some());
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run();
    assert!(!harness.state().tabs[0].markdown_eligible());
    assert!(!harness.state().tabs[0].markdown.is_source());
    assert!(harness.query_by_label("# Title").is_some());
}

#[test]
fn markdown_reload_rebuilds_the_rendered_text() {
    let mut harness = harness(document_viewer("/d/README.md", "# First"));
    assert!(harness.query_by_label("First").is_some());
    harness.state_mut().tabs[0].presentation = Some(DiffPresentation::new(
        document("/d/README.md", "# Second"),
        false,
    ));
    harness.run();
    assert!(harness.query_by_label("First").is_none());
    assert!(harness.query_by_label("Second").is_some());
}

#[test]
fn markdown_over_the_limit_shows_source_with_a_notice() {
    let large = format!("# Big\n{}", "x".repeat(MARKDOWN_RENDER_LIMIT_BYTES));
    let harness = harness(document_viewer("/d/README.md", &large));
    assert!(harness.query_by_label(MARKDOWN_LIMIT_NOTICE).is_some());
    assert!(harness.query_by_label("# Big").is_some());
}

#[test]
fn markdown_links_open_only_allowed_schemes() {
    let text = "[web](https://example.com) [local](other.md) [script](javascript:alert(1))";
    let mut harness = harness(document_viewer("/d/README.md", text));
    let opened = |harness: &mut Harness<'static, Fastdiff>, label: &str| {
        harness.get_by_label(label).click();
        harness.step();
        harness
            .output()
            .platform_output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(opened(&mut harness, "web"), ["https://example.com"]);
    assert!(opened(&mut harness, "local").is_empty());
    assert!(opened(&mut harness, "script").is_empty());
}

#[test]
fn the_changes_notice_shows_only_in_the_changes_view() {
    let notice = "No upstream commit: Unpushed shows commits.";
    let mut app = document_viewer("/repo/README.md", "# Title");
    app.tabs[0].notice = Some(notice.into());
    let mut harness = harness(app);
    assert!(harness.query_by_label(notice).is_none());
    harness.state_mut().tabs[0].document_mode = false;
    harness.run();
    assert!(harness.query_by_label(notice).is_some());
}

#[test]
fn a_link_in_a_repository_file_resolves_from_its_folder_and_the_root() {
    let mut app = repository_viewer("docs/guide.md");
    let tab = &mut app.tabs[0];
    tab.root = native("/repo");
    tab.has_repository = true;
    let opened = |link| tab.link_request(link).map(|request| request.repository);
    assert_eq!(opened("usage.md"), Some(native("/repo/docs/usage.md")));
    assert_eq!(opened("/src/main.rs"), Some(native("/repo/src/main.rs")));
    assert_eq!(opened("../../out.md"), Some(native("/out.md")));
    assert_eq!(opened("#top"), None);
}

#[test]
fn a_local_link_opens_its_file_in_a_document_tab_once() {
    let text = "[usage](../docs/usage%20guide.md#theme) [anchor](#top)";
    let mut harness = harness(document_viewer(&native("/repo/notes/README.md"), text));
    harness.get_by_label("anchor").click();
    harness.run();
    assert_eq!(harness.state().tabs.len(), 1);
    for _ in 0..2 {
        harness.state_mut().selected_tab = 0;
        harness.state_mut().sync_tab_activity();
        // The opened tab shows a loading spinner, which keeps repainting.
        harness.run_steps(2);
        harness.get_by_label("usage").click();
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(app.tabs.len(), 2, "each click opens or reuses one tab");
        assert_eq!(app.selected_tab, 1);
        let request = &app.tabs[1].request;
        assert_eq!(request.target, OpenTarget::Document);
        assert_eq!(request.repository, native("/repo/docs/usage guide.md"));
    }
}

#[test]
fn rendered_button_opens_the_working_tree_file_rendered() {
    let mut harness = harness(repository_viewer("docs/README.md"));
    harness.get_by_label("Preview").click();
    harness.run_steps(3);
    let tab = &harness.state().tabs[0];
    assert!(tab.document_mode);
    assert!(!tab.markdown.is_source());
    inject_document(&mut harness, "/repo/docs/README.md", "# Title\n\nbody");
    assert!(harness.query_by_label("Title").is_some());
    assert!(harness.query_by_label("# Title").is_none());
    assert!(harness.query_by_label("Source").is_some());
}

#[test]
fn rendered_button_is_disabled_when_the_file_is_unavailable() {
    let mut app = repository_viewer("docs/README.md");
    app.tabs[0].full_available = false;
    let mut harness = harness(app);
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Preview")
            .accesskit_node()
            .is_disabled()
    );
    harness.state_mut().tabs[0].open_markdown_rendered();
    assert!(!harness.state().tabs[0].document_mode);
}

#[test]
fn source_of_a_markdown_file_opens_the_raw_text() {
    let mut harness = harness(repository_viewer("docs/README.md"));
    harness.get_by_label("Source").click();
    harness.run_steps(3);
    assert!(harness.state().tabs[0].document_mode);
    assert!(harness.state().tabs[0].markdown.is_source());
    inject_document(&mut harness, "/repo/docs/README.md", "# Title");
    assert!(harness.query_by_label("# Title").is_some());
}

#[test]
fn shortcut_in_git_diff_opens_rendered_then_toggles_source() {
    let mut harness = harness(repository_viewer("docs/README.md"));
    harness.state_mut().tabs[0].markdown.set_source(true);
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run_steps(3);
    assert!(harness.state().tabs[0].document_mode);
    assert!(!harness.state().tabs[0].markdown.is_source());
    inject_document(&mut harness, "/repo/docs/README.md", "# Title");
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run();
    assert!(harness.state().tabs[0].markdown.is_source());
    assert!(harness.state().tabs[0].document_mode);
}

#[test]
fn shortcut_is_ignored_while_a_text_field_has_focus() {
    let mut harness = harness(repository_viewer("docs/README.md"));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    harness.run();
    let focused = harness.ctx.memory(|memory| memory.focused());
    assert_eq!(focused, Some(egui::Id::new("diff-search")));
    harness.input_mut().events = vec![egui::Event::Key {
        key: egui::Key::V,
        physical_key: Some(egui::Key::V),
        pressed: false,
        repeat: false,
        modifiers: CTRL_SHIFT,
    }];
    harness.step();
    assert!(!harness.state().tabs[0].document_mode);
}

#[test]
fn leaving_full_file_or_selecting_a_file_drops_the_rendered_text() {
    for select in [false, true] {
        let mut harness = harness(repository_viewer("docs/README.md"));
        harness.state_mut().tabs[0].open_markdown_rendered();
        inject_document(&mut harness, "/repo/docs/README.md", "# Title");
        assert!(harness.query_by_label("Title").is_some());
        assert!(harness.state().tabs[0].markdown.has_text());
        let tab = &mut harness.state_mut().tabs[0];
        if select {
            tab.select_file(0, false);
        } else {
            tab.toggle_document(false);
        }
        assert!(!harness.state().tabs[0].markdown.has_text());
        assert!(!harness.state().tabs[0].markdown.is_source());
    }
}

#[test]
fn markdown_files_in_one_repository_tab_do_not_share_a_scroll_id() {
    let mut app = repository_viewer("a.md");
    let first = app.tabs[0].document_location();
    app.tabs[0].selected = Some(GitPath(b"b.md".to_vec()));
    assert_ne!(first, app.tabs[0].document_location());
}

#[test]
fn markdown_preview_centers_a_reading_column_in_wide_windows() {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1800.0, 600.0))
        .build_state(
            |context, app| app.show(context),
            document_viewer("/d/README.md", "# Title\n\nbody"),
        );
    harness.run();
    let left = harness.get_by_label("Title").rect().left();
    assert!(
        left > PREVIEW_SIDE_MARGIN + 100.0,
        "heading starts at {left}, expected a centered column"
    );
}

#[test]
fn markdown_preview_sizes_each_heading_level_clearly_apart() {
    let text = "# Big\n\nbody one\n\n## Mid\n\nbody two\n\n### Small\n\nbody three\n";
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .build_state(
            |context, app| app.show(context),
            document_viewer("/d/README.md", text),
        );
    harness.run();
    let height = |label: &str| harness.get_by_label(label).rect().height();
    let (big, mid, small, body) = (
        height("Big"),
        height("Mid"),
        height("Small"),
        height("body one"),
    );
    assert!(
        big > mid && mid > small && small > body,
        "H1 {big}, H2 {mid}, H3 {small}, body {body}"
    );
    // egui_commonmark alone draws H2 at over 90% of H1.
    assert!(mid < 0.85 * big, "H2 {mid} is too close to H1 {big}");
}

#[test]
fn markdown_preview_indents_top_level_lists_and_keeps_the_gaps_around_them() {
    let text = "para one\n\n- item a\n- item b\n\npara two\n\n### Small\n\npara three\n";
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .build_state(
            |context, app| app.show(context),
            document_viewer("/d/README.md", text),
        );
    harness.run();
    let rect = |label: &str| harness.get_by_label(label).rect();
    let (para_one, item_a, item_b) = (rect("para one"), rect("item a"), rect("item b"));
    let (para_two, small, para_three) = (rect("para two"), rect("Small"), rect("para three"));
    // egui_commonmark alone puts item text about 18 px in; VS Code puts it about 2.5 em in.
    let indent = item_a.left() - para_one.left();
    assert!(indent > 30.0, "list text is only {indent} px in");
    // Drawing a list or heading as its own block must keep the gaps it had inside the prose.
    let above = item_a.top() - para_one.bottom();
    let below = para_two.top() - item_b.bottom();
    let under_heading = para_three.top() - small.bottom();
    assert!(
        (above - below).abs() < 0.5 && (under_heading - below).abs() < 0.5,
        "gaps: above list {above}, below list {below}, under H3 {under_heading}"
    );
}

/// Painted circles (their centre y) and text (its galley top and first baseline) in `shape`.
fn painted(shape: &egui::Shape, circles: &mut Vec<f32>, texts: &mut Vec<(String, f32, f32)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| painted(s, circles, texts)),
        egui::Shape::Circle(circle) => circles.push(circle.center.y),
        egui::Shape::Text(text) => {
            let baseline = text.galley.rows.first().and_then(|placed| {
                placed
                    .glyphs
                    .first()
                    .map(|glyph| text.pos.y + placed.pos.y + glyph.pos.y)
            });
            if let Some(baseline) = baseline {
                texts.push((text.galley.job.text.clone(), text.pos.y, baseline));
            }
        }
        _ => {}
    }
}

#[test]
fn markdown_preview_lines_list_markers_up_with_their_item_text() {
    let mut app = document_viewer("/d/README.md", "- item a\n\n1. item c\n");
    // A body line taller than egui's 18 px minimum row is what raised the markers; at the default
    // size the bundled font's line is shorter than that.
    app.preferences.font_size = 20.0;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 600.0))
        .build_state(|context, app| app.show(context), app);
    harness.run();
    let (mut circles, mut texts) = (Vec::new(), Vec::new());
    for clipped in &harness.output().shapes {
        painted(&clipped.shape, &mut circles, &mut texts);
    }
    let text = |label: &str| {
        texts
            .iter()
            .find(|(text, ..)| text == label)
            .map(|&(_, top, baseline)| (top, baseline))
            .unwrap_or_else(|| panic!("{label} not painted"))
    };
    let ((number, _), (item_c, _)) = (text("1."), text("item c"));
    assert!(
        (number - item_c).abs() < 0.5,
        "number top {number}, item top {item_c}"
    );
    // The bullet's centre sits in the middle of the lowercase letters, as in VS Code.
    let (_, baseline) = text("item a");
    let body = egui::FontId::proportional(20.0 + 2.0);
    let x = harness
        .ctx
        .fonts_mut(|fonts| fonts.layout_no_wrap("x".to_owned(), body, egui::Color32::WHITE));
    let glyph = &x.rows[0].glyphs[0];
    let x_middle = baseline + glyph.uv_rect.offset.y + glyph.uv_rect.size.y / 2.0;
    assert_eq!(circles.len(), 1, "{circles:?}");
    assert!(
        (circles[0] - x_middle).abs() < 0.75,
        "bullet at {}, lowercase middle at {x_middle}",
        circles[0]
    );
}

#[test]
fn pull_request_markdown_has_one_preview_toggle_that_is_disabled_for_deleted_files() {
    let change = |path: &str, status: &str| FileChange {
        path: GitPath(path.as_bytes().to_vec()),
        old_path: None,
        committed: Some(fastdiff_core::CommittedComparison {
            base: "a".repeat(40),
            head: "b".repeat(40),
            path: GitPath(path.as_bytes().to_vec()),
            old_path: None,
            status: status.into(),
        }),
        staged: false,
        unstaged: false,
        untracked: false,
        conflict: false,
        status: status.into(),
    };
    let mut app = repository_viewer("README.md");
    app.tabs[0].request.pull_request = Some(fastdiff_core::PullRequestSpec {
        repository: None,
        number: 5,
    });
    app.tabs[0].files = Arc::new(vec![
        change("README.md", "M"),
        change("gone.md", "D"),
        change("main.rs", "M"),
    ]);
    let model = Arc::new(crate::sidebar::TreeModel::new(&app.tabs[0].files));
    app.tabs[0].tree.update(model);
    let mut harness = harness(app);
    let preview = || (egui::accesskit::Role::Button, "Preview");
    assert!(
        !harness
            .get_by_role_and_label(preview().0, preview().1)
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("Preview").click();
    harness.run_steps(3);
    assert!(harness.state().tabs[0].document_mode);
    inject_document(&mut harness, "/repo/README.md", "# Title\n\nbody");
    // One toggle: no Source button, because the working tree is not the pull request.
    assert!(harness.query_by_label("Title").is_some());
    assert!(harness.query_by_label("Source").is_none());
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run_steps(3);
    assert!(!harness.state().tabs[0].document_mode);
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run_steps(3);
    assert!(harness.state().tabs[0].document_mode);
    // After a search switched to the source, the shortcut brings the rendering back like the button.
    harness.state_mut().tabs[0].markdown.set_source(true);
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run_steps(3);
    assert!(harness.state().tabs[0].document_mode && !harness.state().tabs[0].markdown.is_source());

    // The changes stay in sight, and the layout buttons return to the diff without a new fetch.
    for (label, unified) in [("Unified", true), ("Side by side", false)] {
        assert!(harness.query_by_label("main.rs").is_some());
        harness.get_by_label(label).click();
        harness.run_steps(3);
        assert!(!harness.state().tabs[0].document_mode, "{label}");
        assert!(harness.state().tabs[0].selected.is_some());
        assert_eq!(harness.state().preferences.unified, unified);
        harness.get_by_label("Preview").click();
        harness.run_steps(3);
        assert!(harness.state().tabs[0].document_mode);
    }

    // Switching files returns to the diff; a deleted file has nothing to preview.
    harness.state_mut().tabs[0].select_file(1, false);
    harness.run_steps(3);
    assert!(!harness.state().tabs[0].document_mode);
    let button = harness.get_by_role_and_label(preview().0, preview().1);
    assert!(button.accesskit_node().is_disabled());
    harness.state_mut().tabs[0].select_file(2, false);
    harness.run_steps(3);
    assert!(harness.query_by_label("Preview").is_none());
}

fn picture(context: &egui::Context) -> LoadedImage {
    let pixels = egui::ColorImage::filled([4, 4], egui::Color32::RED);
    LoadedImage {
        texture: context.load_texture("test", pixels, egui::TextureOptions::LINEAR),
        width: 120,
        height: 80,
        bytes: 10,
    }
}

/// Where the test picture is drawn, from what is painted.
fn picture_sizes(
    harness: &Harness<'static, Fastdiff>,
    texture: egui::TextureId,
) -> Vec<egui::Vec2> {
    fn collect(shape: &egui::Shape, texture: egui::TextureId, found: &mut Vec<egui::Vec2>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes
                .iter()
                .for_each(|shape| collect(shape, texture, found)),
            egui::Shape::Rect(rect) if rect.fill_texture_id() == texture => {
                found.push(rect.rect.size());
            }
            egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                found.push(mesh.calc_bounds().size());
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &harness.output().shapes {
        collect(&clipped.shape, texture, &mut found);
    }
    found
}

#[test]
fn markdown_preview_draws_loaded_images_and_leaves_the_rest_as_placeholders() {
    let text = "![a](a.png) ![web](https://x.test/a.png) ![gone](gone.svg)\n\n\
                - <img src='a.png' width='30'> item\n\n<p>\n<img src='a.png'>\nwords</p>";
    let mut harness = harness(document_viewer("/d/README.md", text));
    let image = picture(&harness.ctx);
    let texture = image.texture.id();
    assert!(picture_sizes(&harness, texture).is_empty());
    let images = scan(text)
        .1
        .into_iter()
        .filter(|reference| reference.link == "a.png")
        .map(|reference| (reference.key, picture(&harness.ctx)))
        .map(|(key, copy)| {
            let texture = image.texture.clone();
            (key, LoadedImage { texture, ..copy })
        })
        .collect();
    let presentation = harness.state().tabs[0].presentation.as_ref().unwrap();
    assert!(
        presentation
            .document
            .preview_images
            .set(Arc::new(images))
            .is_ok()
    );
    harness.run();
    let sizes = picture_sizes(&harness, texture);
    let own = egui::vec2(120.0, 80.0);
    assert_eq!(sizes, [own, egui::vec2(30.0, 20.0), own]);
    assert!(harness.query_by_label_contains("words").is_some());
}

#[test]
fn an_svg_file_opens_as_a_picture_and_switches_to_its_source() {
    let text = "<svg>source</svg>";
    let mut app = document_viewer("/d/logo.svg", text);
    let mut prepared =
        PreparedDocument::from_text("/d/logo.svg".into(), text.into(), &CancelToken::default());
    prepared.is_svg = true;
    prepared.svg = ImageContent::Loaded(picture(&egui::Context::default())).into();
    app.tabs[0].presentation = Some(DiffPresentation::new(Arc::new(prepared), false));
    let mut harness = harness(app);
    let caption = "120 × 80 · 10 B";
    assert!(harness.query_by_label(caption).is_some());
    assert!(harness.query_by_label(text).is_none());
    harness.get_by_label("Source").click();
    harness.run();
    assert!(harness.query_by_label(caption).is_none());
    assert!(harness.query_by_label(text).is_some());
    harness.key_press_modifiers(CTRL_SHIFT, egui::Key::V);
    harness.run();
    assert!(harness.query_by_label(caption).is_some());
    // A link named like an SVG whose target is another file shows its text.
    inject_document(&mut harness, "/d/logo.svg", "# not a drawing");
    assert!(harness.query_by_label("# not a drawing").is_some());
}

#[test]
fn json_pretty_button_shows_the_indented_text_and_invalid_json_keeps_the_source() {
    let mut valid = harness(document_viewer("/d/data.JSON", "{\"a\":[1,2],\"b\":{}}"));
    assert!(valid.query_by_label("Pretty").is_some());
    assert!(valid.query_by_label("{\"a\":[1,2],\"b\":{}}").is_some());
    valid.get_by_label("Pretty").click();
    valid.run();
    assert!(valid.state().tabs[0].json_formatted());
    assert!(valid.query_by_label_contains("\"a\": [").is_some());
    assert!(valid.query_by_label("{\"a\":[1,2],\"b\":{}}").is_none());
    assert!(valid.query_by_label_contains("Formatted JSON").is_some());
    valid.get_by_label("Source").click();
    valid.run();
    assert!(!valid.state().tabs[0].json_formatted());
    assert!(valid.query_by_label("{\"a\":[1,2],\"b\":{}}").is_some());

    let mut invalid = harness(document_viewer("/d/bad.json", "{\"a\":1,}"));
    invalid.get_by_label("Pretty").click();
    invalid.run();
    assert!(invalid.query_by_label_contains("Not strict JSON").is_some());
    assert!(invalid.query_by_label("{\"a\":1,}").is_some());

    let other = harness(document_viewer("/d/data.txt", "{\"a\":1}"));
    assert!(other.query_by_label("Pretty").is_none());
}
