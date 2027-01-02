//! Opening URLs, programs and paths without going through `cmd.exe`.

use wallpaper_core::{expand_env_vars, is_web_url, system_tool};

/// Opens a file, program name or URI with its registered handler.
///
/// The string is passed to `ShellExecuteW` as a single target, so characters such
/// as `&` or `|` are never interpreted by a command processor.
pub fn shell_open(target: &str) -> bool {
    let target = expand_env_vars(target, |name| std::env::var(name).ok());
    if target.is_empty() || target.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let directory = HSTRING::from(system_tool("cmd.exe").parent().unwrap_or(".".as_ref()));
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(target.as_str()),
                PCWSTR::null(),
                &directory,
                SW_SHOWNORMAL,
            )
        };
        result.0 as isize > 32
    }
    #[cfg(not(windows))]
    {
        let _ = system_tool;
        false
    }
}

/// Opens `url` in the default browser, refusing anything that is not a web URL.
pub fn open_web_url(url: &str) -> bool {
    is_web_url(url) && shell_open(url)
}

/// Asks the user to approve launching `target`, then opens it. Does not block.
pub fn confirm_and_shell_open(target: String) {
    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            use windows::core::{w, HSTRING};
            use windows::Win32::UI::WindowsAndMessaging::{
                MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_TOPMOST, MB_YESNO,
            };
            let text = HSTRING::from(format!(
                "A custom widget layout wants to open:\n\n{target}\n\nAllow this?"
            ));
            let answer = unsafe {
                MessageBoxW(
                    None,
                    &text,
                    w!("RustWallpaper"),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST,
                )
            };
            if answer == IDYES {
                shell_open(&target);
            }
        }
        #[cfg(not(windows))]
        let _ = target;
    });
}
