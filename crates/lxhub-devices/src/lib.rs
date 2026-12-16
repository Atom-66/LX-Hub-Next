//! Declarative TOML device descriptors and registry for multi-mouse support.

mod descriptor;
mod error;
mod registry;

pub use descriptor::{
    ButtonSpotDef, ConnectionKind, DeviceDescriptor, MouseDescriptor, SpotSide, Visual,
};
pub use error::DeviceError;
pub use registry::{DeviceRegistry, Lookup};
