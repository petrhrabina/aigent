//! Diagrams and formulas as pictures. They are drawn in the background, each of them once, and whoever
//! shows one is drawn again when it is ready.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use futures::lock::Mutex;
use gpui_kit::{
    App, AppContext, EntityId, Global, Image, ImageFormat, Pixels, SharedString,
    Window, px,
};
use mermaid::RenderOptions;

/// With more pictures than this the old ones are forgotten when another conversation or page is shown.
const KEPT: usize = 300;

/// A diagram takes a core for up to ten seconds, so they are drawn one after another.
static DRAWING: Mutex<()> = Mutex::new(());

/// What is drawn and how. The same one is drawn only once.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    Diagram {
        text: SharedString,
        options: Box<RenderOptions>,
    },
    Formula {
        text: SharedString,
        /// It is on a line of its own.
        is_display: bool,
        /// In thousandths of a pixel, so that it can be compared.
        font_size: u32,
        color: [u8; 4],
    },
}

#[derive(Clone)]
pub(crate) struct Picture {
    pub(crate) image: Arc<Image>,
    pub(crate) width: Pixels,
    pub(crate) height: Pixels,
    /// How far from the top is the line that the text around it stands on.
    pub(crate) baseline: Pixels,
}

/// Or why it cannot be drawn.
pub(crate) type Drawn = Result<Picture, SharedString>;

#[derive(Default)]
struct Pictures {
    drawn: HashMap<Source, Drawn>,
    /// The views that wait for a picture that is being drawn.
    waiting: HashMap<Source, HashSet<EntityId>>,
}

impl Global for Pictures {}

/// `None` until it is ready, then the view that asks is drawn again.
pub(crate) fn picture(
    source: Source,
    window: &Window,
    cx: &mut App,
) -> Option<Drawn> {
    let view = window.current_view();
    let pictures = cx.default_global::<Pictures>();
    if let Some(drawn) = pictures.drawn.get(&source) {
        return Some(drawn.clone());
    }
    let waiting = pictures.waiting.entry(source.clone()).or_default();
    let is_first = waiting.is_empty();
    waiting.insert(view);
    if is_first {
        cx.spawn(async move |cx| {
            let asked = source.clone();
            let drawn = cx
                .background_spawn(async move {
                    // A formula takes less than a millisecond, it does not wait for diagrams.
                    let _turn = match &asked {
                        Source::Diagram { .. } => Some(DRAWING.lock().await),
                        Source::Formula { .. } => None,
                    };
                    draw(&asked)
                })
                .await;
            cx.update_global(|pictures: &mut Pictures, cx| {
                let waiting = pictures.waiting.remove(&source).unwrap_or_default();
                pictures.drawn.insert(source, drawn);
                for view in waiting {
                    cx.notify(view);
                }
            });
        })
        .detach();
    }
    None
}

/// The pictures are kept as long as what is in sight can show them. Forgetting one in sight would mean
/// drawing it for ever.
pub fn forget_old(cx: &mut App) {
    let pictures = cx.default_global::<Pictures>();
    if pictures.drawn.len() > KEPT {
        pictures.drawn.clear();
    }
}

fn draw(source: &Source) -> Drawn {
    match source {
        Source::Diagram { text, options } => {
            let diagram = mermaid::render(text, options)
                .map_err(|error| SharedString::from(error.to_string()))?;
            Ok(Picture {
                image: svg(diagram.svg),
                width: px(diagram.width),
                height: px(diagram.height),
                baseline: px(diagram.height),
            })
        }
        Source::Formula {
            text,
            is_display,
            font_size,
            color,
        } => {
            let setting = math::Setting {
                display: *is_display,
                font_size: *font_size as f32 / 1000.,
                color: *color,
            };
            let formula = math::render(text, setting).map_err(|error| {
                // It is shown as its source, which says enough. The reason is for us.
                tracing::debug!(%error, source = %text, "a formula was not typeset");
                SharedString::from(error.to_string())
            })?;
            Ok(Picture {
                image: svg(formula.svg),
                width: px(formula.width),
                height: px(formula.height + formula.depth),
                baseline: px(formula.height),
            })
        }
    }
}

fn svg(text: String) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, text.into_bytes()))
}
