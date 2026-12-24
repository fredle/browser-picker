//! The little registry access we need: read keys and strings, and write our
//! own per-user registration.

use std::path::PathBuf;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR, Result};

/// For test runs: a subkey of HKCU that stands in for the whole registry, for
/// reading browsers and for writing our registration alike.
pub const REG_ENV: &str = "BROWSER_PICKER_REG";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hive {
    User,
    Machine,
    /// The 32-bit half of HKEY_LOCAL_MACHINE.
    Machine32,
    Classes,
}

/// Read access, so tests can supply a registry of their own.
pub trait Registry: Send + Sync {
    /// Names of the direct subkeys; empty if the key is missing.
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String>;
    /// A string value (`""` is the key's default value), if present and not blank.
    fn string(&self, hive: Hive, path: &str, name: &str) -> Option<String>;
}

/// The real registry, or the stand-in named by [`REG_ENV`].
pub struct Windows {
    redirect: Option<String>,
}

impl Windows {
    pub fn new() -> Self {
        Self {
            redirect: std::env::var(REG_ENV).ok().filter(|s| !s.is_empty()),
        }
    }

    fn locate(&self, hive: Hive, path: &str) -> (HKEY, String, REG_SAM_FLAGS) {
        if let Some(root) = &self.redirect {
            return (
                HKEY_CURRENT_USER,
                format!(r"{root}\{hive:?}\{path}"),
                KEY_READ,
            );
        }
        let (key, sam) = match hive {
            Hive::User => (HKEY_CURRENT_USER, KEY_READ),
            Hive::Machine => (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY),
            Hive::Machine32 => (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY),
            Hive::Classes => (HKEY_CLASSES_ROOT, KEY_READ),
        };
        (key, path.to_owned(), sam)
    }

    fn open(&self, hive: Hive, path: &str) -> Option<Key> {
        let (root, path, sam) = self.locate(hive, path);
        let mut key = HKEY::default();
        let ok = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, sam, &mut key) };
        (ok == ERROR_SUCCESS).then_some(Key(key))
    }

    /// A number (REG_DWORD), for Windows' own settings such as the theme.
    pub fn number(&self, hive: Hive, path: &str, name: &str) -> Option<u32> {
        let key = self.open(hive, path)?;
        let (mut kind, mut bytes, mut len) = (REG_VALUE_TYPE::default(), [0u8; 4], 4u32);
        let ok = unsafe {
            RegQueryValueExW(
                key.0,
                &HSTRING::from(name),
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut len),
            )
        };
        (ok == ERROR_SUCCESS && kind == REG_DWORD && len == 4).then(|| u32::from_le_bytes(bytes))
    }

    /// Creates `path` under the current user if needed and sets string values.
    pub fn write(&self, path: &str, values: &[(&str, &str)]) -> Result<()> {
        let (root, path, _) = self.locate(Hive::User, path);
        let mut key = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                root,
                &HSTRING::from(path),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            )
            .ok()?;
        }
        let key = Key(key);
        for (name, value) in values {
            let bytes: Vec<u8> = value
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            unsafe {
                RegSetValueExW(key.0, &HSTRING::from(*name), None, REG_SZ, Some(&bytes)).ok()?
            };
        }
        Ok(())
    }

    /// Deletes a key of the current user with everything in it. Missing is fine.
    pub fn delete_tree(&self, path: &str) {
        let (root, path, _) = self.locate(Hive::User, path);
        unsafe {
            let _ = RegDeleteTreeW(root, &HSTRING::from(path));
        }
    }

    pub fn delete_value(&self, path: &str, name: &str) {
        let (root, path, _) = self.locate(Hive::User, path);
        let mut key = HKEY::default();
        unsafe {
            if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_SET_VALUE, &mut key)
                == ERROR_SUCCESS
            {
                let key = Key(key);
                let _ = RegDeleteValueW(key.0, &HSTRING::from(name));
            }
        }
    }
}

impl Default for Windows {
    fn default() -> Self {
        Self::new()
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

impl Registry for Windows {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
        let Some(key) = self.open(hive, path) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for index in 0.. {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let ok = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if ok != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        names
    }

    fn string(&self, hive: Hive, path: &str, name: &str) -> Option<String> {
        let key = self.open(hive, path)?;
        let name = HSTRING::from(name);
        // RRF_RT_REG_SZ also expands and returns REG_EXPAND_SZ values.
        let mut size = 0u32;
        unsafe {
            if RegGetValueW(
                key.0,
                None,
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let mut buf = vec![0u16; size as usize / 2 + 1];
            let mut size = (buf.len() * 2) as u32;
            if RegGetValueW(
                key.0,
                None,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.trim().is_empty())
        }
    }
}

/// The program in a registry command line such as `"C:\x\y.exe" -- "%1"`.
pub fn exe_of_command(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let exe = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        // Unquoted, possibly with spaces: the path ends at ".exe".
        None => match command.to_ascii_lowercase().find(".exe") {
            Some(i) => &command[..i + 4],
            None => command,
        },
    };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

/// A registry made of a plain map, for tests.
#[derive(Default)]
pub struct FakeRegistry {
    values: Vec<(Hive, String, String, String)>,
}

impl FakeRegistry {
    pub fn with(mut self, hive: Hive, path: &str, name: &str, value: &str) -> Self {
        self.values
            .push((hive, path.into(), name.into(), value.into()));
        self
    }
}

impl Registry for FakeRegistry {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
        let prefix = format!("{path}\\");
        let mut out: Vec<String> = Vec::new();
        for (h, p, _, _) in &self.values {
            if *h == hive
                && let Some(rest) = p.strip_prefix(&prefix)
            {
                let name = rest.split('\\').next().unwrap_or("").to_owned();
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out
    }

    fn string(&self, hive: Hive, path: &str, name: &str) -> Option<String> {
        self.values
            .iter()
            .find(|(h, p, n, _)| *h == hive && p == path && n == name)
            .map(|v| v.3.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        for (command, exe) in [
            (
                r#""C:\Program Files\A\a.exe" -- "%1""#,
                r"C:\Program Files\A\a.exe",
            ),
            (
                r"C:\Program Files\Internet Explorer\iexplore.exe",
                r"C:\Program Files\Internet Explorer\iexplore.exe",
            ),
            (r"C:\a b\X.EXE %1", r"C:\a b\X.EXE"),
        ] {
            assert_eq!(exe_of_command(command), Some(PathBuf::from(exe)));
        }
        assert_eq!(exe_of_command(""), None);
    }

    #[test]
    fn reads_the_real_registry() {
        // Any Windows has this value; nothing is written.
        let reg = Windows { redirect: None };
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(reg.string(Hive::Machine, key, "ProductName").is_some());
        assert!(!reg.subkeys(Hive::Machine, r"SOFTWARE\Microsoft").is_empty());
        assert_eq!(reg.string(Hive::User, r"Software\No such key", ""), None);
    }
}
