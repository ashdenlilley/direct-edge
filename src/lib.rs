//! Exclusive touch input for the Corsair XENEON EDGE.
//!
//! By default the Edge drives the system cursor, so a tap on the panel can
//! take focus from a game on the main screen. This crate takes the touch
//! controller away from the operating system and gives its raw contacts to one
//! app. It never injects cursor, keyboard or touch input.
//!
//! - `windows` opens the USB controller through the Direct Edge driver.
//! - `macos` seizes the controller's HID interfaces through IOKit.
//!
//! Both let go of the controller when the app drops the connection, exits or
//! lets a trial run out. macOS then uses it as a mouse again. Windows doesn't,
//! until the user uninstalls the driver. Missing heartbeats end a trial, but only
//! pause a session that the user kept.
//!
//! `display` is separate from touch. It reads and changes the Edge's own
//! brightness, contrast and colour levels.
#![deny(unsafe_code)]

#[cfg(any(windows, target_os = "macos"))]
pub mod display;
mod hid;
#[cfg(target_os = "macos")]
pub mod macos;
/// The session is portable and tested on every platform. Only the USB driver and
/// the mouse check need Windows.
pub mod windows;

use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// JavaScript that passes one contact message to `receiver`, a function on the
/// page. The message needs its contact under `payload`.
///
/// A contact that waited in the WebView for more than 250 ms arrives as a
/// cancel, so a stalled page can't act on an old tap.
pub fn contact_script(receiver: &str, message: &Value) -> String {
    let sent = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!(
        "((m)=>{{if(Math.abs(Date.now()-{sent})>250)m.payload.type='cancel';{receiver}?.(m)}})({message})"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contact_script_keeps_the_message_and_expires_it() {
        let message = json!({"type":"native_touch","payload":{"type":"up","id":1}});
        let script = contact_script("window.receive", &message);
        let sent: u128 = script
            .split_once("Date.now()-")
            .and_then(|(_, rest)| rest.split_once(')'))
            .and_then(|(ms, _)| ms.parse().ok())
            .unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert!(now.as_millis() - sent < 60_000);
        assert!(script.contains(">250)m.payload.type='cancel';window.receive?.(m)"));
        assert!(script.ends_with(&format!("({message})")));
    }
}
