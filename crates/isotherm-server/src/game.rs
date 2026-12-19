//! Wärmespiel.exe: a double click starts the game, full screen.

// Windows build with its own window: no console window on double-click
// (output still reaches a terminal it was started from, see cli.rs).
#![cfg_attr(all(windows, feature = "window"), windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    isotherm_server::cli::game()
}
