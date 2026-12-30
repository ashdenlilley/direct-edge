//! Runs `Verify-Edge.ps1`, which only reads. Setup is a separate script that
//! the user runs. Nothing from the app reaches a path, the script or an
//! argument.
use super::{Share, utf16};
use std::{
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

pub const UNVERIFIED: &str =
    "Setup needs verification. Check the share, firewall and service, then retry.";

/// Inspects the USB share, its service and its firewall block.
///
/// Blocks for up to 20 seconds, so call it from a worker thread. Call it again
/// before every connection and compare the result with the share the user
/// agreed to.
pub fn verify() -> Result<Share, &'static str> {
    match inspect() {
        Ok(text) if text.trim() == "busy" => {
            Err("Edge in use. Close the other touch client and retry.")
        }
        Ok(text) => Share::parse(text.trim().as_bytes()).ok_or(UNVERIFIED),
        Err(_) => Err(UNVERIFIED),
    }
}

#[allow(unsafe_code)]
fn system_dir() -> io::Result<PathBuf> {
    let mut buffer = [0u16; 512];
    // SAFETY: buffer is writable and length specified in UTF-16 units.
    let n = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if n == 0 || n >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(utf16(&buffer)))
}

fn inspect() -> io::Result<String> {
    let path = system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(path)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "& ([ScriptBlock]::Create([Console]::In.ReadToEnd()))",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()?;
    let start = Instant::now();
    let result = (|| {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(include_bytes!("../../windows/Verify-Edge.ps1"))?;
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(io::Error::other("Verification failed"));
                }
                let mut text = String::new();
                child
                    .stdout
                    .take()
                    .unwrap()
                    .take(4096)
                    .read_to_string(&mut text)?;
                return Ok(text);
            }
            if start.elapsed() > Duration::from_secs(20) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Edge verification timed out",
                ));
            }
            thread::sleep(Duration::from_millis(80));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
