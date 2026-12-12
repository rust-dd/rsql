use super::controls::accent_gradient;
use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        dialog::{Cancel, Confirm, DialogFooter},
    },
    *,
};

pub(crate) fn confirm_footer(
    label: &'static str,
    destructive: bool,
    anchor: &FocusHandle,
    cx: &App,
) -> DialogFooter {
    let cancel = anchor.clone();
    let confirm = anchor.clone();
    let affirmative = Button::new("ok")
        .small()
        .h(px(36.))
        .px_3()
        .label(label)
        .on_click(move |_, w, cx| {
            confirm.dispatch_action(&Confirm { secondary: false }, w, cx);
        });
    let confirm = if destructive {
        div().child(
            affirmative
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(cx.theme().danger.opacity(0.5))
                        .foreground(cx.theme().danger)
                        .hover(cx.theme().danger.opacity(0.1)),
                )
                .outline(),
        )
    } else {
        div()
            .rounded(cx.theme().radius)
            .bg(accent_gradient())
            .child(
                affirmative.custom(
                    ButtonCustomVariant::new(cx)
                        .foreground(white())
                        .hover(white().opacity(0.1))
                        .active(black().opacity(0.1)),
                ),
            )
    };
    DialogFooter::new()
        .child(div().absolute().size_0().track_focus(anchor))
        .child(
            Button::new("cancel")
                .small()
                .h(px(36.))
                .px_3()
                .ghost()
                .label("Cancel")
                .on_click(move |_, w, cx| cancel.dispatch_action(&Cancel, w, cx)),
        )
        .child(confirm)
}
