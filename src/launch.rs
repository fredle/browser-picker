//! Launching a browser profile at a URL.

use crate::profiles::Profile;
use std::os::windows::process::CommandExt;

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

pub fn launch(profile: &Profile, url: &str) {
    let mut cmd = std::process::Command::new(&profile.exe);
    if profile.browser == crate::profiles::CUSTOM {
        // Verbatim, so the user's own quoting (paths with spaces) survives.
        if let Some(args) = profile.args.as_deref().filter(|a| !a.trim().is_empty()) {
            cmd.raw_arg(args.trim());
        }
    } else if profile.private {
        cmd.arg(if profile.browser == "chrome" {
            "--incognito"
        } else {
            "--inprivate"
        });
    } else if let Some(dir) = &profile.dir {
        cmd.arg(format!("--profile-directory={dir}"));
    }
    cmd.arg(url);
    let _ = cmd
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn();
}
