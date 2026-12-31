//! Installs, removes and tests the Windows touch driver. `windows/setup.nsi`
//! runs it and shows what it prints.
#![deny(unsafe_code)]

#[cfg(windows)]
#[allow(unsafe_code)]
mod driver;
#[cfg(windows)]
#[path = "../../../examples/monitor.rs"]
mod monitor;

/// Tells the installer that Windows has to restart first.
#[cfg(windows)]
const RESTART: i32 = 3010;

#[cfg(windows)]
fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some("install") => driver::install(),
        Some("uninstall") => driver::uninstall(),
        Some("test") => {
            let result = monitor::main();
            println!("{}", result.err().unwrap_or("Finished."));
            println!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
            Ok(false)
        }
        _ => Err("Use install, uninstall or test.".into()),
    };
    std::process::exit(match result {
        Ok(false) => 0,
        Ok(true) => RESTART,
        Err(reason) => {
            println!("{reason}");
            1
        }
    })
}

#[cfg(not(windows))]
fn main() {
    println!("Only Windows needs the driver.");
}
