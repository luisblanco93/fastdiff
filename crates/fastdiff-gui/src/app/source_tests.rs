//! Source and Preview replace a separate file/diff switch: they show the file, and the Git
//! views return to its diff.

use super::tests::viewer;
use super::*;
use crate::worker::{
    PreparedDocument,
    image::{ComparisonImages, ImageContent, LoadedImage},
};
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use fastdiff_core::CancelToken;

const VIEWS: [(&str, egui::Key, View); 4] = [
    ("All", egui::Key::Num1, View::All),
    ("Unstaged", egui::Key::Num2, View::Unstaged),
    ("Staged", egui::Key::Num3, View::Staged),
    ("Unpushed", egui::Key::Num4, View::Unpushed),
];

fn harness(path: &str, setup: impl FnOnce(&mut ReviewTab)) -> Harness<'static, Fastdiff> {
    let mut app = viewer();
    let tab = &mut app.tabs[0];
    tab.selected = Some(GitPath(path.as_bytes().to_vec()));
    setup(tab);
    let mut harness = Harness::new_state(|context, app| app.show(context), app);
    harness.run_steps(2);
    harness
}

fn file_tab(path: &str) -> Harness<'static, Fastdiff> {
    harness("", |tab| {
        tab.request.target = OpenTarget::Document;
        tab.request.repository = path.into();
        tab.selected = None;
        tab.document_mode = true;
    })
}

fn click(harness: &mut Harness<'static, Fastdiff>, label: &str) {
    harness.get_by_role_and_label(Role::Button, label).click();
    harness.run_steps(2);
}

fn shown(harness: &Harness<'static, Fastdiff>, label: &str) -> bool {
    harness
        .query_by_role_and_label(Role::Button, label)
        .is_some()
}

/// The toolkit does not expose the selected state, so this looks for the painted fill.
fn highlighted(harness: &Harness<'static, Fastdiff>, label: &str) -> bool {
    let button = harness.get_by_role_and_label(Role::Button, label).rect();
    let fill = harness.ctx.style().visuals.selection.bg_fill;
    harness.output().shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Rect(rect)
            if rect.fill == fill && rect.rect.contains(button.center()))
    })
}

#[test]
fn source_shows_the_file_and_every_git_view_returns_to_the_diff() {
    for (label, key, view) in VIEWS {
        for by_key in [false, true] {
            let mut harness = harness("src/main.rs", |_| {});
            assert!(!shown(&harness, "Full file") && !shown(&harness, "Git Diff"));
            assert!(!shown(&harness, "Preview"), "only Markdown has a preview");
            assert!(highlighted(&harness, "All") && !highlighted(&harness, "Source"));
            click(&mut harness, "Source");
            assert!(harness.state().tabs[0].document_mode);
            assert!(highlighted(&harness, "Source"));
            for (label, ..) in VIEWS {
                assert!(!highlighted(&harness, label), "{label}");
            }
            // The diff layout means nothing for a whole file.
            assert!(!highlighted(&harness, "Unified") && !highlighted(&harness, "Side by side"));
            if by_key {
                harness.key_press_modifiers(egui::Modifiers::COMMAND, key);
                harness.run_steps(2);
            } else {
                click(&mut harness, label);
            }
            let tab = &harness.state().tabs[0];
            assert!(!tab.document_mode, "{label}");
            assert_eq!(tab.view, view);
            assert_eq!(tab.selected, Some(GitPath(b"src/main.rs".to_vec())));
            assert!(highlighted(&harness, label) && !highlighted(&harness, "Source"));
            assert!(shown(&harness, "Unified"));
        }
    }
}

#[test]
fn a_markdown_diff_offers_preview_and_source_and_highlights_the_one_shown() {
    for (first, second) in [("Preview", "Source"), ("Source", "Preview")] {
        let mut harness = harness("docs/README.md", |_| {});
        assert!(!highlighted(&harness, "Preview") && !highlighted(&harness, "Source"));
        for (active, other) in [(first, second), (second, first)] {
            click(&mut harness, active);
            let tab = &harness.state().tabs[0];
            assert!(tab.document_mode);
            assert_eq!(tab.markdown.is_source(), active == "Source");
            assert!(highlighted(&harness, active) && !highlighted(&harness, other));
        }
    }
}

#[test]
fn the_changes_stay_in_sight_and_the_layout_buttons_return_to_them() {
    for (path, label) in [
        ("src/main.rs", "Source"),
        ("docs/README.md", "Source"),
        ("docs/README.md", "Preview"),
    ] {
        let mut harness = harness(path, |tab| tab.view = View::Unstaged);
        click(&mut harness, label);
        assert!(harness.state().tabs[0].document_mode);
        assert!(shown(&harness, "src/main.rs"), "the file list is visible");
        for (layout, unified) in [("Unified", true), ("Side by side", false)] {
            click(&mut harness, layout);
            let tab = &harness.state().tabs[0];
            assert!(!tab.document_mode, "{path}: {label} to {layout}");
            assert_eq!(tab.view, View::Unstaged);
            assert_eq!(harness.state().preferences.unified, unified);
            assert!(highlighted(&harness, "Unstaged") && highlighted(&harness, layout));
            assert!(!highlighted(&harness, label));
            click(&mut harness, label);
            assert!(harness.state().tabs[0].document_mode);
        }
        // A click in the list also shows the diff of that file.
        click(&mut harness, "src/main.rs");
        let tab = &harness.state().tabs[0];
        assert!(!tab.document_mode, "{path}: {label}");
        assert_eq!(tab.selected, Some(GitPath(b"src/main.rs".to_vec())));
    }
}

#[test]
fn moving_to_another_file_by_keyboard_leaves_the_source_of_the_old_one() {
    let mut harness = harness("docs/README.md", |_| {});
    click(&mut harness, "Source");
    let generation = harness.state().tabs[0].generation;
    harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
    harness.run_steps(2);
    let tab = &harness.state().tabs[0];
    assert_eq!(tab.selected, Some(GitPath(b"src/main.rs".to_vec())));
    assert!(!tab.document_mode && tab.presentation.is_none());
    assert!(tab.generation > generation, "the new file is requested");
}

#[test]
fn a_deleted_file_has_no_source_and_an_image_shows_alone() {
    let harness_deleted = harness("docs/README.md", |tab| tab.full_available = false);
    for label in ["Source", "Preview"] {
        let button = harness_deleted.get_by_role_and_label(Role::Button, label);
        assert!(button.accesskit_node().is_disabled(), "{label}");
    }
    let mut harness = harness("logo.png", |_| {});
    click(&mut harness, "Source");
    let pixels = egui::ColorImage::filled([4, 3], egui::Color32::RED);
    let mut document =
        PreparedDocument::from_text("logo.png".into(), String::new(), &CancelToken::default());
    document.images = vec![ComparisonImages {
        before: None,
        after: Some(ImageContent::Loaded(LoadedImage {
            texture: harness
                .ctx
                .load_texture("logo", pixels, egui::TextureOptions::LINEAR),
            width: 4,
            height: 3,
            bytes: 90,
        })),
        single: true,
    }];
    let tab = &mut harness.state_mut().tabs[0];
    tab.loading = false;
    tab.presentation = Some(DiffPresentation::new(Arc::new(document), false));
    harness.run_steps(2);
    assert_eq!(harness.query_all_by_role(Role::Image).count(), 1);
    assert!(highlighted(&harness, "Source"));
}

#[test]
fn a_tab_opened_for_one_file_stays_on_it() {
    for (path, markdown) in [("/repo/src/main.rs", false), ("/repo/README.md", true)] {
        let mut harness = file_tab(path);
        assert_eq!(shown(&harness, "Source"), markdown, "{path}");
        assert_eq!(shown(&harness, "Preview"), markdown, "{path}");
        assert!(!shown(&harness, "Unified") && !shown(&harness, "Side by side"));
        for (label, key, _) in VIEWS {
            assert!(!shown(&harness, label), "{path}: {label}");
            harness.key_press_modifiers(egui::Modifiers::COMMAND, key);
            harness.run_steps(2);
        }
        let tab = &harness.state().tabs[0];
        assert!(tab.document_mode && tab.view == View::All, "{path}");
    }
}
