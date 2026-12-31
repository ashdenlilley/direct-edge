//! What the display says about itself (EDID), and the messages for its settings
//! (DDC/CI). Only Get and Set exist here. The commands that save settings or
//! reset the display are left out on purpose.
use super::Level;

/// The display's address, as its messages and checksums carry it.
const DISPLAY: u8 = 0x6E;
/// This computer's address when it sends.
const HOST: u8 = 0x51;
/// This computer's address in the checksum of a reply.
const REPLY_TO: u8 = 0x50;
pub const REPLY_LEN: usize = 11;

/// Whether an EDID carries the Edge's maker and model.
pub fn is_edge(edid: &[u8]) -> bool {
    edid.starts_with(&[0, 255, 255, 255, 255, 255, 255, 0])
        && edid.get(8..12) == Some(&[0x0E, 0x58, 0x00, 0xED])
}

/// Asks for the level of one control.
pub fn get(code: u8) -> [u8; 4] {
    sealed([0x82, 0x01, code, 0])
}

/// Changes the level of one control.
pub fn set(code: u8, value: u16) -> [u8; 6] {
    let [high, low] = value.to_be_bytes();
    sealed([0x84, 0x03, code, high, low, 0])
}

/// Fills in the last byte, the checksum.
fn sealed<const N: usize>(mut message: [u8; N]) -> [u8; N] {
    message[N - 1] = message.iter().fold(DISPLAY ^ HOST, |sum, byte| sum ^ byte);
    message
}

/// The level in a reply to `get`. `None` if the reply is damaged, is about
/// another control, or says that the display doesn't have this one.
pub fn level(code: u8, reply: &[u8; REPLY_LEN]) -> Option<Level> {
    if reply.iter().fold(REPLY_TO, |sum, byte| sum ^ byte) != 0 {
        return None;
    }
    match *reply {
        [DISPLAY, 0x88, 0x02, 0, about, _, max1, max0, now1, now0, _] if about == code => {
            Some(Level {
                now: u16::from_be_bytes([now1, now0]),
                max: u16::from_be_bytes([max1, max0]),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sent by a real Edge on 31 December 2026.
    const BRIGHTNESS: [u8; REPLY_LEN] = [0x6E, 0x88, 2, 0, 0x10, 0, 0, 0x64, 0, 0x32, 0xF2];
    const RED: [u8; REPLY_LEN] = [0x6E, 0x88, 2, 0, 0x16, 0, 0, 0xFF, 0, 0x97, 0xCA];

    #[test]
    fn requests_match_the_standard() {
        assert_eq!(get(0x10), [0x82, 0x01, 0x10, 0xAC]);
        assert_eq!(set(0x10, 50), [0x84, 0x03, 0x10, 0, 50, 0x9A]);
        assert_eq!(set(0x16, 0x1234)[3..5], [0x12, 0x34]);
    }

    #[test]
    fn replies_from_a_real_edge_are_understood() {
        assert_eq!(level(0x10, &BRIGHTNESS), Some(Level { now: 50, max: 100 }));
        assert_eq!(level(0x16, &RED), Some(Level { now: 151, max: 255 }));
    }

    #[test]
    fn damaged_or_unrelated_replies_are_ignored() {
        assert_eq!(level(0x12, &BRIGHTNESS), None);
        assert_eq!(level(0x10, &[0; REPLY_LEN]), None);
        for at in 0..REPLY_LEN {
            let mut damaged = BRIGHTNESS;
            damaged[at] ^= 1;
            assert_eq!(level(0x10, &damaged), None, "byte {at}");
        }
        // Intact, but the display says it doesn't have this control.
        let mut unsupported = BRIGHTNESS;
        unsupported[3] ^= 1;
        unsupported[REPLY_LEN - 1] ^= 1;
        assert_eq!(level(0x10, &unsupported), None);
    }

    #[test]
    fn only_the_edges_edid_matches() {
        let mut edid = [0; 128];
        edid[1..7].fill(255);
        edid[8..12].copy_from_slice(&[0x0E, 0x58, 0x00, 0xED]);
        assert!(is_edge(&edid));
        assert!(!is_edge(&edid[..11]));
        assert!(!is_edge(&[]));
        for at in [0, 7, 8, 9, 10, 11] {
            let mut other = edid;
            other[at] ^= 1;
            assert!(!is_edge(&other), "byte {at}");
        }
        // Windows spells the same ID as three letters and the model number.
        let maker = u16::from_be_bytes([edid[8], edid[9]]);
        let letters: String = [10, 5, 0]
            .map(|shift| char::from(b'@' + (maker >> shift & 31) as u8))
            .iter()
            .collect();
        let model = u16::from_le_bytes([edid[10], edid[11]]);
        assert!(super::super::is_edge_path(&format!(
            "DISPLAY#{letters}{model:04X}#"
        )));
    }
}
