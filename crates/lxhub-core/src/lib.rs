//! Central brand metadata and hardware-agnostic domain types for LX-Hub-Next.

mod audio;
mod battery;
mod button;
mod capabilities;
mod device_category;
mod dpi;
mod keyboard;
mod lighting;
mod macro_trigger;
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
pub use macro_trigger::*;
pub use profile::*;
pub use report_rate::*;

pub const APP_NAME: &str = "LX-Hub-Next";
pub const APP_SLUG: &str = "lx-hub";
pub const APP_ID: &str = "pl.atomicmc.lxhub";
/// Icon theme name matching the main binary / GTK application id on Linux.
pub const APP_ICON: &str = "lxhub-gui";
pub const MAINTAINER: &str = "ATOM (Atom-66)";
pub const SITE_URL: &str = "https://lxhub.atomcode.pl";
pub const REPO_URL: &str = "https://github.com/Atom-66/LX-Hub-Next";
