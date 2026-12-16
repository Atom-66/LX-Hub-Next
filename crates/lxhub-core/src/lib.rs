//! Central brand metadata and hardware-agnostic domain types for LX-Hub.

mod button;
mod capabilities;
mod dpi;
mod lighting;
mod profile;
mod report_rate;

pub use button::*;
pub use capabilities::*;
pub use dpi::*;
pub use lighting::*;
pub use profile::*;
pub use report_rate::*;

pub const APP_NAME: &str = "LX-Hub";
pub const APP_SLUG: &str = "lx-hub";
pub const APP_ID: &str = "pl.atomicmc.lxhub";
pub const MAINTAINER: &str = "ATOM (Atom-66)";
pub const SITE_URL: &str = "https://atomicmc.pl";
pub const REPO_URL: &str = "https://github.com/Atom-66/LX-Hub-Next";
