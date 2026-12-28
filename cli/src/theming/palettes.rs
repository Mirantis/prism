//! `themes.json`: the themes Prism ships and the palettes of the named ones, as each
//! upstream project publishes them. The Mac app reads the same file.
//!
//! A palette is the terminal's background and foreground, then its 16 ANSI colours
//! (black, red, green, yellow, blue, magenta, cyan, white, then the bright eight).
//! `THIRD_PARTY_NOTICES` names each project, its author and its licence.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer};

use super::builtin::Builtin;
use super::custom::parse_hex;
use crate::term::theme::Rgb;

#[derive(Deserialize)]
pub struct Palette {
    #[serde(deserialize_with = "color")]
    pub background: Rgb,
    #[serde(deserialize_with = "color")]
    pub foreground: Rgb,
    #[serde(deserialize_with = "colors")]
    pub ansi: [Rgb; 16],
}

#[derive(Deserialize)]
pub struct Shipped {
    pub themes: Vec<Builtin>,
    palettes: HashMap<String, Palette>,
}

pub static SHIPPED: LazyLock<Shipped> = LazyLock::new(|| {
    serde_json::from_str(include_str!("themes.json")).expect("themes.json is valid")
});

impl Shipped {
    /// The palette a theme names.
    pub fn palette(&self, name: &str) -> &Palette {
        &self.palettes[name]
    }
}

/// A name that lives as long as the shipped themes, which is the whole run.
pub type Name = &'static str;

pub(super) fn name<'de, D: Deserializer<'de>>(source: D) -> Result<Name, D::Error> {
    Ok(String::deserialize(source)?.leak())
}

fn read<E: serde::de::Error>(text: &str) -> Result<Rgb, E> {
    text.strip_prefix('#')
        .and_then(parse_hex)
        .ok_or_else(|| E::custom(format!("not a colour: {text}")))
}

fn color<'de, D: Deserializer<'de>>(source: D) -> Result<Rgb, D::Error> {
    read(<&str>::deserialize(source)?)
}

fn colors<'de, D: Deserializer<'de>>(source: D) -> Result<[Rgb; 16], D::Error> {
    let texts = <[&str; 16]>::deserialize(source)?;
    let mut colors = [(0, 0, 0); 16];
    for (color, text) in colors.iter_mut().zip(texts) {
        *color = read(text)?;
    }
    Ok(colors)
}
