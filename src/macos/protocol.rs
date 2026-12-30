//! Hardware evidence for WCH 27c0:0859, firmware 0150:
//! <https://github.com/Myseri/xeneon-edge-multitouch-macos/tree/main/docs>
//! xeneon_ioreg.txt identifies the usage pairs and device location. The
//! interface 2 report descriptor is in xeneon_win11_unlock.pcapng.
//! <https://github.com/MorganZ/xeneon-edge-touch-macos/blob/main/Driver.swift>
//! independently describes the same 7-byte Mac single-contact layout.
use super::{Points, Result};
use crate::hid::Digitizer;

pub const VID: u32 = 0x27c0;
pub const PID: u32 = 0x0859;
pub const MISSING: &str = "USB touch missing. Connect a data cable to this Mac.";
pub const INCOMPLETE: &str = "USB touch incomplete. Reconnect the Edge directly to this Mac.";
pub const MULTIPLE: &str = "Multiple USB touch controllers. Connect just one Edge.";
pub const IDENTITY: &str = "Unsupported Edge USB interface or report layout.";
pub(super) const INVALID: &str = "Unexpected Edge report. Touch returned to macOS.";
pub(super) const AMBIGUOUS: &str =
    "Multiple touch sources or contacts. Lift all fingers and test again.";
// Absolute axes, 0…16383 and 0…9599. Three button bits and a relative wheel.
// Refuse a different layout, especially a relative or inverted mouse.
const MOUSE_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x07, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01,
    0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, 0x75, 0x01, 0x95, 0x05,
    0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x75, 0x10, 0x95, 0x01, 0x55, 0x0e, 0x65, 0x11, 0x35, 0x00,
    0x46, 0x79, 0x08, 0x26, 0xff, 0x3f, 0x81, 0x02, 0x09, 0x31, 0x46, 0x8a, 0x03, 0x26, 0x7f, 0x25,
    0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
];

pub struct Interface {
    pub vid: u32,
    pub pid: u32,
    pub location: u32,
    pub usb: bool,
    pub usage: (u32, u32),
    pub descriptor: Vec<u8>,
}

pub struct Pair {
    pub mouse: usize,
    pub touch: usize,
    pub decoder: Decoder,
}

pub fn identify(devices: &[Interface]) -> Result<Pair> {
    let Some(first) = devices.first() else {
        return Err(MISSING);
    };
    let (mut mouse, mut touch, mut vendor) = (None, None, false);
    for (index, d) in devices.iter().enumerate() {
        if !d.usb || d.location == 0 || d.vid != VID || d.pid != PID {
            return Err(IDENTITY);
        }
        if d.location != first.location {
            return Err(MULTIPLE);
        }
        match d.usage {
            (1, 2) if mouse.is_none() && d.descriptor == MOUSE_DESCRIPTOR => mouse = Some(index),
            (13, 4) if touch.is_none() => touch = Some(index),
            (0xff0a, 255) if !vendor => vendor = true, // vendor channel stays closed
            _ => return Err(IDENTITY),
        }
    }
    let touch = touch.ok_or(INCOMPLETE)?;
    let digitizer = Digitizer::parse(&devices[touch].descriptor).map_err(|_| IDENTITY)?;
    Ok(Pair {
        mouse: mouse.ok_or(INCOMPLETE)?,
        touch,
        decoder: Decoder {
            digitizer,
            source: None,
            held: None,
        },
    })
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Source {
    Mouse,
    Touch,
}

pub struct Decoder {
    digitizer: Digitizer,
    source: Option<Source>,
    held: Option<u32>,
}

impl Decoder {
    pub fn decode(
        &mut self,
        source: Source,
        report_id: u32,
        bytes: &[u8],
    ) -> Result<Option<Points>> {
        if bytes.first().copied().map(u32::from) != Some(report_id) {
            return Err(INVALID);
        }
        let points = match source {
            Source::Mouse => {
                let [7, buttons @ (0 | 1), xl, xh, yl, yh, 0] = bytes else {
                    return Err(INVALID);
                };
                let x = u16::from_le_bytes([*xl, *xh]);
                let y = u16::from_le_bytes([*yl, *yh]);
                if x > 16383 || y > 9599 {
                    return Err(INVALID);
                }
                if *buttons == 1 {
                    vec![(0, x as f64 / 16383., y as f64 / 9599.)]
                } else {
                    vec![]
                }
            }
            Source::Touch => {
                // Only the single-contact mode is promised on Mac. A multi-
                // contact scan cannot silently become a tap or synthetic lift.
                if bytes.get(53).copied() != Some(1) {
                    return Err(AMBIGUOUS);
                }
                self.digitizer
                    .report(bytes)
                    .map_err(|_| INVALID)?
                    .ok_or(INVALID)?
            }
        };
        if self.source.is_some_and(|s| s != source) {
            // Some firmware sends idle mouse reports beside digitizer input.
            // They can't end a contact on the other interface.
            if points.is_empty() {
                return Ok(None);
            }
            // Choose again from the next contact. A kept session survives this
            // error, so an Edge that changed mode must not stay rejected.
            self.source = None;
            return Err(AMBIGUOUS);
        }
        if let Some(&(id, _, _)) = points.first() {
            if self.held.is_some_and(|old| old != id) {
                return Err(AMBIGUOUS);
            }
            self.source = Some(source);
            self.held = Some(id);
        } else if self.held.take().is_none() {
            return Ok(None);
        }
        Ok(Some(points))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hardware() -> Vec<Interface> {
        [(1, 2), (13, 4), (0xff0a, 255)]
            .into_iter()
            .map(|usage| Interface {
                vid: VID,
                pid: PID,
                location: 0x2140000,
                usb: true,
                usage,
                descriptor: match usage {
                    (1, 2) => MOUSE_DESCRIPTOR.to_vec(),
                    (13, 4) => crate::hid::fixture_descriptor(),
                    _ => vec![],
                },
            })
            .collect()
    }

    #[test]
    fn distinguish_missing_partial_unsupported_and_ambiguous_usb() {
        assert_eq!(identify(&[]).err(), Some(MISSING));
        let mut d = hardware();
        assert_eq!(identify(&d[..1]).err(), Some(INCOMPLETE));
        assert_eq!(identify(&d[1..]).err(), Some(INCOMPLETE));
        d[0].location += 1;
        assert_eq!(identify(&d).err(), Some(MULTIPLE));
        d[0].location -= 1;
        d[0].descriptor[55] ^= 1;
        assert_eq!(identify(&d).err(), Some(IDENTITY));
    }

    #[test]
    fn no_guessing_between_devices_or_descriptors() {
        assert!(identify(&hardware()).is_ok());
        let mut d = hardware();
        d[1].location += 1;
        assert!(identify(&d).is_err());
        let mut d = hardware();
        d[0].descriptor[55] = 6;
        assert!(identify(&d).is_err());
        let mut d = hardware();
        d[0].vid = 0x05ac;
        assert!(identify(&d).is_err());
        let mut d = hardware();
        d[1].usb = false;
        assert!(identify(&d).is_err());
        let mut d = hardware();
        d.push(hardware().remove(0));
        assert!(identify(&d).is_err());
        assert!(identify(&hardware()[1..]).is_err());
    }

    #[test]
    fn absolute_mouse_fallback_has_explicit_down_and_lift() {
        let mut d = identify(&hardware()).unwrap().decoder;
        let up = [7, 0, 0, 0, 0, 0, 0];
        assert_eq!(d.decode(Source::Mouse, 7, &up), Ok(None));
        assert_eq!(
            d.decode(Source::Mouse, 7, &[7, 1, 0xff, 0x3f, 0x7f, 0x25, 0]),
            Ok(Some(vec![(0, 1., 1.)]))
        );
        assert_eq!(d.decode(Source::Mouse, 7, &up), Ok(Some(vec![])));
        assert_eq!(d.decode(Source::Mouse, 7, &up), Ok(None));
        for bad in [
            [7, 3, 0, 0, 0, 0, 0],
            [7, 0, 0, 64, 0, 0, 0],
            [7, 0, 0, 0, 0, 38, 0],
            [7, 0, 0, 0, 0, 0, 1],
        ] {
            assert!(d.decode(Source::Mouse, 7, &bad).is_err());
        }
        assert!(d.decode(Source::Mouse, 7, &up[..6]).is_err());
        assert!(d.decode(Source::Mouse, 13, &up).is_err());
    }

    #[test]
    fn digitizer_lifts_and_mixed_streams_fail_closed() {
        let mut d = identify(&hardware()).unwrap().decoder;
        let mut bytes = [0; 54];
        bytes[..6].copy_from_slice(&[13, 0x31, 0xff, 0x3f, 0, 0]);
        bytes[53] = 1;
        assert_eq!(
            d.decode(Source::Touch, 13, &bytes),
            Ok(Some(vec![(3, 1., 0.)]))
        );
        assert_eq!(d.decode(Source::Mouse, 7, &[7, 0, 0, 0, 0, 0, 0]), Ok(None));
        bytes[1] = 0x30;
        assert_eq!(d.decode(Source::Touch, 13, &bytes), Ok(Some(vec![])));
        assert!(d.decode(Source::Mouse, 7, &[7, 1, 0, 0, 0, 0, 0]).is_err());
        bytes[53] = 2;
        assert!(d.decode(Source::Touch, 13, &bytes).is_err());
    }

    #[test]
    fn a_mode_change_is_rejected_once_then_followed() {
        let mut d = identify(&hardware()).unwrap().decoder;
        let mut touch = [0; 54];
        touch[..6].copy_from_slice(&[13, 0x31, 0xff, 0x3f, 0, 0]);
        touch[53] = 1;
        assert!(d.decode(Source::Touch, 13, &touch).is_ok());
        touch[1] = 0x30;
        assert_eq!(d.decode(Source::Touch, 13, &touch), Ok(Some(vec![])));
        let down = [7, 1, 0, 0, 0, 0, 0];
        assert_eq!(d.decode(Source::Mouse, 7, &down), Err(AMBIGUOUS));
        assert_eq!(
            d.decode(Source::Mouse, 7, &down),
            Ok(Some(vec![(0, 0., 0.)]))
        );
        assert_eq!(
            d.decode(Source::Mouse, 7, &[7, 0, 0, 0, 0, 0, 0]),
            Ok(Some(vec![]))
        );
    }
}
