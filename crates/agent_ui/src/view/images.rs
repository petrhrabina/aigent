//! Images: the small ones of the message that is written, and those of the messages sent.

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    prelude::UnitExt,
    reactive::{RwSignal, SignalGet, SignalWith},
    style::ObjectFit,
    views::{Decorators, Img, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, text_button},
};
use crate::message::PromptImage;

const THUMBNAIL: f32 = 56.0;
/// The most height of an image in the transcript.
const HEIGHT: f32 = 240.0;

/// The images that will be sent with the message, and why one was not added.
pub(crate) fn attached(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let images = move || active.get().unsent.images.get();
    let thumbnails = {
        let cx = cx.clone();
        Stack::horizontal()
            .children_from(images, move |images| {
                let images = images.into_iter().enumerate();
                images
                    .map(|(at, image)| thumbnail(at, image, &cx))
                    .collect::<Vec<_>>()
            })
            .style(move |s| {
                s.flex_row()
                    .flex_wrap(floem::taffy::FlexWrap::Wrap)
                    .width_full()
                    .gap(8.0)
                    .apply_if(images().is_empty(), |s| s.hide())
            })
    };
    let problem = cx.data.compose.problem;
    let theme = cx.theme.clone();
    let note =
        Label::new(move || problem.get().unwrap_or_default()).style(move |s| {
            let theme = theme();
            s.color(theme.error)
                .font_size(theme.small_font_size)
                .text_wrap()
                .min_width(0.0)
                .apply_if(problem.with(Option::is_none), |s| s.hide())
        });
    Stack::vertical()
        .children((thumbnails, note))
        .style(move |s| {
            let is_empty = images().is_empty() && problem.with(Option::is_none);
            s.flex_col()
                .width_full()
                .gap(4.0)
                .apply_if(is_empty, |s| s.hide())
        })
}

fn thumbnail(at: usize, image: PromptImage, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let picture = Img::new(image.bytes.to_vec())
        .accessible_role(Role::Image)
        .accessible_label(format!("Image {}", at + 1))
        .style(move |s| {
            s.size(THUMBNAIL, THUMBNAIL)
                .object_fit(ObjectFit::Cover)
                .border(1.0)
                .border_radius(4.0)
                .border_color(theme().border)
        });
    let data = cx.data.clone();
    let remove = text_button(
        "×",
        format!("Remove Image {}", at + 1),
        &cx.theme,
        ButtonKind::Plain,
        || false,
        move || data.remove_image(at),
    )
    .accessible_label(format!("Remove Image {}", at + 1))
    .style(|s| {
        s.absolute()
            .inset_top(-4.0)
            .inset_right(-4.0)
            .padding_horiz(4.0)
            .padding_vert(1.0)
            .font_size(9.0)
    });
    Stack::new()
        .children((picture, remove))
        .style(|s| s.size(THUMBNAIL, THUMBNAIL).flex_shrink(0.0))
        .into_any()
}

/// The images of a message that was sent.
pub(crate) fn sent_images(images: RwSignal<Vec<PromptImage>>) -> impl IntoView {
    Stack::vertical()
        .children_from(
            move || images.get(),
            |images| {
                images
                    .into_iter()
                    .map(|image| {
                        let (width, height) = image.size();
                        let scale = (HEIGHT / height).min(1.0);
                        let picture = Img::new(image.bytes.to_vec())
                            .accessible_role(Role::Image)
                            .accessible_label("Image")
                            .style(move |s| {
                                s.width(width * scale)
                                    .max_width(100.0.pct())
                                    .aspect_ratio(width / height)
                            });
                        picture.into_any()
                    })
                    .collect::<Vec<_>>()
            },
        )
        .style(move |s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .apply_if(images.with(Vec::is_empty), |s| s.hide())
        })
}
