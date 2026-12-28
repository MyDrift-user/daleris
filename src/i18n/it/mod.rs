//! Italian text, keyed by the English in the code. One file per part of the app; see `crate::i18n`.

mod settings;
mod chrome;
mod menu;
mod list;
mod base;
mod servers;
mod system;
mod activity;
mod duplicates;
mod searches;
mod shortcuts;
mod git;
mod icons;

pub const ALL: &[&[(&str, &str)]] = &[icons::T,settings::T, chrome::T, menu::T, list::T, base::T, servers::T, system::T, duplicates::T, activity::T,searches::T, shortcuts::T, git::T];
