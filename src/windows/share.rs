use serde::{Deserialize, Serialize};

/// One verified USB share of the Edge.
///
/// Save it with the user's consent and compare it with a fresh `verify()`
/// before reconnecting. Clutch already stores these field names, so renaming
/// one would discard saved consent.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    /// The setup that created the share: `DirectEdge`, `Clutch` or `Odyssey`.
    pub owner: String,
    /// The usbipd bus ID, such as `2-4`.
    pub bus: String,
    /// The controller's Windows device instance ID.
    pub instance: String,
    /// The share's persistent GUID.
    pub binding: String,
}

impl Share {
    /// Reads the JSON that `Verify-Edge.ps1` prints for a verified share.
    pub fn parse(input: &[u8]) -> Option<Self> {
        let value: Self = serde_json::from_slice(input).ok()?;
        let (a, b) = value.bus.split_once('-')?;
        for part in [a, b] {
            let n = part.parse::<u16>().ok()?;
            if n == 0 || n.to_string() != part {
                return None;
            }
        }
        let instance = value.instance.to_ascii_uppercase();
        let device = instance.strip_prefix(r"USB\VID_27C0&PID_0859\")?;
        if device.is_empty()
            || device.len() > 256
            || device.contains(['|', '\\', '\r', '\n'])
            || !matches!(value.owner.as_str(), "DirectEdge" | "Clutch" | "Odyssey")
            || value.binding == "00000000-0000-0000-0000-000000000000"
            || value.binding.len() != 36
            || !value.binding.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return None;
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"owner":"DirectEdge","instance":"USB\\VID_27C0&PID_0859\\AA","binding":"30f214a0-3f49-4955-abaf-b3b62c0cea82","bus":"1-2"}"#;

    #[test]
    fn accepts_new_and_existing_owners_and_survives_a_save() {
        for owner in ["DirectEdge", "Clutch", "Odyssey"] {
            let share = Share::parse(JSON.replace("DirectEdge", owner).as_bytes()).unwrap();
            assert_eq!(share.owner, owner);
            let saved = serde_json::to_string(&share).unwrap();
            assert_eq!(serde_json::from_str::<Share>(&saved).unwrap(), share);
        }
    }

    #[test]
    fn rejects_other_owners_devices_and_malformed_identities() {
        for (from, to) in [
            ("DirectEdge", "Other"),
            ("1-2", "1-0"),
            ("1-2", "2--2"),
            ("1-2", "100000-1"),
            ("1-2", "1-2 "),
            ("0859", "0858"),
            (r"\\AA", r"\\"),
            (r"\\AA", r"\\A|A"),
            ("30f214a0-3f49", "30f214a03f49-"),
            (
                "30f214a0-3f49-4955-abaf-b3b62c0cea82",
                "00000000-0000-0000-0000-000000000000",
            ),
            (r#""bus""#, r#""extra":1,"bus""#),
        ] {
            let bad = JSON.replace(from, to);
            assert_ne!(bad, JSON);
            assert!(Share::parse(bad.as_bytes()).is_none(), "{bad}");
        }
    }

    #[test]
    fn verification_only_reads_and_matches_the_setup_checks() {
        let verify = include_str!("../../windows/Verify-Edge.ps1");
        let setup = include_str!("../../windows/Edge-Direct.ps1");
        let filters = setup
            .split_once("function ConvertTo-EdgeRanges ")
            .unwrap()
            .1
            .split_once("function Assert-EdgeBlock ")
            .unwrap()
            .0;
        assert!(verify.contains(filters));
        for change in [
            " bind ",
            " unbind ",
            "New-NetFirewall",
            "Set-NetFirewall",
            "Remove-NetFirewall",
            "RunAs",
        ] {
            assert!(!verify.contains(change), "{change}");
        }
        // Windows PowerShell 5.1 reads both files in the system code page.
        assert!(verify.is_ascii() && setup.is_ascii());
    }
}
