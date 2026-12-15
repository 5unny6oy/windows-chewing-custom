// Native shortcut candidate. No hooks, replay, or global hotkey changes here.
// Windows' legacy IME hotkey must be disabled separately for this route to receive
// Ctrl+Space. Keep this opt-in until foreground application testing passes.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action { Pass, ConsumeRepeat, Toggle }

pub(super) fn action(enabled: bool, editable: bool, vk: u16, state: &[u8; 256], repeat: bool) -> Action {
    let down = |key: usize| state[key] & 0x80 != 0;
    if !enabled || !editable || vk != 0x20 || !down(0x11)
        || down(0x10) || down(0x12) || down(0x5b) || down(0x5c) {
        return Action::Pass;
    }
    if repeat { Action::ConsumeRepeat } else { Action::Toggle }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_requires_opt_in_editable_context_and_exact_modifiers() {
        let mut keys = [0; 256]; keys[0x11] = 0x80;
        assert_eq!(action(true, true, 0x20, &keys, false), Action::Toggle);
        assert_eq!(action(false, true, 0x20, &keys, false), Action::Pass);
        assert_eq!(action(true, false, 0x20, &keys, false), Action::Pass);
        assert_eq!(action(true, true, 0x41, &keys, false), Action::Pass);
        for modifier in [0x10, 0x12, 0x5b, 0x5c] {
            keys[modifier] = 0x80;
            assert_eq!(action(true, true, 0x20, &keys, false), Action::Pass);
            keys[modifier] = 0;
        }
        keys[0x11] = 0;
        assert_eq!(action(true, true, 0x20, &keys, false), Action::Pass);
    }
    #[test]
    fn held_space_never_toggles_again_and_invalid_context_still_passes() {
        let mut keys = [0; 256]; keys[0x11] = 0x80;
        assert_eq!(action(true, true, 0x20, &keys, true), Action::ConsumeRepeat);
        assert_eq!(action(true, false, 0x20, &keys, true), Action::Pass);
    }
}
