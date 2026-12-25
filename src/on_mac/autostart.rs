//! "Open at login", for this person only.

use std::io::{Error, Result};
use std::path::PathBuf;

use super::host;

const NAME: &str = "app.sidelap";

fn file() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Library/LaunchAgents").join(format!("{NAME}.plist"))
}

pub fn is_on() -> bool {
    file().exists()
}

pub fn set(on: bool) -> Result<()> {
    let file = file();
    // From when the app was called Control Deck.
    let _ = std::fs::remove_file(file.with_file_name("app.control-deck.plist"));
    if !on {
        return std::fs::remove_file(file);
    }
    let program = std::env::current_exe()?.to_string_lossy().into_owned();
    // macOS runs a downloaded app from a made-up place until the person moves it somewhere.
    if program.contains("/AppTranslocation/") {
        host::message("Move Sidelap to your Applications folder and open it there. Then it can open at login.");
        return Err(Error::other("not in a folder that stays"));
    }
    let text = description(&program);
    if std::fs::read_to_string(&file).is_ok_and(|present| present == text) {
        return Ok(()); // macOS tells people about every change to these
    }
    std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
    std::fs::write(file, text)
}

fn description(program: &str) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{NAME}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{program}</string>
		<string>--tray</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{NAME}</string>
</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_understands_the_file() {
        let file = std::env::temp_dir().join(format!("sidelap-test-{}.plist", std::process::id()));
        std::fs::write(&file, description("/Applications/Me & You/Sidelap.app/Contents/MacOS/Sidelap")).unwrap();
        let checked = std::process::Command::new("/usr/bin/plutil").arg("-lint").arg(&file).status().unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(checked.success());
    }
}
