//! Polling / report rate domain types.

use serde::{Deserialize, Serialize};

/// USB polling (report) rate expressed in hertz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PollingRate {
    #[serde(rename = "125")]
    Hz125,
    #[serde(rename = "250")]
    Hz250,
    #[serde(rename = "500")]
    Hz500,
    #[serde(rename = "1000")]
    Hz1000,
    #[serde(rename = "2000")]
    Hz2000,
}

impl PollingRate {
    /// Every polling rate LX-Hub currently models.
    pub const ALL: [PollingRate; 5] = [
        PollingRate::Hz125,
        PollingRate::Hz250,
        PollingRate::Hz500,
        PollingRate::Hz1000,
        PollingRate::Hz2000,
    ];

    /// The rate in hertz.
    pub const fn as_hz(self) -> u16 {
        match self {
            PollingRate::Hz125 => 125,
            PollingRate::Hz250 => 250,
            PollingRate::Hz500 => 500,
            PollingRate::Hz1000 => 1000,
            PollingRate::Hz2000 => 2000,
        }
    }

    /// Resolves a hertz value to a known [`PollingRate`], or `None` if unsupported.
    pub const fn from_hz(hz: u16) -> Option<Self> {
        match hz {
            125 => Some(PollingRate::Hz125),
            250 => Some(PollingRate::Hz250),
            500 => Some(PollingRate::Hz500),
            1000 => Some(PollingRate::Hz1000),
            2000 => Some(PollingRate::Hz2000),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_hz_round_trips() {
        for rate in PollingRate::ALL {
            assert_eq!(PollingRate::from_hz(rate.as_hz()), Some(rate));
        }
    }

    #[test]
    fn unknown_rate_is_none() {
        assert_eq!(PollingRate::from_hz(1), None);
        assert_eq!(PollingRate::from_hz(333), None);
        assert_eq!(PollingRate::from_hz(0), None);
    }

    #[test]
    fn hz_values_are_correct() {
        assert_eq!(PollingRate::Hz125.as_hz(), 125);
        assert_eq!(PollingRate::Hz2000.as_hz(), 2000);
    }
}
