//! The parts of the connection form that come from the profile's driver.

use super::fields::{SslState, TextField, TlsChoice, driver_label};
use super::*;
use gpui_kit::component::{
    ActiveTheme,
    select::{Select, SelectItem},
};
use rsql_core::connection::OptionField;
use rsql_core::driver::Driver;
use std::collections::BTreeMap;

pub(super) type DriverState = SelectState<SearchableVec<DriverChoice>>;

#[derive(Clone, Copy)]
pub(super) struct DriverChoice(&'static dyn Driver);

impl PartialEq for DriverChoice {
    fn eq(&self, other: &Self) -> bool {
        self.0.id() == other.0.id()
    }
}

impl SelectItem for DriverChoice {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.0.name().into()
    }

    fn value(&self) -> &Self::Value {
        self
    }
}

pub(super) struct OptionInput {
    field: &'static OptionField,
    state: Entity<InputState>,
    row: FocusRow,
}

fn tls_choices(profile: &ConnectionProfile) -> Vec<TlsChoice> {
    profile
        .form()
        .map_or(&[][..], |form| form.tls_modes)
        .iter()
        .map(TlsChoice)
        .collect()
}

/// Selects `stored` the way the driver reads it, or nothing when the driver has no TLS modes.
pub(super) fn select_tls(
    ssl: &Entity<SslState>,
    profile: &ConnectionProfile,
    stored: &str,
    w: &mut Window,
    cx: &mut App,
) {
    if let Some(mode) = profile.form().and_then(|form| form.stored_tls(stored)) {
        ssl.update(cx, |state, cx| {
            state.set_selected_value(&TlsChoice(mode), w, cx)
        });
    }
}

impl Workspace {
    pub(super) fn tls_select(
        &self,
        profile: &ConnectionProfile,
        subscriptions: &mut Vec<Subscription>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SslState> {
        let choices = tls_choices(profile);
        let selected = profile
            .form()
            .and_then(|form| form.stored_tls(&profile.ssl))
            .and_then(|mode| choices.iter().position(|c| c.0.value == mode.value));
        let ssl = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(choices),
                selected.map(IndexPath::new),
                w,
                cx,
            )
        });
        subscriptions.push(cx.subscribe(&ssl, |view, _, event, cx| {
            if let SelectEvent::Confirm(Some(mode)) = event
                && let Some(form) = view.navigation.form.as_mut().filter(|f| !f.saving)
                && form.profile.ssl != mode.0.value
            {
                form.profile.ssl = mode.0.value.into();
                view.invalidate_form(cx);
            }
        }));
        ssl
    }

    /// A driver select for a new profile when this build has several drivers.
    pub(super) fn driver_select(
        &self,
        mode: Mode,
        profile: &ConnectionProfile,
        subscriptions: &mut Vec<Subscription>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<DriverState>> {
        let drivers = rsql_core::drivers::all();
        if mode != Mode::New || drivers.len() < 2 {
            return None;
        }
        let selected = drivers.iter().position(|d| d.id() == profile.driver);
        let choices = drivers
            .iter()
            .copied()
            .map(DriverChoice)
            .collect::<Vec<_>>();
        let state = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(choices),
                selected.map(IndexPath::new),
                w,
                cx,
            )
        });
        subscriptions.push(cx.subscribe_in(&state, w, |view, _, event, w, cx| {
            if let SelectEvent::Confirm(Some(choice)) = event {
                view.switch_driver(choice.0, w, cx);
            }
        }));
        Some(state)
    }

    /// Reopens the form for `driver`, keeping what the user typed.
    fn switch_driver(
        &mut self,
        driver: &'static dyn Driver,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = self.navigation.form.as_ref().filter(|f| !f.saving) else {
            return;
        };
        let mode = f.mode;
        let Some(mut draft) = self.draft(cx).filter(|d| d.driver != driver.id()) else {
            return;
        };
        draft.driver = driver.id().into();
        draft.options.clear();
        draft.apply_driver_defaults();
        self.open_connection_form(mode, draft, w, cx);
    }

    pub(super) fn option_inputs(
        &self,
        profile: &ConnectionProfile,
        scroll: &ScrollHandle,
        subscriptions: &mut Vec<Subscription>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<OptionInput> {
        let values = profile.options();
        let fields = profile.form().map_or(&[][..], |form| form.options);
        fields
            .iter()
            .map(|field| {
                let value = values.get(field.key).cloned().unwrap_or_default();
                let state = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(field.placeholder)
                        .default_value(value)
                });
                subscriptions.push(cx.subscribe(&state, |view, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.invalidate_form(cx);
                    }
                }));
                let row = FocusRow::new(state.focus_handle(cx), scroll);
                OptionInput { field, state, row }
            })
            .collect()
    }
}

impl Form {
    /// The profile's options with the form's inputs applied; blank inputs drop their key.
    pub(super) fn options_json(&self, cx: &App) -> String {
        let mut values: BTreeMap<_, _> = self.profile.options();
        for input in &self.options {
            let value = input.state.read(cx).value().trim().to_owned();
            if value.is_empty() {
                values.remove(input.field.key);
            } else {
                values.insert(input.field.key.into(), value);
            }
        }
        if values.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&values).unwrap_or_default()
        }
    }

    pub(super) fn driver_field(&self, cx: &App) -> Div {
        let Some(state) = &self.driver else {
            return fields::driver(&self.profile.driver, cx);
        };
        driver_label(cx).child(
            div().h(px(36.)).child(
                Select::new(state)
                    .id("connection-driver")
                    .accessibility_label("Database Type")
                    .disabled(self.saving)
                    .w_full()
                    .h(px(36.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .border_color(cx.theme().border.opacity(0.5))
                    .bg(cx.theme().input.opacity(0.8))
                    .text_color(cx.theme().foreground)
                    .text_size(px(14.))
                    .line_height(px(20.)),
            ),
        )
    }

    pub(super) fn option_fields(&self, w: &Window, cx: &App) -> Vec<Div> {
        self.options
            .iter()
            .map(|input| {
                TextField {
                    id: input.field.key,
                    label: input.field.label,
                    row: &input.row,
                    state: &input.state,
                    ssh: false,
                    masked: false,
                    error: false,
                    disabled: self.saving,
                }
                .render(w, cx)
            })
            .collect()
    }
}
