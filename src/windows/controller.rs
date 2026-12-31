//! Finds the Edge among the PC's USB devices. Looking never opens or changes one.
use super::{Checked, winusb};
use serde::{Deserialize, Serialize};

/// The driver installer. This link always downloads the newest release, so put
/// it in your app's own installer and beside [`DRIVER_NEEDED`].
pub const DRIVER_URL: &str =
    "https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe";
/// The `verify()` reason when the driver is missing or too old for this app.
pub const DRIVER_NEEDED: &str = "Install the latest Direct Edge driver, then try again.";
/// The `verify()` reason when no Edge is connected over USB.
pub const MISSING: &str = "Edge not found. Connect its USB cable.";
const MULTIPLE: &str = "More than one Edge is connected. Connect just one.";
const OTHER: &str = "This touchscreen isn't an Edge. Connect the Edge's USB cable.";
const TOUCH: &str = r"USB\VID_27C0&PID_0859";
/// The Edge's own Corsair device, for its settings. It is never opened.
const CORSAIR: &str = r"USB\VID_1B1C&PID_1D0D";

/// The touch controller of one Edge.
///
/// Save it when the user keeps a trial. On the next start, connect only if
/// `verify()` returns the same one. A `Share` saved by an older version still
/// loads as the controller it was for.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Controller {
    /// Its Windows device instance ID, such as `USB\VID_27C0&PID_0859\9LQ01720`.
    pub instance: String,
}

/// A connected USB device and the hub it is plugged into.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    pub instance: String,
    pub hub: Option<String>,
}

/// Separates Edges from other touchscreens that use the same USB chip. Inside an
/// Edge, that chip shares a hub with Corsair's own device.
fn sort(touch: Vec<Found>, corsair: &[Found]) -> (Vec<Found>, Vec<Found>) {
    if touch.len() == 1 && !corsair.is_empty() {
        // An Edge is connected, and this is the only touchscreen it could be.
        return (touch, vec![]);
    }
    touch
        .into_iter()
        .partition(|t| t.hub.is_some() && corsair.iter().any(|c| c.hub == t.hub))
}

fn pick((mut edges, others): (Vec<Found>, Vec<Found>)) -> Checked<Controller> {
    match (edges.pop(), edges.is_empty(), others.is_empty()) {
        (Some(Found { instance, .. }), true, _) => Ok(Controller { instance }),
        (Some(_), false, _) => Err(MULTIPLE),
        (None, _, true) => Err(MISSING),
        (None, _, false) => Err(OTHER),
    }
}

fn connected() -> (Vec<Found>, Vec<Found>) {
    sort(winusb::connected(TOUCH), &winusb::connected(CORSAIR))
}

/// Finds the one connected Edge, whether or not its driver is installed.
pub fn find() -> Checked<Controller> {
    pick(connected())
}

/// Whether another connected touchscreen uses the same USB chip as the Edge.
/// Windows would give it the same driver, so the installer refuses to run.
pub fn others() -> bool {
    !connected().1.is_empty()
}

/// Finds the one connected Edge and checks that its driver is ready.
///
/// This takes a few milliseconds and changes nothing. Call it before every
/// connection and compare the result with the controller the user agreed to.
/// Offer [`DRIVER_URL`] when it returns [`DRIVER_NEEDED`].
pub fn verify() -> Checked<Controller> {
    let edge = find()?;
    match winusb::interface(&edge.instance) {
        Some(_) => Ok(edge),
        None => Err(DRIVER_NEEDED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(names: &[(&str, &str)]) -> Vec<Found> {
        let hub = |h: &str| (!h.is_empty()).then(|| h.to_owned());
        names
            .iter()
            .map(|(name, h)| Found {
                instance: name.to_string(),
                hub: hub(h),
            })
            .collect()
    }

    #[test]
    fn only_the_touchscreen_inside_an_edge_is_accepted() {
        type Devices = &'static [(&'static str, &'static str)];
        // Touchscreens, Corsair devices, the result, and others with this chip.
        let cases: [(Devices, Devices, Checked<&str>, usize); 9] = [
            (&[], &[], Err(MISSING), 0),
            (&[], &[("C", "1")], Err(MISSING), 0),
            (&[("A", "1")], &[("C", "1")], Ok("A"), 0),
            (&[("A", "2")], &[("C", "1")], Ok("A"), 0),
            (&[("A", "1")], &[], Err(OTHER), 1),
            (&[("A", "2"), ("B", "1")], &[("C", "1")], Ok("B"), 1),
            (&[("A", "2"), ("B", "3")], &[("C", "1")], Err(OTHER), 2),
            (&[("A", ""), ("B", "")], &[("C", "")], Err(OTHER), 2),
            (
                &[("A", "1"), ("B", "2")],
                &[("C", "1"), ("D", "2")],
                Err(MULTIPLE),
                0,
            ),
        ];
        for (touch, corsair, expected, others) in cases {
            let sorted = sort(found(touch), &found(corsair));
            assert_eq!(sorted.1.len(), others, "{touch:?} {corsair:?}");
            let result = pick(sorted).map(|c| c.instance);
            assert_eq!(result.as_deref().map_err(|e| *e), expected, "{touch:?}");
        }
    }

    #[test]
    fn a_saved_controller_loads_again_and_so_does_an_older_share() {
        let edge = Controller {
            instance: r"USB\VID_27C0&PID_0859\AA".into(),
        };
        let saved = serde_json::to_string(&edge).unwrap();
        assert_eq!(serde_json::from_str::<Controller>(&saved).unwrap(), edge);
        let share = r#"{"owner":"Clutch","instance":"USB\\VID_27C0&PID_0859\\AA","binding":"30f214a0-3f49-4955-abaf-b3b62c0cea82","bus":"1-2"}"#;
        assert_eq!(serde_json::from_str::<Controller>(share).unwrap(), edge);
    }
}
