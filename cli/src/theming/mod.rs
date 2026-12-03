//! Colour themes: the ones Prism ships, the ones the person writes in
//! `~/.prism/themes/`, the choice in `settings.json`, and following the terminal's
//! light or dark background.

pub mod builtin;
pub mod choice;
pub mod custom;
mod palettes;
pub mod session;
pub mod terminal_colors;
pub mod watch;
