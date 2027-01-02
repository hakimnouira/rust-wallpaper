//! Safe ways to locate system programs and prepare shell targets.

use std::path::PathBuf;

/// Returns the absolute path of a Windows system program.
///
/// `Command::new(crate::system_tool("tar.exe"))` searches the application's own folder before System32,
/// so a planted file next to the executable (for example in Downloads) would run.
pub fn system_tool(name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buffer = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
        let system32 = if len > 0 && len < buffer.len() {
            PathBuf::from(String::from_utf16_lossy(&buffer[..len]))
        } else {
            PathBuf::from(r"C:\Windows\System32")
        };
        let file = if name.contains('.') {
            name.to_string()
        } else {
            format!("{name}.exe")
        };
        match file.to_ascii_lowercase().as_str() {
            "explorer.exe" => system32.parent().unwrap_or(&system32).join(file),
            "powershell.exe" => system32.join(r"WindowsPowerShell\v1.0").join(file),
            _ => system32.join(file),
        }
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(name)
    }
}

/// True for a well-formed `http` or `https` URL.
pub fn is_web_url(value: &str) -> bool {
    url::Url::parse(value)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
}

/// Expands `%NAME%` references. Unknown names are left as written.
pub fn expand_env_vars(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        let (head, tail) = rest.split_at(start);
        out.push_str(head);
        let found = tail[1..]
            .find('%')
            .and_then(|end| lookup(&tail[1..=end]).map(|value| (value, &tail[end + 2..])));
        match found {
            Some((value, after)) => {
                out.push_str(&value);
                rest = after;
            }
            None => {
                out.push('%');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_urls_only() {
        assert!(is_web_url("https://example.com/?a=1&b=2"));
        for bad in ["file:///C:/x", "calc.exe", "ms-settings:", "https://", ""] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }

    #[test]
    fn expands_known_variables_only() {
        let lookup = |name: &str| (name == "HOME").then(|| "C:\\u".to_string());
        assert_eq!(expand_env_vars("%HOME%\\Music", lookup), "C:\\u\\Music");
        assert_eq!(
            expand_env_vars("50% %NOPE% 100%", lookup),
            "50% %NOPE% 100%"
        );
    }
}
