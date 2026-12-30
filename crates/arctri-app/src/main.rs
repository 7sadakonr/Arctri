//! Arctri, drawn with GPUI around `arctri-core`. This stage opens one terminal of the core: the gate of the port.
mod backend;
mod fonts;
mod paths;
#[cfg(feature = "screenshot")]
mod shot;
mod terminal;

use arctri_core::Paths;
use backend::{Backend, Incoming};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::{
    div, prelude::*, px, rgb, size, App, AppContext, Bounds, Context, Entity, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use serde_json::json;
use std::collections::HashMap;
use terminal::session::{GridSize, Session};
use terminal::view::{Metrics, TerminalView};

const HEADER: f32 = 72.0;

struct Gate {
    backend: Backend,
    terminal: Option<(String, Entity<TerminalView>)>,
    /// Output that came before `session:create` answered.
    early: HashMap<String, String>,
    metrics: Metrics,
    note: SharedString,
}

impl Gate {
    fn new(
        backend: Backend,
        mut incoming: UnboundedReceiver<Incoming>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(message) = incoming.next().await {
                if this.update(cx, |gate, cx| gate.on(message, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let metrics = Metrics::measure(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Err(e) = Self::open(this.clone(), cx).await {
                let _ = this.update(cx, |gate, cx| {
                    gate.note = e.to_string().into();
                    cx.notify();
                });
            }
        })
        .detach();
        Self {
            backend,
            terminal: None,
            early: HashMap::new(),
            metrics,
            note: "กำลังเปิดเชลล์…".into(),
        }
    }

    async fn open(
        this: gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> anyhow::Result<()> {
        let backend = this.update(cx, |gate, _| gate.backend.clone())?;
        let found = backend
            .call("profiles:list", json!({ "waitWsl": true }))
            .await?
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let profile = found["defaultProfileId"]
            .as_str()
            .or_else(|| found["profiles"][0]["id"].as_str())
            .ok_or_else(|| anyhow::anyhow!("no shell was found"))?
            .to_string();
        let grid = this.update_in(cx, |gate, window, _| gate.grid(window))?;
        let info = backend
            .call(
                "session:create",
                json!({ "profileId": profile, "kind": "shell", "presentation": "classic",
                        "cols": grid.cols, "rows": grid.rows }),
            )
            .await?
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let id = info["id"].as_str().unwrap_or_default().to_string();
        this.update_in(cx, |gate, window, cx| {
            let link = Some((id.clone(), gate.backend.clone()));
            let (mut session, events) = Session::new(link, grid, 10_000);
            if let Some(chunk) = gate.early.remove(&id) {
                session.output(&chunk);
            }
            let metrics = gate.metrics;
            let view = cx.new(|cx| {
                let mut view = TerminalView::new(session, events, metrics, cx);
                view.visible = true;
                view
            });
            let focus = view.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            gate.terminal = Some((id, view));
            gate.note = "".into();
            cx.notify();
        })?;
        Ok(())
    }

    fn grid(&self, window: &Window) -> GridSize {
        let area = window.viewport_size();
        self.metrics
            .grid(size(area.width, area.height - px(HEADER)))
    }

    fn on(&mut self, message: Incoming, cx: &mut Context<Self>) {
        match message {
            Incoming::Data { id, chunk } => match &self.terminal {
                Some((own, view)) if *own == id => {
                    view.update(cx, |view, _| view.output(&chunk));
                }
                _ => self.early.entry(id).or_default().push_str(&chunk),
            },
            Incoming::Event { channel, payload } => {
                if channel == "session:changed" && payload["state"] == "exited" {
                    if let Some((own, view)) = &self.terminal {
                        if payload["id"] == own.as_str() {
                            let code = payload["exit"]["code"].as_u64().unwrap_or(0) as u32;
                            view.update(cx, |view, _| view.session.exited(code));
                        }
                    }
                }
            }
        }
    }
}

impl Render for Gate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = self.grid(window);
        let terminal = self.terminal.as_ref().map(|(_, view)| view.clone());
        if let Some(view) = &terminal {
            view.update(cx, |view, _| view.session.resize(grid));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0a0a0a))
            .text_color(rgb(0xededed))
            .font_family("IBM Plex Sans Thai Looped")
            .child(
                div()
                    .h(px(HEADER))
                    .px_2()
                    .pt_2()
                    .child("ที่นี่ นี้ ปั๊ม กี่ ฟื้น ป้า ผู้ใหญ่ ปู่ ญี่ปุ่น น้ำ กำ ซ้ำ")
                    .child(self.note.clone()),
            )
            .children(terminal.map(|view| div().flex_1().child(view)))
    }
}

fn main() {
    // the copy of this program that holds the terminals while the app is closed: no window, nothing of the app
    #[cfg(unix)]
    if std::env::args().any(|a| a == arctri_core::daemon::DAEMON_FLAG) {
        std::process::exit(arctri_core::daemon::run());
    }
    let user_data = paths::user_data();
    if let Err(e) = std::fs::create_dir_all(&user_data) {
        eprintln!("could not create {}: {e}", user_data.display());
        std::process::exit(1);
    }
    let (backend, incoming) = Backend::new(Paths {
        user_data,
        resources: paths::resources(),
    });
    gpui_platform::application().run(move |cx: &mut App| {
        fonts::load(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let quit = backend.clone();
        let _quitting = cx.on_app_quit(move |_| {
            quit.shutdown(false);
            async {}
        });
        _quitting.detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.0), px(700.0)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Arctri GPUI".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                #[cfg(feature = "screenshot")]
                shot::schedule(window, cx);
                Gate::new(backend, incoming, window, cx)
            })
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opened.await {
                eprintln!("could not open the window: {e}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
