//! Prints the Edge's own display settings. With a name and a value, it changes
//! that one first.
//!
//!     cargo run --example display
//!     cargo run --example display -- brightness 60
//!
//! The names are brightness, contrast, red, green and blue.

#[cfg(any(windows, target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use direct_edge::display::{Control, Display};

    let words: Vec<String> = std::env::args().skip(1).collect();
    let change = match words.as_slice() {
        [] => None,
        [name, value] => {
            let control: Control = serde_json::from_value(name.as_str().into())?;
            Some((control, value.parse()?))
        }
        _ => return Err("Give a name and a value, such as: brightness 60".into()),
    };
    let edge = Display::find()?;
    if let Some((control, value)) = change {
        edge.set(control, value)?;
    }
    for control in Control::ALL {
        let level = edge.read(control)?;
        println!("{control:?} {} of {}", level.now, level.max);
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    println!("Direct Edge supports Windows and macOS.");
}
