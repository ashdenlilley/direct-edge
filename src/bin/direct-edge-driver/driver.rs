//! The driver package in Windows' driver store, and the certificate that Windows
//! needs to accept it. Changing either needs administrator rights.
use direct_edge::windows::{find, others, verify};
use std::{
    fs,
    io::{Error, Result as Io},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    slice, thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*, Foundation::ERROR_NO_MORE_ITEMS,
        Security::Cryptography::*, System::SystemInformation::GetSystemWindowsDirectoryW,
    },
    core::BOOL,
};

/// In every version of the package, and in no other driver.
const CATALOG: &str = "CatalogFile=direct-edge.cat";
/// The name in every version's certificate.
const CERTIFICATE: &str = "Direct Edge touch driver";
const OTHERS: &str = "Another touchscreen on this PC uses the same USB chip as the Edge, so the driver would stop its touch too. To install anyway, unplug that screen first.";

/// Whether Windows must restart to finish, or why it failed.
type Outcome = Result<bool, String>;

fn failed(what: &str) -> impl Fn(Error) -> String {
    move |e| {
        let code = e.raw_os_error().unwrap_or_default();
        format!("{what} (Windows error {code:#x}).")
    }
}

/// Installs the package beside this program, in place of any other version.
pub fn install() -> Outcome {
    let unreadable = failed("The installer's own files can't be read");
    let folder = std::env::current_exe().map_err(&unreadable)?;
    let inf = folder.with_file_name("direct-edge.inf");
    let text = fs::read_to_string(&inf).map_err(&unreadable)?;
    // The first line names this one build. See build.ps1.
    let build = text.lines().next().unwrap_or_default();
    let certificate = fs::read(inf.with_extension("cer")).map_err(&unreadable)?;

    if others() {
        return Err(OTHERS.into());
    }
    let connected = find().is_ok();
    let store = failed("Windows' driver store can't be read");
    trust(&certificate).map_err(failed("Windows didn't accept the driver's certificate"))?;
    let added = add(&inf);
    if added.is_err() && published().map_err(&store)?.is_empty() {
        let _ = distrust(&[]);
    }
    let mut restart = added.map_err(failed("Windows couldn't install the driver"))?;
    for (path, text) in published().map_err(&store)? {
        if !text.contains(build) {
            restart |= remove(&path).map_err(failed("Windows couldn't remove the old driver"))?;
        }
    }
    distrust(&certificate).map_err(failed("Windows couldn't remove an old certificate"))?;

    // The Edge takes a moment to start again with its new driver.
    let deadline = Instant::now() + Duration::from_secs(15);
    while connected && !restart && verify().is_err() {
        restart = Instant::now() > deadline;
        thread::sleep(Duration::from_millis(100));
    }
    Ok(restart)
}

/// Removes every version. Windows then uses its own touch driver again.
pub fn uninstall() -> Outcome {
    let mut restart = false;
    for (path, _) in published().map_err(failed("Windows' driver store can't be read"))? {
        restart |= remove(&path).map_err(failed("Windows couldn't remove the driver"))?;
    }
    distrust(&[]).map_err(failed("Windows couldn't remove the driver's certificate"))?;
    Ok(restart)
}

fn check(result: BOOL) -> Io<()> {
    if result == 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn add(inf: &Path) -> Io<bool> {
    let (inf, mut restart) = (wide(inf), 0);
    // SAFETY: the path ends in a zero. No window owns any prompt.
    let added = check(unsafe {
        DiInstallDriverW(null_mut(), inf.as_ptr(), DIIRFLAG_FORCE_INF, &mut restart)
    });
    match added {
        // Added, but no Edge is connected to use it yet.
        Err(e) if e.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) => Ok(false),
        other => other.map(|()| restart != 0),
    }
}

/// Takes a package away from the Edge and out of the driver store.
fn remove(inf: &Path) -> Io<bool> {
    let (inf, mut restart) = (wide(inf), 0);
    // SAFETY: as in `add`.
    check(unsafe { DiUninstallDriverW(null_mut(), inf.as_ptr(), 0, &mut restart) })?;
    Ok(restart != 0)
}

/// Every version of this driver that Windows holds, with its text.
fn published() -> Io<Vec<(PathBuf, String)>> {
    let mut folder = [0; 512];
    // SAFETY: the buffer is passed with its length.
    let n = unsafe { GetSystemWindowsDirectoryW(folder.as_mut_ptr(), folder.len() as u32) };
    let folder = match n as usize {
        0 => return Err(Error::last_os_error()),
        n => PathBuf::from(std::ffi::OsString::from_wide(&folder[..n])),
    };
    let mut found = vec![];
    for entry in fs::read_dir(folder.join("INF"))? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_ascii_lowercase();
        let name = name.to_string_lossy();
        if name.starts_with("oem") && name.ends_with(".inf") {
            let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
            if text.contains(CATALOG) {
                found.push((path, text));
            }
        }
    }
    Ok(found)
}

/// One of this PC's certificate stores.
struct Store(HCERTSTORE);
impl Store {
    fn all() -> Io<[Self; 2]> {
        Ok([Self::open("Root")?, Self::open("TrustedPublisher")?])
    }
    fn open(name: &str) -> Io<Self> {
        let name = wide(name);
        // SAFETY: a system store takes its name as zero-terminated UTF-16.
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                0,
                0,
                CERT_SYSTEM_STORE_LOCAL_MACHINE,
                name.as_ptr().cast(),
            )
        };
        if store.is_null() {
            return Err(Error::last_os_error());
        }
        Ok(Self(store))
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: this owns the handle.
        unsafe { CertCloseStore(self.0, 0) };
    }
}

fn trust(certificate: &[u8]) -> Io<()> {
    for store in Store::all()? {
        // SAFETY: Windows copies the certificate, which is passed with its length.
        check(unsafe {
            CertAddEncodedCertificateToStore(
                store.0,
                X509_ASN_ENCODING,
                certificate.as_ptr(),
                certificate.len() as u32,
                CERT_STORE_ADD_REPLACE_EXISTING,
                null_mut(),
            )
        })?;
    }
    Ok(())
}

/// Removes this driver's certificates, except `keep`.
fn distrust(keep: &[u8]) -> Io<()> {
    let name = wide(CERTIFICATE);
    for store in Store::all()? {
        let mut found = null();
        loop {
            // SAFETY: each search frees the previous result, and deleting frees the
            // copy it is given. The certificate's bytes are read before either.
            unsafe {
                found = CertFindCertificateInStore(
                    store.0,
                    X509_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_STR,
                    name.as_ptr().cast(),
                    found,
                );
                let Some(certificate) = found.as_ref() else {
                    break;
                };
                let bytes = slice::from_raw_parts(
                    certificate.pbCertEncoded,
                    certificate.cbCertEncoded as usize,
                );
                if bytes != keep {
                    check(CertDeleteCertificateFromStore(
                        CertDuplicateCertificateContext(found),
                    ))?;
                }
            }
        }
    }
    Ok(())
}
