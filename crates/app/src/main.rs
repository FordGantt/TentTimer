#![windows_subsystem = "windows"]
fn main() {
    if let Err(err) = tt_app::run() {
        tt_ui::startup_error(&format!("{err:#}"));
        std::process::exit(2);
    }
}
