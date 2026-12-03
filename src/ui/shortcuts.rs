use crate::config::{KeyChord, ShortcutAction};
use egui::{Context, Key, KeyboardShortcut, Modifiers};
use std::collections::HashMap;

/// Parse a user/config key name into `egui::Key` case-insensitively with ergonomic aliases.
pub fn parse_egui_key(raw: &str) -> Option<Key> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "," | "comma" => Some(Key::Comma),
        "." | "period" => Some(Key::Period),
        "+" | "plus" => Some(Key::Plus),
        "=" | "equals" => Some(Key::Equals),
        "-" | "minus" => Some(Key::Minus),
        "/" | "slash" => Some(Key::Slash),
        "\\" | "backslash" => Some(Key::Backslash),
        ";" | "semicolon" => Some(Key::Semicolon),
        "[" | "openbracket" => Some(Key::OpenBracket),
        "]" | "closebracket" => Some(Key::CloseBracket),
        "`" | "backtick" => Some(Key::Backtick),
        "tab" => Some(Key::Tab),
        "enter" | "return" => Some(Key::Enter),
        "space" => Some(Key::Space),
        "escape" | "esc" => Some(Key::Escape),
        "backspace" => Some(Key::Backspace),
        "delete" | "del" => Some(Key::Delete),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        "arrowup" | "up" => Some(Key::ArrowUp),
        "arrowdown" | "down" => Some(Key::ArrowDown),
        "arrowleft" | "left" => Some(Key::ArrowLeft),
        "arrowright" | "right" => Some(Key::ArrowRight),
        "0" | "num0" => Some(Key::Num0),
        "1" | "num1" => Some(Key::Num1),
        "2" | "num2" => Some(Key::Num2),
        "3" | "num3" => Some(Key::Num3),
        "4" | "num4" => Some(Key::Num4),
        "5" | "num5" => Some(Key::Num5),
        "6" | "num6" => Some(Key::Num6),
        "7" | "num7" => Some(Key::Num7),
        "8" | "num8" => Some(Key::Num8),
        "9" | "num9" => Some(Key::Num9),
        "a" => Some(Key::A),
        "b" => Some(Key::B),
        "c" => Some(Key::C),
        "d" => Some(Key::D),
        "e" => Some(Key::E),
        "f" => Some(Key::F),
        "g" => Some(Key::G),
        "h" => Some(Key::H),
        "i" => Some(Key::I),
        "j" => Some(Key::J),
        "k" => Some(Key::K),
        "l" => Some(Key::L),
        "m" => Some(Key::M),
        "n" => Some(Key::N),
        "o" => Some(Key::O),
        "p" => Some(Key::P),
        "q" => Some(Key::Q),
        "r" => Some(Key::R),
        "s" => Some(Key::S),
        "t" => Some(Key::T),
        "u" => Some(Key::U),
        "v" => Some(Key::V),
        "w" => Some(Key::W),
        "x" => Some(Key::X),
        "y" => Some(Key::Y),
        "z" => Some(Key::Z),
        "f1" => Some(Key::F1),
        "f2" => Some(Key::F2),
        "f3" => Some(Key::F3),
        "f4" => Some(Key::F4),
        "f5" => Some(Key::F5),
        "f6" => Some(Key::F6),
        "f7" => Some(Key::F7),
        "f8" => Some(Key::F8),
        "f9" => Some(Key::F9),
        "f10" => Some(Key::F10),
        "f11" => Some(Key::F11),
        "f12" => Some(Key::F12),
        _ => Key::from_name(trimmed),
    }
}

/// Convert a captured `egui::Key` back into its canonical config string name.
pub fn egui_key_to_config_name(key: Key) -> String {
    match key {
        Key::Comma => "Comma".into(),
        Key::Plus => "Plus".into(),
        Key::Minus => "Minus".into(),
        Key::Equals => "Equals".into(),
        Key::Num0 => "0".into(),
        Key::Num1 => "1".into(),
        Key::Num2 => "2".into(),
        Key::Num3 => "3".into(),
        Key::Num4 => "4".into(),
        Key::Num5 => "5".into(),
        Key::Num6 => "6".into(),
        Key::Num7 => "7".into(),
        Key::Num8 => "8".into(),
        Key::Num9 => "9".into(),
        other => other.name().to_string(),
    }
}

fn modifiers_for_chord(chord: &KeyChord) -> Modifiers {
    Modifiers {
        alt: chord.alt,
        ctrl: chord.ctrl,
        shift: chord.shift,
        mac_cmd: false,
        command: chord.ctrl,
    }
}

/// Consume `chord` from `ctx` input if pressed, handling US keyboard `Ctrl++` (where `Shift` is held
/// alongside `Plus`/`Equals`) and consuming `Ctrl+Tab` before egui widget focus navigation sees it.
pub fn consume_key_chord(ctx: &Context, chord: &KeyChord) -> bool {
    let Some(key) = parse_egui_key(&chord.key) else {
        return false;
    };
    let mods = modifiers_for_chord(chord);
    let primary = KeyboardShortcut::new(mods, key);
    if ctx.input_mut(|i| i.consume_shortcut(&primary)) {
        return true;
    }
    // On US keyboards, pressing Ctrl++ often sends Shift+Plus or Equals without Shift.
    if key == Key::Plus && chord.ctrl && !chord.alt {
        let with_shift = KeyboardShortcut::new(
            Modifiers {
                shift: true,
                ..mods
            },
            Key::Plus,
        );
        let as_equals = KeyboardShortcut::new(mods, Key::Equals);
        let as_equals_shift = KeyboardShortcut::new(
            Modifiers {
                shift: true,
                ..mods
            },
            Key::Equals,
        );
        return ctx.input_mut(|i| {
            i.consume_shortcut(&with_shift)
                || i.consume_shortcut(&as_equals)
                || i.consume_shortcut(&as_equals_shift)
        });
    }
    false
}

/// Poll all configured `ShortcutAction` bindings for the current frame and return the first triggered action.
pub fn poll_shortcut_action(
    ctx: &Context,
    bindings: &HashMap<ShortcutAction, KeyChord>,
    text_focused: bool,
    has_repo: bool,
    is_running: bool,
    modal_open: bool,
    palette_open: bool,
) -> Option<ShortcutAction> {
    poll_shortcut_action_for_tab(
        ctx,
        bindings,
        text_focused,
        has_repo,
        is_running,
        modal_open,
        palette_open,
        crate::ui::WorkspaceTab::ForeachOutput,
    )
}

/// Poll all configured `ShortcutAction` bindings scoped to the currently active workspace tab.
/// Suppresses `ShortcutAction::RunForeach` when `active_tab != WorkspaceTab::ForeachOutput` so
/// global `Ctrl+Enter` does not hijack Commit (`ChangesDiff`) or Pointer Sync (`PointerSync`).
#[allow(clippy::too_many_arguments)]
pub fn poll_shortcut_action_for_tab(
    ctx: &Context,
    bindings: &HashMap<ShortcutAction, KeyChord>,
    text_focused: bool,
    has_repo: bool,
    is_running: bool,
    modal_open: bool,
    palette_open: bool,
    active_tab: crate::ui::WorkspaceTab,
) -> Option<ShortcutAction> {
    if modal_open {
        return None;
    }

    // CommandPalette toggle works even when palette is open.
    if let Some(chord) = bindings.get(&ShortcutAction::CommandPalette)
        && consume_key_chord(ctx, chord)
    {
        return Some(ShortcutAction::CommandPalette);
    }

    if palette_open {
        return None;
    }

    for action in ShortcutAction::ALL {
        if action == ShortcutAction::CommandPalette {
            continue;
        }
        let Some(chord) = bindings.get(&action) else {
            continue;
        };

        // Block bare (non-modifier) shortcuts while typing in text inputs.
        if text_focused && !chord.ctrl && !chord.alt {
            continue;
        }

        // Repo-dependent shortcuts only fire when a repository is open.
        let needs_repo = matches!(
            action,
            ShortcutAction::Refresh
                | ShortcutAction::RunForeach
                | ShortcutAction::TabOutput
                | ShortcutAction::TabChanges
                | ShortcutAction::TabHistory
                | ShortcutAction::TabSync
                | ShortcutAction::TabHealth
                | ShortcutAction::TabDetails
                | ShortcutAction::TabBranches
                | ShortcutAction::TabSearch
        );
        if needs_repo && !has_repo {
            continue;
        }
        if action == ShortcutAction::RunForeach
            && (is_running || text_focused || active_tab != crate::ui::WorkspaceTab::ForeachOutput)
        {
            continue;
        }

        if consume_key_chord(ctx, chord) {
            return Some(action);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_keybindings;
    use egui::{Event, RawInput};

    fn run_frame_with_key(key: Key, mods: Modifiers) -> Option<ShortcutAction> {
        let ctx = Context::default();
        let bindings = default_keybindings();
        let mut fired = None;
        let input = RawInput {
            events: vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            fired = poll_shortcut_action(ui.ctx(), &bindings, false, true, false, false, false);
        });
        out.textures_delta.clear();
        fired
    }

    #[test]
    fn test_parse_egui_key_case_insensitive_and_aliases() {
        assert_eq!(parse_egui_key("comma"), Some(Key::Comma));
        assert_eq!(parse_egui_key(","), Some(Key::Comma));
        assert_eq!(parse_egui_key("plus"), Some(Key::Plus));
        assert_eq!(parse_egui_key("+"), Some(Key::Plus));
        assert_eq!(parse_egui_key("tab"), Some(Key::Tab));
        assert_eq!(parse_egui_key("k"), Some(Key::K));
        assert_eq!(parse_egui_key("0"), Some(Key::Num0));
    }

    #[test]
    fn test_poll_shortcut_ctrl_plus_shift_and_ctrl_tab() {
        let ctrl_shift = Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            run_frame_with_key(Key::Equals, ctrl_shift),
            Some(ShortcutAction::ZoomIn)
        );

        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert_eq!(
            run_frame_with_key(Key::Tab, ctrl),
            Some(ShortcutAction::NextTab)
        );
        assert_eq!(
            run_frame_with_key(Key::T, ctrl),
            Some(ShortcutAction::NewTab)
        );
        assert_eq!(
            run_frame_with_key(Key::W, ctrl),
            Some(ShortcutAction::CloseTab)
        );
    }

    #[test]
    fn test_run_foreach_suppressed_on_changes_diff_and_pointer_sync_tabs() {
        use crate::ui::WorkspaceTab;

        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };

        let run_for_tab = |tab: WorkspaceTab| -> (Option<ShortcutAction>, bool) {
            let ctx = Context::default();
            let bindings = default_keybindings();
            let mut fired = None;
            let mut still_available = false;
            let input = RawInput {
                events: vec![Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: ctrl,
                }],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                fired = poll_shortcut_action_for_tab(
                    ui.ctx(),
                    &bindings,
                    false,
                    true,
                    false,
                    false,
                    false,
                    tab,
                );
                still_available = ui
                    .ctx()
                    .input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
            });
            out.textures_delta.clear();
            (fired, still_available)
        };

        assert_eq!(
            run_for_tab(WorkspaceTab::ForeachOutput),
            (Some(ShortcutAction::RunForeach), false)
        );
        assert_eq!(run_for_tab(WorkspaceTab::ChangesDiff), (None, true));
        assert_eq!(run_for_tab(WorkspaceTab::PointerSync), (None, true));
    }
}
