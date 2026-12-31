#![cfg_attr(not(test), windows_subsystem = "windows")]

mod engine;
mod files;
mod package;
mod registry;
#[cfg(test)]
mod scenarios;
mod session;
mod shell;
mod transient;
mod ui;

#[cfg(test)]
fn test_area() -> std::path::PathBuf {
    // Use the absolute, Cargo-owned build directory. TEMP may be an 8.3 alias
    // and no test is allowed to change the current user's temp settings.
    let root: std::path::PathBuf = std::path::Path::new(env!("OUT_DIR")).components().collect();
    assert!(root.is_absolute() && root.file_name() == Some(std::ffi::OsStr::new("out")));
    root
}

fn main() -> std::process::ExitCode {
    // Hold the temporary image until *all* windows, including a final error
    // dialog, have closed and COM has completed its shutdown.
    let mut cleanup = None;
    match session::run(&mut cleanup) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            if tt_updates::worker_notice(&error).is_some() {
                ui::error(None, &error.to_string());
            } else if std::env::args_os().nth(1).is_some_and(|arg| {
                arg == "--verify-package"
                    || arg == "--verify-portable"
                    || arg == "--verify-uninstaller"
                    || arg == "--tt-installed-update"
            }) {
                eprintln!("{error:#}");
            } else {
                ui::error(None, &format!("{error:#}"));
            }
            std::process::ExitCode::FAILURE
        }
    }
}
