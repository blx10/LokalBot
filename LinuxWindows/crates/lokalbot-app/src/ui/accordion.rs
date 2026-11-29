use std::collections::HashMap;

use gpui_kit::{App, BorrowAppContext as _, Global, Window};

use super::Ico;

#[derive(Default)]
pub struct AccordionState {
    overrides: HashMap<String, bool>,
}

impl Global for AccordionState {}

impl AccordionState {
    fn is_expanded(&self, key: &str, default_expanded: bool) -> bool {
        self.overrides.get(key).copied().unwrap_or(default_expanded)
    }

    fn set_expanded(&mut self, key: String, expanded: bool) {
        self.overrides.insert(key, expanded);
    }
}

pub fn is_expanded(key: &str, default_expanded: bool, cx: &App) -> bool {
    cx.try_global::<AccordionState>()
        .map_or(default_expanded, |state| state.is_expanded(key, default_expanded))
}

pub fn set_expanded(key: impl Into<String>, expanded: bool, cx: &mut App) {
    let key = key.into();
    if !cx.has_global::<AccordionState>() {
        cx.set_global(AccordionState::default());
    }
    cx.update_global::<AccordionState, _>(|state, _| {
        state.set_expanded(key, expanded);
    });
}

pub fn toggle(
    key: impl Into<String>,
    default_expanded: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let key = key.into();
    let next = !is_expanded(&key, default_expanded, cx);
    set_expanded(key, next, cx);
    window.refresh();
}

pub fn chevron(expanded: bool) -> Ico {
    if expanded {
        Ico::ChevronDown
    } else if lokalbot_i18n::current().rtl {
        Ico::ChevronLeft
    } else {
        Ico::ChevronRight
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides_work() {
        let mut state = AccordionState::default();
        assert!(state.is_expanded("sec-a", true));
        assert!(!state.is_expanded("sec-b", false));

        state.set_expanded("sec-a".to_string(), false);
        state.set_expanded("sec-b".to_string(), true);
        assert!(!state.is_expanded("sec-a", true));
        assert!(state.is_expanded("sec-b", false));
    }
}
