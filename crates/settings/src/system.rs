//! Everything that reaches outside the app's own data: the Windows
//! registration, other programs, dialogs and the update feed. Behind a trait
//! so UI tests can stand in for it.

use crate::updates::{self, Checked, InstallError, Update};
use browser_picker_core::default_browser::{self as db, Status};
use browser_picker_core::launch::{self, HANDLER_EXE, sibling};
use browser_picker_core::registration;
use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::{HSTRING, PCWSTR, w};

/// The page "Try a link" opens.
pub const TRY_URL: &str = "https://example.com/";

/// What the default-browser setup page needs to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub status: Status,
    /// Whatever opens https now, if it can be told.
    pub current: Option<String>,
    /// Of `http` and `https`, the ones we do not hold.
    pub missing: Vec<&'static str>,
}

pub trait System: Send + Sync {
    fn registration(&self) -> Registration;
    fn register(&self) -> Result<(), String>;
    fn open_default_apps(&self);
    fn try_link(&self) -> Result<(), String>;
    /// A file dialog; `None` if cancelled.
    fn choose_program(&self, owner: isize, title: &str, filter_name: &str) -> Option<PathBuf>;
    fn open_store(&self, url: &str);
    fn version(&self) -> String;
    fn check_update(&self) -> Checked;
    fn install_update(&self, update: &Update) -> Result<(), InstallError>;
}

pub struct Windows;

impl System for Windows {
    fn registration(&self) -> Registration {
        let status = db::status();
        let ok = status.is_ok();
        Registration {
            status,
            current: if ok { None } else { db::current_default_name() },
            missing: if ok { Vec::new() } else { db::missing_schemes() },
        }
    }

    fn register(&self) -> Result<(), String> {
        registration::register().map_err(|e| e.message())
    }

    fn open_default_apps(&self) {
        db::open_default_apps_settings();
    }

    fn try_link(&self) -> Result<(), String> {
        launch::start(&sibling(HANDLER_EXE), &format!("\"{TRY_URL}\"")).map_err(|e| e.to_string())
    }

    fn choose_program(&self, owner: isize, title: &str, filter_name: &str) -> Option<PathBuf> {
        choose_program(HWND(owner as *mut _), title, filter_name).ok()
    }

    fn open_store(&self, url: &str) {
        db::shell_open(url);
    }

    fn version(&self) -> String {
        updates::current_version()
    }

    fn check_update(&self) -> Checked {
        updates::check()
    }

    fn install_update(&self, update: &Update) -> Result<(), InstallError> {
        updates::install(update)
    }
}

/// Windows' own "open file" dialog. winit has already initialised COM here.
fn choose_program(owner: HWND, title: &str, filter_name: &str) -> windows::core::Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let name = HSTRING::from(filter_name);
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: w!("*.exe;*.bat;*.cmd") }])?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
        dialog.Show((!owner.is_invalid()).then_some(owner))?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(PathBuf::from(text?))
    }
}

/// Better a message than a program that vanishes.
pub fn window_failed(why: &str) {
    let text = browser_picker_core::lang::fill(crate::i18n::t().window_failed, &[("err", why)]);
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(db::DISPLAY_NAME),
            MB_OK | MB_SETFOREGROUND | MB_ICONERROR,
        );
    }
}
