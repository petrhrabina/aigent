//! Mermaid diagrams: rendering off the UI thread and the diagram view.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{Receiver, Sender, channel},
    },
};

use floem::{
    AnyView, IntoView, ParentView,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate},
    views::{Decorators, Label, Stack, Svg},
};
use mermaid::{CachedRender, DiagramCache, RenderOptions, RenderedDiagram};

use crate::{
    blocks::{Ctx, TextKind, plain_text_view},
    inline::InlineText,
};

/// Number of diagrams kept by the cache shared by all Markdown views.
const SHARED_CACHE_CAPACITY: usize = 128;

/// Upper bound on the threads that render diagrams.
const MAX_WORKERS: usize = 4;

/// The diagram cache used when the host does not supply one.
pub(crate) fn shared_cache() -> Arc<DiagramCache> {
    static CACHE: OnceLock<Arc<DiagramCache>> = OnceLock::new();
    CACHE
        .get_or_init(|| Arc::new(DiagramCache::new(SHARED_CACHE_CAPACITY)))
        .clone()
}

/// A diagram to render and where to deliver the result.
struct Job {
    source: String,
    options: RenderOptions,
    cache: Arc<DiagramCache>,
    deliver: Box<dyn FnOnce(CachedRender) + Send>,
}

/// Queues `job` for the render threads, starting them on first use.
fn submit(job: Job) {
    static QUEUE: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        let workers = std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .clamp(1, MAX_WORKERS);
        let mut started = 0;
        for index in 0..workers {
            let receiver = receiver.clone();
            match std::thread::Builder::new()
                .name(format!("mermaid-render-{index}"))
                .spawn(move || work(&receiver))
            {
                Ok(_) => started += 1,
                Err(error) => {
                    tracing::error!("cannot start a diagram render thread: {error}");
                }
            }
        }
        (started > 0).then(|| Mutex::new(sender))
    });
    let job = match queue {
        Some(sender) => {
            let sent = match sender.lock() {
                Ok(sender) => sender.send(job),
                Err(poisoned) => poisoned.into_inner().send(job),
            };
            match sent {
                Ok(()) => return,
                Err(error) => {
                    tracing::error!(
                        "diagram render threads are gone, rendering inline"
                    );
                    error.0
                }
            }
        }
        None => job,
    };
    // No worker: render here rather than never.
    run(job);
}

fn work(receiver: &Mutex<Receiver<Job>>) {
    loop {
        let job = {
            let receiver = match receiver.lock() {
                Ok(receiver) => receiver,
                Err(poisoned) => poisoned.into_inner(),
            };
            receiver.recv()
        };
        match job {
            Ok(job) => run(job),
            // Nothing sends jobs any more.
            Err(_) => return,
        }
    }
}

fn run(job: Job) {
    let result = job.cache.get_or_render(&job.source, &job.options);
    if let Err(error) = &result {
        tracing::debug!("mermaid diagram failed to render: {error}");
    }
    (job.deliver)(result);
}

/// What the diagram view shows.
#[derive(Clone)]
enum DiagramState {
    /// The first render is under way.
    Pending,
    Ready(Arc<RenderedDiagram>),
    Failed(String),
}

impl From<CachedRender> for DiagramState {
    fn from(result: CachedRender) -> Self {
        match result {
            Ok(diagram) => DiagramState::Ready(diagram),
            Err(error) => DiagramState::Failed(error.to_string()),
        }
    }
}

/// A Mermaid diagram.
///
/// It is rendered on a worker thread with the colours of the theme; until
/// the result arrives a placeholder is shown. When the theme changes the old
/// picture stays until the new one is ready.
pub(crate) fn diagram_view(ctx: &Ctx, source: &str) -> AnyView {
    let state = RwSignal::new(DiagramState::Pending);
    let scope = Scope::current();
    let generation = Rc::new(Cell::new(0u64));
    let source: Arc<str> = Arc::from(source);
    {
        let ctx = ctx.clone();
        let source = source.clone();
        Effect::new(move |_| {
            let options = ctx.mermaid_options.get();
            let current = generation.get() + 1;
            generation.set(current);
            if let Some(cached) = ctx.cache.get(&source, &options) {
                state.set(cached.into());
                return;
            }
            let generation = generation.clone();
            let deliver = scope.create_sender(move |result: CachedRender| {
                // A later request (another theme) supersedes this one.
                if generation.get() == current {
                    state.set(result.into());
                }
            });
            // Lets a headless test's `settle` wait for the render.
            let pending =
                floem::settle::PendingWork::current().guard("mermaid render");
            submit(Job {
                source: source.to_string(),
                options,
                cache: ctx.cache.clone(),
                deliver: Box::new(move |result| {
                    deliver(result);
                    drop(pending);
                }),
            });
        });
    }

    let ctx = ctx.clone();
    Stack::new()
        .children_from(
            move || state.get(),
            move |state| match state {
                DiagramState::Pending => placeholder(&ctx),
                DiagramState::Ready(diagram) => picture(&diagram),
                DiagramState::Failed(message) => error_box(&ctx, &message, &source),
            },
        )
        .style(|s| s.width_full().min_width(0.0))
        .debug_name("MermaidDiagram")
        .into_any()
}

fn placeholder(ctx: &Ctx) -> AnyView {
    let theme = ctx.theme;
    Label::new("Rendering diagram\u{2026}")
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            s.width_full()
                .padding(theme.box_padding)
                .border_radius(6.0)
                .background(theme.code_block_background)
                .color(theme.dim_text)
                .font_size(theme.font_size)
        })
        .into_any()
}

/// The rendered diagram: shown at its natural size, scaled down when the
/// view is narrower, never scaled up. No colour is set on the vector view,
/// so the colours of the diagram are kept.
fn picture(diagram: &RenderedDiagram) -> AnyView {
    let (width, height) = (diagram.width, diagram.height);
    let ratio = if height > 0.0 { width / height } else { 1.0 };
    Svg::new(diagram.svg.clone())
        .style(move |s| {
            s.width(width)
                .max_width_full()
                .aspect_ratio(ratio)
                .flex_shrink(1.0)
        })
        .semantics(|node| node.set_label("Mermaid diagram"))
        .into_any()
}

/// Shown in place of a diagram that failed to render: the message and the
/// source, so the user can fix it.
fn error_box(ctx: &Ctx, message: &str, source: &str) -> AnyView {
    let theme = ctx.theme;
    Stack::vertical()
        .children((
            plain_text_view(
                ctx,
                InlineText::plain("Mermaid diagram could not be rendered"),
                TextKind::ErrorTitle,
            ),
            plain_text_view(ctx, InlineText::plain(message), TextKind::Error),
            plain_text_view(
                ctx,
                InlineText::plain(source.trim_end()),
                TextKind::CodeWrapped,
            ),
        ))
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            s.width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding(theme.box_padding)
                .border(1.0)
                .border_color(theme.error)
                .border_radius(6.0)
                .background(theme.code_block_background)
        })
        .accessible_role(floem::accesskit::Role::Alert)
        .debug_name("MermaidError")
        .into_any()
}
