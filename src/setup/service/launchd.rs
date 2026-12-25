use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::time::sleep;

use super::{Holds, Machine, files, output, run, user_id};

const LABEL: &str = "io.minocorp.openmemory";

pub(super) fn file(machine: &Machine) -> PathBuf {
    machine
        .home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

// Without somebody at the screen there is no gui domain, only the user one.
fn domains() -> anyhow::Result<[String; 2]> {
    let user = user_id()?;
    Ok([format!("gui/{user}"), format!("user/{user}")])
}

pub(super) fn stop() -> anyhow::Result<()> {
    for domain in domains()? {
        output("launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
    }
    Ok(())
}

pub(super) async fn start(machine: &Machine, program: &Path) -> anyhow::Result<()> {
    let path = file(machine);
    files::write(&path, &plist(machine, program), Holds::Settings)?;
    let [screen, user] = domains()?;
    let domain = if output("launchctl", &["print", &screen]).is_some() {
        screen
    } else {
        user
    };
    output("launchctl", &["enable", &format!("{domain}/{LABEL}")]);
    let path = path.display().to_string();
    let arguments = ["bootstrap", &domain, &path];
    // launchd refuses a label for a moment after it was taken out.
    for _ in 0..20 {
        if output("launchctl", &arguments).is_some() {
            return Ok(());
        }
        sleep(Duration::from_millis(250)).await;
    }
    run("launchctl", &arguments)
}

fn plist(machine: &Machine, program: &Path) -> String {
    let data = escape(&machine.data.display().to_string());
    let program = escape(&program.display().to_string());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{program}</string><string>serve</string></array>
  <key>EnvironmentVariables</key><dict><key>OPENMEMORY_DATA</key><string>{data}</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>5</integer>
  <key>Umask</key><integer>63</integer>
  <key>StandardOutPath</key><string>{data}/openmemory.log</string>
  <key>StandardErrorPath</key><string>{data}/openmemory.log</string>
</dict>
</plist>
"#
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_file_names_the_program_and_the_data() {
        let machine = Machine {
            home: "/Users/a".into(),
            data: "/Users/a/R&D".into(),
            variable: |_| None,
        };
        let text = plist(&machine, Path::new("/Users/a/.local/bin/openmemory"));
        assert!(text.contains("<string>/Users/a/.local/bin/openmemory</string><string>serve"));
        assert!(text.contains("<string>/Users/a/R&amp;D</string>"));
    }
}
