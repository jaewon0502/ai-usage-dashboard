//! `install`: lets macOS start the program at every login.

use crate::index::Result;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const LABEL: &str = "nuri.ai-usage-dashboard";

fn plist(program: &str, arguments: &[String], log: &str) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let line = |text: &str| format!("    <string>{}</string>\n", escape(text));
    let arguments: String = arguments.iter().map(|a| line(a)).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{}{arguments}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>10</integer>
  <key>StandardErrorPath</key>
  <string>{}</string>
</dict>
</plist>
"#,
        line(program),
        escape(log),
    )
}

/// Writes the login item and says how to start and stop it. Starting is left to the
/// person, who sees the two commands and can take them back.
pub fn install(home: &Path, data: &Path, arguments: &[String]) -> Result<String> {
    if !cfg!(target_os = "macos") {
        return Err(
            "install은 macOS에서만 됩니다. 다른 시스템에서는 프로그램을 직접 켜 두세요.".into(),
        );
    }
    let program = std::env::current_exe()?;
    let folder = home.join("Library/LaunchAgents");
    let path = folder.join(format!("{LABEL}.plist"));
    let log = data.join("error.log");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(
        &path,
        plist(
            &program.to_string_lossy(),
            arguments,
            &log.to_string_lossy(),
        ),
    )?;
    let user = std::fs::metadata(home)?.uid();
    Ok(format!(
        "다음 로그인부터 저절로 켜집니다: {}\n\n지금 켜기:\n  launchctl bootstrap gui/{user} \"{}\"\n끄고 지우기:\n  launchctl bootout gui/{user}/{LABEL}; rm \"{}\"",
        path.display(),
        path.display(),
        path.display(),
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_path_with_special_letters_stays_one_argument() {
        let text = super::plist("/a & b/nuri", &["--port".into(), "8765".into()], "/l<g");
        assert!(text.contains("<string>/a &amp; b/nuri</string>\n    <string>--port</string>"));
        assert!(text.contains("<string>/l&lt;g</string>"));
    }
}
