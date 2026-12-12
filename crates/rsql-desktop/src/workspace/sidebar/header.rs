use super::*;

fn header_button(label: &'static str, icon: IconName, hover: Hsla) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(label)
        .accessibility_label(label)
        .size(px(24.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .hover(move |s| s.bg(hover))
        .child(Icon::new(icon).size(px(12.)))
        .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
}

impl Workspace {
    pub(super) fn connections_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let hover = if theme.is_dark() {
            white().opacity(0.06)
        } else {
            black().opacity(0.04)
        };
        div()
            .id("connections-header")
            .test_support()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .h(px(48.))
            .px_3()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(theme::controls::tracked("CONNECTIONS", 10., 0.1)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        header_button("Collapse all", IconName::ChevronsDownUp, hover)
                            .on_click(cx.listener(|v, _, _, cx| v.collapse_projects(cx))),
                    )
                    .child(
                        header_button("New connection", IconName::Plus, hover)
                            .disabled(self.navigation.busy)
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.open_form(ConnectionProfile::default(), w, cx)
                            })),
                    ),
            )
    }

    fn collapse_projects(&mut self, cx: &mut Context<Self>) {
        let connections = self.session.connections.borrow();
        for group in connections.groups() {
            self.navigation
                .collapsed
                .insert((group[0].id.clone(), Branch::Server));
        }
        for profile in &connections.profiles {
            self.navigation
                .collapsed
                .insert((profile.id.clone(), Branch::Database));
        }
        drop(connections);
        for catalog in self.navigation.catalogs.values_mut() {
            catalog.collapse();
        }
        cx.notify();
    }
}
