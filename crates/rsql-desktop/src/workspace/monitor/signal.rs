use super::*;
use gpui_kit::component::{
    ActiveTheme, Disableable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    label::Label,
};
use theme::{confirm::confirm_footer, controls::compact_button};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Signal {
    Cancel,
    Terminate,
}

impl Signal {
    fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel query",
            Self::Terminate => "Terminate session",
        }
    }

    fn prompt(self, pid: i32) -> String {
        match self {
            Self::Cancel => {
                format!("Stop the query running in backend {pid}? The session stays connected.")
            }
            Self::Terminate => {
                format!(
                    "Close the connection of backend {pid}? Its open transaction is rolled back."
                )
            }
        }
    }

    fn outcome(self, pid: i32, sent: bool) -> (SharedString, Tone) {
        let text = match (self, sent) {
            (_, false) => format!("Backend {pid} is no longer running."),
            (Self::Cancel, true) => format!("Sent a cancel request to backend {pid}."),
            (Self::Terminate, true) => format!("Terminated backend {pid}."),
        };
        (text.into(), if sent { Tone::Good } else { Tone::Neutral })
    }
}

#[derive(Clone)]
struct Target {
    pid: i32,
    summary: SharedString,
}

impl Rows {
    fn target(&self, i: usize) -> Option<Target> {
        let (pid, user, query) = match self {
            Self::Activity(r) => r.get(i).map(|r| (&r.pid, &r.user, &r.query))?,
            Self::Locks(r) => r.rows.get(i).map(|r| (&r.pid, &r.user, &r.query))?,
            _ => return None,
        };
        let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
        let summary = match (user.is_empty(), query.is_empty()) {
            (_, true) => user.clone(),
            (true, false) => query,
            (false, false) => format!("{user} · {query}"),
        };
        Some(Target {
            pid: pid.parse().ok()?,
            summary: summary.into(),
        })
    }
}

impl Panel {
    pub(super) fn signal_bar(&self, rows: &Rows, i: usize, cx: &Context<Self>) -> Option<Div> {
        let caps = self
            .session
            .connections
            .borrow()
            .capabilities(&self.capture.project);
        if !caps.cancel_backends {
            return None;
        }
        let target = rows.target(i)?;
        let busy = self.signal.is_some();
        let danger = cx.theme().danger;
        let button = |id: &'static str, signal: Signal| {
            let target = target.clone();
            compact_button(Button::new(id))
                .label(signal.label())
                .disabled(busy)
                .on_click(
                    cx.listener(move |p, _, w, cx| p.ask_signal(signal, target.clone(), w, cx)),
                )
        };
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .gap_2()
                .child(button("monitor-cancel-query", Signal::Cancel).outline())
                .child(
                    button("monitor-terminate", Signal::Terminate)
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(danger.opacity(0.5))
                                .foreground(danger)
                                .hover(danger.opacity(0.1)),
                        )
                        .outline(),
                ),
        )
    }

    fn ask_signal(
        &mut self,
        signal: Signal,
        target: Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current() || self.signal.is_some() {
            return;
        }
        let panel = cx.weak_entity();
        let anchor = cx.focus_handle();
        w.open_alert_dialog(cx, move |dialog, _, cx| {
            let confirm = panel.clone();
            let pid = target.pid;
            dialog
                .confirm()
                .centered()
                .width(px(400.))
                .title(Label::new(signal.label()).font_weight(FontWeight::SEMIBOLD))
                .description(Label::new(signal.prompt(pid)).text_color(cx.theme().muted_foreground))
                .child(
                    div()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .bg(cx.theme().muted.opacity(0.5))
                        .text_size(px(12.))
                        .text_color(cx.theme().muted_foreground)
                        .whitespace_normal()
                        .line_clamp(4)
                        .text_ellipsis()
                        .child(target.summary.clone()),
                )
                .footer(confirm_footer(
                    signal.label(),
                    signal == Signal::Terminate,
                    &anchor,
                    cx,
                ))
                .on_ok(move |_, _, cx| {
                    let _ = confirm.update(cx, |p, cx| p.send_signal(signal, pid, cx));
                    true
                })
        });
    }

    fn send_signal(&mut self, signal: Signal, pid: i32, cx: &mut Context<Self>) {
        if !self.current() || self.signal.is_some() {
            return;
        }
        self.signal = Some(signal);
        self.notice = None;
        let capture = self.capture.clone();
        let services = self.session.services.clone();
        let mut stop = self.session.preflight_stop.subscribe();
        let job = self.session.runtime.spawn(async move {
            let mut generation = capture.generation.clone();
            let cancelled = async {
                tokio::select! {
                    _ = generation.changed() => (),
                    _ = capture.route.retired() => (),
                    _ = stop.wait_for(|v| *v) => (),
                }
            };
            let terminate = signal == Signal::Terminate;
            services
                .run_metadata(&capture.project, cancelled, async |session| {
                    session.signal_backend(pid, terminate).await
                })
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |panel, cx| {
            let result = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = panel.update(cx, |p, cx| p.signalled(signal, pid, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn signalled(
        &mut self,
        signal: Signal,
        pid: i32,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        self.signal = None;
        self.notice = Some(match result {
            Ok(sent) => signal.outcome(pid, sent),
            Err(error) => (error.into(), Tone::Danger),
        });
        self.inspection = None;
        // A load already in flight may predate the signal, so restart it.
        match &self.pending {
            Some(cycle) => {
                cycle.cancel.send_replace(true);
            }
            None => self.refresh(cx),
        }
        cx.notify();
    }
}
