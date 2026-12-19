//! One module per group of commands; `main.rs` dispatches to them.

mod archive;
mod asi;
mod audiodata;
mod dlc;
mod edit;
mod gta6;
mod new_archive;
mod oiv;
mod openformats;
mod plugin;
mod rdr2;
mod rdr2_model;
mod search;
mod update;
mod verify;
mod verify_gta4;
mod verify_rdr2;
pub(crate) mod verify_route;
mod view;

pub(crate) use archive::*;
pub(crate) use asi::*;
pub(crate) use audiodata::*;
pub(crate) use dlc::*;
pub(crate) use edit::*;
pub(crate) use gta6::*;
pub(crate) use new_archive::*;
pub(crate) use oiv::*;
pub(crate) use openformats::*;
pub(crate) use plugin::*;
pub(crate) use rdr2::*;
pub(crate) use search::*;
pub(crate) use update::*;
pub(crate) use verify::*;
pub(crate) use verify_gta4::*;
pub(crate) use verify_rdr2::*;
pub(crate) use view::*;
