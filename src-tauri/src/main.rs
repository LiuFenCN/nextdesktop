// Prevents additional console window on Windows — always, including debug.
// Use log file / in-app 日志 for diagnostics; do not open a terminal on launch.
#![windows_subsystem = "windows"]

fn main() {
    nextdesktop_lib::run()
}
