//! Prints hotkey events for a few example bindings.
//!
//! Usage: `cargo run -p rt-hotkeys --example hotkeys [-- capture]`
//! With `capture`, waits for one key or joystick press and prints its trigger.

use rt_hotkeys::{Action, Binding, Hotkeys, Trigger};
use std::time::Duration;

fn main() -> rt_core::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("capture") {
        for d in rt_hotkeys::list_devices() {
            println!("{:?}: {} ({:?})", d.path, d.name, d.kind);
        }
        println!("Press a key or joystick button within 10 s...");
        match rt_hotkeys::capture_next(Duration::from_secs(10)) {
            Some(t) => println!("captured: {t:?}"),
            None => println!("nothing pressed"),
        }
        return Ok(());
    }

    let bindings = vec![
        Binding {
            action: Action::Center,
            trigger: Trigger::Key {
                key: "KEY_F12".into(),
            },
        },
        Binding {
            action: Action::Toggle,
            trigger: Trigger::Key {
                key: "ctrl+KEY_HOME".into(),
            },
        },
        Binding {
            action: Action::ZeroHold,
            trigger: Trigger::JoyButton {
                device: String::new(),
                button: "BTN_TRIGGER_HAPPY5".into(),
            },
        },
    ];
    let (mut hotkeys, rx) = Hotkeys::start(bindings)?;
    println!("listening for 60 s (Ctrl+C to quit)...");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
            println!("{ev:?}");
        }
    }
    hotkeys.stop();
    Ok(())
}
