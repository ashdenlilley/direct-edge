//! WCH 27c0:0859, interface zero. The public Xeneon Edge descriptor and
//! Windows input capture are in Myseri/xeneon-edge-multitouch-macos/docs
//! (xeneon_ioreg.txt and xeneon_win11_unlock.pcapng). This is deliberately
//! a recogniser for one digitizer layout, not a generic HID interpreter.
//! The USB transport is responsible for checking the device and interface.

const SLOTS: usize = 10;
const MAX_CONTACTS: u8 = 15;
const REPORT_ID: u8 = 0x0d;
const SLOT_BYTES: usize = 5;
const SCAN_OFFSET: usize = 1 + SLOTS * SLOT_BYTES;
const REPORT_BYTES: usize = SCAN_OFFSET + 3;
const UNSUPPORTED: &str = "Unrecognised Xeneon Edge digitizer descriptor";

type Checked<T> = Result<T, &'static str>;
type Fingers = Vec<(u32, f64, f64)>;

struct Descriptor<'a>(&'a [u8]);

impl Descriptor<'_> {
    fn expect(&mut self, items: &[u8]) -> Checked<()> {
        self.0 = self.0.strip_prefix(items).ok_or(UNSUPPORTED)?;
        Ok(())
    }

    fn maximum(&mut self, tag: u8) -> Checked<u16> {
        self.expect(&[tag])?;
        let bytes = self.0.split_off(..2).ok_or(UNSUPPORTED)?;
        let value = u16::from_le_bytes([bytes[0], bytes[1]]);
        if value == 0 {
            return Err(UNSUPPORTED);
        }
        Ok(value)
    }

    fn finger(&mut self) -> Checked<[u16; 4]> {
        // Finger logical collection. One tip bit, three constant bits and
        // four contact ID bits, each an absolute field on the digitizer page.
        self.expect(&[0x09, 0x22, 0xa1, 2, 0x09, 0x42, 0x15, 0, 0x25, 1])?;
        self.expect(&[0x75, 1, 0x95, 1, 0x81, 2, 0x95, 3, 0x81, 1])?;
        self.expect(&[0x09, 0x51, 0x75, 4, 0x25, 15, 0x95, 1, 0x81, 2])?;

        // Generic Desktop X and Y reuse the zero logical minimum. Each
        // absolute axis has its own logical and physical maximum. Only the
        // logical range maps to pixels, regardless of the EDID resolution.
        self.expect(&[0x05, 1])?;
        let x = self.maximum(0x26)?;
        self.expect(&[0x75, 16, 0x55, 0x0e, 0x65, 0x11, 0x09, 0x30, 0x35, 0])?;
        let width = self.maximum(0x46)?;
        self.expect(&[0x81, 2])?;
        let y = self.maximum(0x26)?;
        let height = self.maximum(0x46)?;
        self.expect(&[0x09, 0x31, 0x81, 2, 0x05, 0x0d, 0xc0])?;
        Ok([x, y, width, height])
    }
}

struct Scan {
    time: u16,
    remaining: u8,
    seen: u16,
    down: u16,
    fingers: Fingers,
}

pub(crate) struct Digitizer {
    x: u16,
    y: u16,
    held: u16,
    partial: Option<Scan>,
}

impl Digitizer {
    pub(crate) fn parse(report_descriptor: &[u8]) -> Checked<Self> {
        let mut d = Descriptor(report_descriptor);
        // Digitizer / Touch Screen application and the 0x0d input report.
        d.expect(&[0x05, 0x0d, 0x09, 4, 0xa1, 1, 0x85, REPORT_ID, 0x05, 0x0d])?;
        let axes = d.finger()?;
        for _ in 1..SLOTS {
            if d.finger()? != axes {
                return Err(UNSUPPORTED);
            }
        }
        // Scan Time, Contact Count, then Maximum Contact Count feature 0x0a.
        d.expect(&[
            0x27, 0xff, 0xff, 0, 0, 0x75, 16, 0x95, 1, 0x09, 0x56, 0x81, 2,
        ])?;
        d.expect(&[0x09, 0x54, 0x15, 0, 0x25, 127, 0x95, 1, 0x75, 8, 0x81, 2])?;
        d.expect(&[
            0x85,
            10,
            0x09,
            0x55,
            0x95,
            1,
            0x25,
            MAX_CONTACTS,
            0xb1,
            2,
            0xc0,
        ])?;
        // Device Configuration feature 0x21, mode and identifier bytes.
        d.expect(&[
            0x05, 0x0d, 0x09, 0x0e, 0xa1, 1, 0x85, 0x21, 0x09, 0x22, 0xa1, 0,
        ])?;
        d.expect(&[
            0x09, 0x52, 0x09, 0x53, 0x15, 0, 0x25, 10, 0x75, 8, 0x95, 2, 0xb1, 2, 0xc0, 0xc0,
        ])?;
        if !d.0.is_empty() {
            return Err(UNSUPPORTED);
        }
        Ok(Self {
            x: axes[0],
            y: axes[1],
            held: 0,
            partial: None,
        })
    }

    // A complete frame contains held AND lifted contacts. An invalid frame
    // must cancel the gesture in the caller, never become an empty snapshot.
    // See Microsoft's "Packet Reporting Modes" for Windows touchscreens.
    pub(crate) fn report(&mut self, bytes: &[u8]) -> Checked<Option<Fingers>> {
        let previous = std::mem::take(&mut self.held);
        let partial = self.partial.take();
        if bytes.len() != REPORT_BYTES || bytes[0] != REPORT_ID {
            return Err("Unexpected digitizer report ID or length");
        }
        // The captured hardware repeats 0x0101 across separate scans. Only
        // compare scan time inside a split frame, never use it as a sequence.
        let time = u16::from_le_bytes([bytes[SCAN_OFFSET], bytes[SCAN_OFFSET + 1]]);
        let count = bytes[SCAN_OFFSET + 2];
        let mut scan = match (partial, count) {
            (None, 1..=MAX_CONTACTS) => Scan {
                time,
                remaining: count,
                seen: 0,
                down: 0,
                fingers: Vec::with_capacity(count.into()),
            },
            (Some(scan), 0) if scan.time == time => scan,
            _ => return Err("Invalid contact count or interrupted digitizer scan"),
        };
        for slot in bytes[1..SCAN_OFFSET]
            .as_chunks::<SLOT_BYTES>()
            .0
            .iter()
            .take(scan.remaining.into())
        {
            let id = slot[0] >> 4;
            let bit = 1u16 << id;
            let x = u16::from_le_bytes([slot[1], slot[2]]);
            let y = u16::from_le_bytes([slot[3], slot[4]]);
            if slot[0] & 0x0e != 0 || scan.seen & bit != 0 || x > self.x || y > self.y {
                return Err("Invalid digitizer contact");
            }
            scan.seen |= bit;
            scan.remaining -= 1;
            if slot[0] & 1 != 0 {
                scan.down |= bit;
                scan.fingers.push((
                    u32::from(id),
                    f64::from(x) / f64::from(self.x),
                    f64::from(y) / f64::from(self.y),
                ));
            }
        }
        if scan.remaining != 0 {
            self.held = previous;
            self.partial = Some(scan);
            return Ok(None);
        }
        if previous & !scan.seen != 0 {
            return Err("Digitizer contact disappeared without a lift");
        }
        self.held = scan.down;
        Ok(Some(scan.fingers))
    }
}

#[cfg(test)]
// Compact fixture of the public bcdDevice 0150 report descriptor. All
// ten Finger collections have the same two axes and field widths.
pub(crate) fn fixture_descriptor() -> Vec<u8> {
    let finger = "09 22 a1 02 09 42 15 00 25 01 75 01 95 01 81 02 95 03 81 01
                      09 51 75 04 25 0f 95 01 81 02 05 01 26 ff 3f 75 10 55 0e 65 11
                      09 30 35 00 46 79 08 81 02 26 7f 25 46 8a 03 09 31 81 02 05 0d c0 ";
    format!(
        "05 0d 09 04 a1 01 85 0d 05 0d {}27 ff ff 00 00 75 10 95 01 09 56 81 02
             09 54 15 00 25 7f 95 01 75 08 81 02 85 0a 09 55 95 01 25 0f b1 02 c0
             05 0d 09 0e a1 01 85 21 09 22 a1 00 09 52 09 53 15 00 25 0a 75 08 95 02 b1 02 c0 c0",
        finger.repeat(10)
    )
    .split_whitespace()
    .map(|byte| u8::from_str_radix(byte, 16).unwrap())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(count: u8, first: u8) -> [u8; 54] {
        let mut bytes = [0; 54];
        bytes[0] = 0x0d;
        bytes[51..].copy_from_slice(&[1, 1, count]);
        for i in 0..10 {
            bytes[1 + i * 5] = (first + i as u8) << 4 | 1;
        }
        bytes
    }

    #[test]
    fn checks_every_field_before_accepting_input() {
        let d = fixture_descriptor();
        assert_eq!(d.len(), 704);
        for n in 0..d.len() {
            assert!(Digitizer::parse(&d[..n]).is_err());
        }
        for offset in [3, 7, 15, 31, 43, 52, 67, 650, 654, 672, 683, 689, 699] {
            let mut wrong = d.clone();
            wrong[offset] ^= 1;
            assert!(Digitizer::parse(&wrong).is_err(), "byte {offset}");
        }
        let mut extra = d;
        extra.push(0);
        assert!(Digitizer::parse(&extra).is_err());
    }

    #[test]
    fn parallel_frames_use_tip_id_and_logical_extents_even_with_constant_scan_time() {
        let mut d = Digitizer::parse(&fixture_descriptor()).unwrap();
        let mut report = input(2, 0);
        report[1..11].copy_from_slice(&[0x21, 0xff, 0x3f, 0, 0, 0x11, 0, 0, 0x7f, 0x25]);
        assert_eq!(
            d.report(&report),
            Ok(Some(vec![(2, 1.0, 0.0), (1, 0.0, 1.0)]))
        );
        report[1] = 0x20;
        report[7..11].copy_from_slice(&[0x0c, 0x38, 0xab, 0x12]);
        assert_eq!(
            d.report(&report),
            Ok(Some(vec![(1, 14348.0 / 16383.0, 4779.0 / 9599.0)]))
        );
        report[6] = 0x10;
        assert_eq!(d.report(&report), Ok(Some(vec![])));
    }

    #[test]
    fn hybrid_frames_commit_together_and_reject_broken_continuations() {
        let mut d = Digitizer::parse(&fixture_descriptor()).unwrap();
        assert_eq!(d.report(&input(15, 0)), Ok(None));
        let all = d.report(&input(0, 10)).unwrap().unwrap();
        assert_eq!(all.len(), 15);
        assert_eq!(all[14], (14, 0.0, 0.0));
        assert_eq!(d.report(&input(11, 0)), Ok(None));
        assert!(
            d.report(&input(0, 9)).is_err(),
            "Repeated ID across packets"
        );
        assert!(d.report(&input(0, 10)).is_err(), "Orphaned continuation");
        assert_eq!(d.report(&input(11, 0)), Ok(None));
        let mut late = input(0, 10);
        late[51] = 2;
        assert!(d.report(&late).is_err());
        assert_eq!(d.report(&input(11, 0)), Ok(None));
        assert!(d.report(&input(1, 0)).is_err(), "Missing second packet");
    }

    #[test]
    fn malformed_reports_cannot_release_a_button() {
        let mut d = Digitizer::parse(&fixture_descriptor()).unwrap();
        let report = input(1, 1);
        for n in 0..report.len() {
            assert!(d.report(&report[..n]).is_err());
        }
        assert!(d.report(&input(16, 0)).is_err());
        for (index, value) in [(0, 7), (1, 3), (3, 0x40), (5, 0x26), (6, 0x11)] {
            let mut wrong = input(2, 1);
            wrong[index] = value;
            assert!(d.report(&wrong).is_err());
        }
        assert_eq!(d.report(&report), Ok(Some(vec![(1, 0.0, 0.0)])));
        assert!(d.report(&input(1, 2)).is_err());
    }
}
