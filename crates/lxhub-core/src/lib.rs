//! Central brand metadata and hardware-agnostic domain types for LX-Hub.

mod audio;
mod battery;
mod button;
mod capabilities;
mod device_category;
mod dpi;
mod keyboard;
mod lighting;
mod profile;
mod report_rate;

pub use audio::*;
pub use battery::*;
pub use button::*;
pub use capabilities::*;
pub use device_category::*;
pub use dpi::*;
pub use keyboard::*;
pub use lighting::*;
pub use profile::*;
pub use report_rate::*;

pub const APP_NAME: &str = "LX-Hub";
pub const APP_SLUG: &str = "lx-hub";
pub const APP_ID: &str = "pl.atomicmc.lxhub";
pub const MAINTAINER: &str = "ATOM (Atom-66)";
pub const SITE_URL: &str = "https://lxhub.atomicmc.pl";
pub const REPO_URL: &str = "https://github.com/Atom-66/LX-Hub-Next";
