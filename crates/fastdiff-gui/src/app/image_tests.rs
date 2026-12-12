use super::tests::viewer;
use super::*;
use crate::worker::{
    PreparedDocument,
    image::{ComparisonImages, ImageContent, LoadedImage},
};
use egui_kittest::{Harness, kittest::Queryable};
use fastdiff_core::{CancelToken, Comparison, DiffDocument, ImageSides, ImageSource};

fn loaded(context: &egui::Context) -> ImageContent {
    let pixels = egui::ColorImage::filled([4, 3], egui::Color32::RED);
    ImageContent::Loaded(LoadedImage {
        texture: context.load_texture("test", pixels, egui::TextureOptions::LINEAR),
        width: 120,
        height: 80,
        bytes: 3_482,
    })
}

fn picture_document(
    label: &str,
    before: Option<ImageContent>,
    after: Option<ImageContent>,
) -> Arc<PreparedDocument> {
    let source = || {
        Some(ImageSource::File {
            path: "x.png".into(),
        })
    };
    let comparison = Comparison {
        label: label.into(),
        patch: String::new(),
        rows: Vec::new(),
        summary: Some("Binary file changed; text preview unavailable.".into()),
        images: Some(ImageSides {
            before: before.as_ref().and(source()),
            after: after.as_ref().and(source()),
        }),
    };
    let mut prepared = PreparedDocument::new(
        DiffDocument {
            comparisons: vec![comparison],
        },
        &CancelToken::default(),
    );
    prepared.images = vec![ComparisonImages {
        before,
        after,
        single: false,
    }];
    Arc::new(prepared)
}

fn show(harness: &mut Harness<'static, Fastdiff>, document: Arc<PreparedDocument>, unified: bool) {
    let tab = &mut harness.state_mut().tabs[0];
    tab.presentation = Some(DiffPresentation::new(document, unified));
    harness.state_mut().preferences.unified = unified;
    harness.run();
}

fn images(harness: &Harness<'static, Fastdiff>) -> usize {
    harness
        .query_all_by_role(egui::accesskit::Role::Image)
        .count()
}

#[test]
fn changed_images_show_before_and_after_with_captions_and_fit_the_layout() {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 800.0))
        .build_state(|context, app| app.show(context), viewer());
    harness.run();
    let context = harness.ctx.clone();
    let caption = |role: &str| format!("{role} · 120 × 80 · 3.4 KB");

    // Side by side: two columns on one row; unified stacks them. Both captions stay readable.
    let both = picture_document("Untracked", Some(loaded(&context)), Some(loaded(&context)));
    show(&mut harness, Arc::clone(&both), false);
    assert_eq!(images(&harness), 2);
    assert!(harness.query_by_label("Untracked").is_some());
    assert!(
        harness
            .query_by_label("Untracked: Binary file changed; text preview unavailable.")
            .is_none()
    );
    let before = harness.get_by_label(&caption("Before")).rect();
    let after = harness.get_by_label(&caption("After")).rect();
    assert!(after.left() > before.right() && (after.top() - before.top()).abs() < 1.0);
    // Each picture is centered under its caption, and the heading over both columns.
    for (role, center) in [("Before", before.center().x), ("After", after.center().x)] {
        let label = format!("Image: {}", caption(role));
        let picture = harness.get_by_label(&label).rect();
        assert!((picture.center().x - center).abs() < 1.0, "{role}");
    }
    let heading = harness.get_by_label("Untracked").rect().center().x;
    assert!((heading - (before.center().x + after.center().x) / 2.0).abs() < 1.0);
    show(&mut harness, both, true);
    let before = harness.get_by_label(&caption("Before")).rect();
    let after = harness.get_by_label(&caption("After")).rect();
    assert!(after.top() > before.bottom() && (after.center().x - before.center().x).abs() < 1.0);

    // A deleted image has only a Before; a failing side explains itself and spares the other.
    show(
        &mut harness,
        picture_document("Staged", Some(loaded(&context)), None),
        false,
    );
    assert_eq!(images(&harness), 1);
    assert!(harness.query_by_label(&caption("Before")).is_some());
    assert!(harness.query_by_label(&caption("After")).is_none());
    let broken = Some(ImageContent::Message(
        "Image exceeds the 10 MiB loading limit".into(),
    ));
    show(
        &mut harness,
        picture_document("Staged", Some(loaded(&context)), broken),
        false,
    );
    assert_eq!(images(&harness), 1);
    assert!(
        harness
            .query_by_label("After · Image exceeds the 10 MiB loading limit")
            .is_some()
    );

    // The UI font draws the separators used in captions.
    let font = egui::FontId::proportional(14.0);
    assert!(
        harness
            .ctx
            .fonts_mut(|fonts| ['·', '×'].iter().all(|c| fonts.has_glyph(&font, *c)))
    );
}
