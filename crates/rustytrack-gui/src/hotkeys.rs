//! Editing logic for hotkey bindings.

use rt_hotkeys::{Action, Binding, Trigger};

pub const ACTIONS: [Action; 4] = [
    Action::Center,
    Action::Toggle,
    Action::Freeze,
    Action::ZeroHold,
];

pub fn action_name(a: Action) -> &'static str {
    match a {
        Action::Center => "Center",
        Action::Toggle => "Enable / disable",
        Action::Freeze => "Freeze",
        Action::ZeroHold => "Disable while held",
    }
}

pub fn describe(t: &Trigger) -> String {
    match t {
        Trigger::Key { key } => key.clone(),
        Trigger::JoyButton { device, button } if device.is_empty() => {
            format!("{button} (any joystick)")
        }
        Trigger::JoyButton { device, button } => format!("{button} on {device}"),
    }
}

/// What the next captured input is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Add(Action),
    Replace(usize, Binding),
}

/// Stores a captured input. A replacement is dropped if the binding changed in
/// the meantime, for example because another profile was loaded.
pub fn apply_capture(bindings: &mut Vec<Binding>, target: &Target, trigger: Trigger) {
    match target {
        Target::Add(action) => {
            let new = Binding {
                action: *action,
                trigger,
            };
            if !bindings.contains(&new) {
                bindings.push(new);
            }
        }
        Target::Replace(i, old) => {
            if let Some(b) = bindings.get_mut(*i).filter(|b| *b == old) {
                b.trigger = trigger;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Trigger {
        Trigger::Key { key: k.into() }
    }

    #[test]
    fn add_skips_duplicates_and_replace_checks_the_old_binding() {
        let mut list = Vec::new();
        let add = Target::Add(Action::Center);
        apply_capture(&mut list, &add, key("KEY_HOME"));
        apply_capture(&mut list, &add, key("KEY_HOME"));
        assert_eq!(list.len(), 1);

        let replace = Target::Replace(0, list[0].clone());
        apply_capture(&mut list, &replace, key("KEY_END"));
        assert_eq!(list[0].trigger, key("KEY_END"));
        apply_capture(&mut list, &replace, key("KEY_F1"));
        assert_eq!(list[0].trigger, key("KEY_END"), "stale target ignored");
    }

    #[test]
    fn descriptions() {
        assert_eq!(describe(&key("ctrl+KEY_A")), "ctrl+KEY_A");
        let joy = Trigger::JoyButton {
            device: String::new(),
            button: "BTN_1".into(),
        };
        assert_eq!(describe(&joy), "BTN_1 (any joystick)");
    }
}
