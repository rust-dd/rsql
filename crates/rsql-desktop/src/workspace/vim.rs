use super::*;
use gpui_kit::component::{
    ActiveTheme,
    input::{Redo, Undo},
};
use rsql_desktop::clipboard_order::ClipboardWrite;
use rsql_desktop::vim::{History, Host, Key, Mode, Outcome, Register, Response, Selection, Vim};

/// The system clipboard as Vim's unnamed register.
struct Clipboard<'a> {
    cx: &'a mut App,
    /// The last yank, which remembers whether the clipboard text holds whole lines.
    last: &'a mut Option<Register>,
    page_rows: usize,
}

impl Host for Clipboard<'_> {
    fn read_register(&mut self) -> Option<Register> {
        let text = self.cx.read_from_clipboard()?.text()?;
        let linewise = match self.last.as_ref() {
            Some(last) if last.text == text => last.linewise,
            _ => text.ends_with('\n'),
        };
        Some(Register { text, linewise })
    }

    fn write_register(&mut self, register: Register) {
        ClipboardWrite::begin(self.cx);
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(register.text.clone()));
        *self.last = Some(register);
    }

    fn page_rows(&self) -> usize {
        self.page_rows
    }
}

fn key(keystroke: &Keystroke) -> Option<Key> {
    let modifiers = &keystroke.modifiers;
    if modifiers.platform || modifiers.function {
        return None;
    }
    // AltGr arrives as Ctrl+Alt on Windows and still types a character.
    if modifiers.control && !modifiers.alt {
        let mut chars = keystroke.key.chars();
        return match (chars.next(), chars.next()) {
            (Some(c), None) => Some(Key::Ctrl(c.to_ascii_lowercase())),
            _ => None,
        };
    }
    let named = match keystroke.key.as_str() {
        "escape" => Key::Escape,
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "tab" => Key::Tab,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        _ => {
            // Layouts differ in where `$` or `{` live, so the typed character decides.
            let mut chars = keystroke.key_char.as_deref()?.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) if !c.is_control() => Some(Key::Char(c)),
                _ => None,
            };
        }
    };
    Some(named)
}

fn selection(state: &EditorState) -> Selection {
    Selection {
        range: state.selected_range(),
        reversed: state.is_selection_reversed(),
    }
}

/// Shows Normal mode with a block caret and keeps an IME from composing its commands.
pub(super) fn set_caret(
    state: &mut EditorState,
    mode: Option<Mode>,
    cx: &mut Context<EditorState>,
) {
    state.set_block_caret(mode == Some(Mode::Normal), cx);
    state.set_text_input_enabled(mode.is_none_or(|mode| mode == Mode::Insert));
}

impl Workspace {
    pub(super) fn vim_keys(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let owner = cx.weak_entity();
        let handle = window.window_handle();
        cx.intercept_keystrokes(move |event, w, cx| {
            if w.window_handle() != handle {
                return;
            }
            let Some(view) = owner.upgrade() else { return };
            if view.update(cx, |view, cx| view.vim_key(&event.keystroke, w, cx)) {
                cx.stop_propagation();
            }
        })
    }

    fn vim_key(&mut self, keystroke: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.session.documents.borrow().vim {
            return false;
        }
        let Some(key) = key(keystroke) else {
            return false;
        };
        let Some(owner) = self.focused_owner(w, cx) else {
            return false;
        };
        let state = self.editors[&owner].state.clone();
        if state.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
            return false;
        }
        if self.editors[&owner].vim.mode() == Mode::Insert
            && matches!(key, Key::Escape | Key::Ctrl('['))
        {
            self.dismiss_language_menu(w, cx);
        }
        let (text, selection, page_rows) = {
            let s = state.read(cx);
            let rows = s.visible_row_range().map_or(0, |rows| rows.len());
            (s.text().clone(), selection(s), rows)
        };
        let Some(live) = self.editors.get_mut(&owner) else {
            return false;
        };
        let mut clipboard = Clipboard {
            cx,
            last: &mut self.vim_register,
            page_rows,
        };
        let Response::Handled(outcome) = live.vim.key(key, &text, &selection, &mut clipboard)
        else {
            return false;
        };
        let mode = live.vim.mode();
        Self::apply_vim(&state, outcome, mode, w, cx);
        cx.notify();
        true
    }

    fn apply_vim(
        state: &Entity<EditorState>,
        outcome: Outcome,
        mode: Mode,
        w: &mut Window,
        cx: &mut App,
    ) {
        state.update(cx, |s, cx| {
            if let Some((range, text)) = outcome.edit {
                s.set_selected_range(range, cx);
                s.replace(text, w, cx);
            }
            if let Some(selection) = outcome.selection {
                s.set_selected_range_with_direction(selection.range, selection.reversed, cx);
            }
            set_caret(s, Some(mode), cx);
        });
        let (action, count) = match outcome.history {
            Some(History::Undo(count)) => (Box::new(Undo) as Box<dyn Action>, count),
            Some(History::Redo(count)) => (Box::new(Redo) as Box<dyn Action>, count),
            None => return,
        };
        for _ in 0..count {
            w.dispatch_action(action.boxed_clone(), cx);
        }
    }

    /// Lets Vim follow selection changes it did not make, such as mouse clicks.
    pub(super) fn vim_sync(&mut self, owner: &Owner, cx: &mut Context<Self>) {
        if !self.session.documents.borrow().vim {
            return;
        }
        let Some(live) = self.editors.get_mut(owner) else {
            return;
        };
        let state = live.state.clone();
        let (text, current) = {
            let s = state.read(cx);
            (s.text().clone(), selection(s))
        };
        let before = live.vim.mode();
        let correction = live.vim.sync(&text, &current);
        if live.vim.mode() != before {
            cx.notify();
        }
        if let Some(selection) = correction {
            state.update(cx, |s, cx| {
                s.set_selected_range_with_direction(selection.range, selection.reversed, cx)
            });
        }
    }

    pub(super) fn toggle_vim(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let enabled = {
            let mut docs = self.session.documents.borrow_mut();
            docs.vim = !docs.vim;
            docs.vim
        };
        for live in self.editors.values_mut() {
            live.vim = Vim::new();
        }
        if enabled {
            for owner in self.editors.keys().cloned().collect::<Vec<_>>() {
                self.vim_sync(&owner, cx);
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// The Vim mode of the editor on `side`, while Vim mode is on.
    pub(super) fn vim_mode(&self, side: Side) -> Option<Mode> {
        let docs = self.session.documents.borrow();
        if !docs.vim {
            return None;
        }
        let tab = docs.active()?;
        Some(self.editors.get(&(tab.id.clone(), side))?.vim.mode())
    }

    pub(super) fn vim_badge(mode: Mode, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .absolute()
            .bottom_2()
            .right_3()
            .px_1p5()
            .rounded_sm()
            .bg(theme.muted)
            .text_xs()
            .line_height(px(16.))
            .font_family(theme.mono_font_family.clone())
            .text_color(theme.muted_foreground)
            .child(mode.label())
    }
}
