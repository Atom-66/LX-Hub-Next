//! Declarative TOML device descriptors and registry for multi-mouse support.

mod descriptor;
mod error;
mod registry;

pub use descriptor::{
    ALLOWED_VISUAL_LICENSES, ButtonDef, ButtonSpotDef, ConnectionKind, DeviceDescriptor, MouseDescriptor,
    SpotSide, Visual, VisualCredit, VisualStatus, VisualZoneDef, VisualZoneKind,
};
pub use error::DeviceError;
pub use registry::{DeviceRegistry, Lookup};
