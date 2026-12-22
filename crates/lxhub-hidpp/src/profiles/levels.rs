//! Dynamic DPI stage management for onboard profiles.
//!
//! A profile sector holds up to five 16-bit DPI stages and `decode_sector`
//! treats zeroed slots as unused, so shrinking the ladder simply leaves the
//! trailing slots zeroed when the profile is re-encoded.

use lxhub_core::{DpiLevel, DpiRange, Profile};

use crate::error::HidppError;
use crate::profiles::layout::MAX_DPI_STAGES;

/// Maximum number of DPI stages an onboard profile can hold.
pub const MAX_DPI_LEVELS: usize = MAX_DPI_STAGES;

/// Factory-style DPI ladder applied when restoring default levels.
pub const DEFAULT_DPI_LEVELS: [u16; MAX_DPI_LEVELS] = [400, 800, 1600, 3200, 6400];

/// Default ladder for `range`: every factory stage inside the sensor range,
/// falling back to `range.min` so a profile always keeps at least one stage.
pub fn default_levels(range: DpiRange) -> Vec<DpiLevel> {
    let mut levels: Vec<DpiLevel> = DEFAULT_DPI_LEVELS
        .iter()
        .copied()
        .filter(|value| range.contains(*value))
        .map(DpiLevel::uniform)
        .collect();
    if levels.is_empty() {
        levels.push(DpiLevel::uniform(range.min.max(1)));
    }
    levels
}

/// Resolves the persisted default stage index, falling back to `active_dpi`.
pub fn default_index(profile: &Profile) -> usize {
    let last = profile.dpi_levels.len().saturating_sub(1);
    profile
        .dpi_levels
        .iter()
        .position(|level| level.is_default)
        .unwrap_or_else(|| usize::from(profile.active_dpi).min(last))
}

/// Keeps `active_dpi` and markers pointing at valid stages and guarantees at least one.
fn clamp_active(profile: &mut Profile) {
    if profile.dpi_levels.is_empty() {
        profile.dpi_levels.push(DpiLevel::default());
    }
    let default = default_index(profile).min(profile.dpi_levels.len() - 1);
    let sniper = profile
        .dpi_levels
        .iter()
        .position(|level| level.is_sniper)
        .map(|index| index.min(profile.dpi_levels.len() - 1));
    for (index, level) in profile.dpi_levels.iter_mut().enumerate() {
        level.is_default = index == default;
        level.is_sniper = Some(index) == sniper;
    }
    profile.active_dpi = default as u8;
}

/// Canonicalizes default/sniper markers and `active_dpi` before encoding.
pub fn normalize_markers(profile: &mut Profile) {
    clamp_active(profile);
}

/// Appends one DPI stage, refusing to exceed the onboard format limit.
pub fn add_level(profile: &mut Profile, level: DpiLevel) -> Result<(), HidppError> {
    if profile.dpi_levels.len() >= MAX_DPI_LEVELS {
        return Err(HidppError::InvalidData(format!(
            "profile already has the maximum of {MAX_DPI_LEVELS} DPI levels"
        )));
    }
    clamp_active(profile);
    let added = profile.dpi_levels.len();
    let mark_default = level.is_default;
    let mark_sniper = level.is_sniper;
    profile.dpi_levels.push(DpiLevel {
        is_default: false,
        is_sniper: false,
        ..level
    });
    if mark_default {
        for (index, existing) in profile.dpi_levels.iter_mut().enumerate() {
            existing.is_default = index == added;
        }
        profile.active_dpi = added as u8;
    }
    if mark_sniper {
        for (index, existing) in profile.dpi_levels.iter_mut().enumerate() {
            existing.is_sniper = index == added;
        }
    }
    Ok(())
}

/// Removes the stage at `index`, shifting the active/default/sniper markers safely.
///
/// Refuses to remove the last remaining stage; when a marked stage is removed
/// its marker clamps to the last remaining stage.
pub fn remove_level(profile: &mut Profile, index: usize) -> Result<(), HidppError> {
    if profile.dpi_levels.len() <= 1 {
        return Err(HidppError::InvalidData(
            "cannot remove the last remaining DPI level".into(),
        ));
    }
    if index >= profile.dpi_levels.len() {
        return Err(HidppError::InvalidData(format!(
            "invalid DPI level index {index}"
        )));
    }
    let default = default_index(profile);
    let sniper = profile.dpi_levels.iter().position(|level| level.is_sniper);
    profile.dpi_levels.remove(index);
    let last = profile.dpi_levels.len() - 1;
    let next_default = if default > index {
        default - 1
    } else if default == index {
        index.min(last)
    } else {
        default
    }
    .min(last);
    let next_sniper = sniper.map(|position| {
        if position > index {
            position - 1
        } else if position == index {
            index.min(last)
        } else {
            position
        }
    });
    profile.active_dpi = next_default as u8;
    for (position, level) in profile.dpi_levels.iter_mut().enumerate() {
        level.is_default = position == next_default;
        level.is_sniper = Some(position) == next_sniper;
    }
    Ok(())
}

/// Replaces the ladder with the factory-style defaults for `range`.
pub fn reset_levels(profile: &mut Profile, range: DpiRange) -> Result<(), HidppError> {
    profile.dpi_levels = default_levels(range);
    for level in &mut profile.dpi_levels {
        level.is_sniper = false;
    }
    clamp_active(profile);
    Ok(())
}

/// Suggested resolution for a newly added stage: doubles the last stage,
/// aligned to `range.step` and clamped into the supported band.
pub fn next_level(range: DpiRange, existing: &[DpiLevel]) -> DpiLevel {
    let step = range.step.max(1);
    let base = existing.last().map(|level| level.x).unwrap_or(range.min);
    let doubled = base.saturating_mul(2).clamp(range.min, range.max);
    let aligned = range.min + ((doubled - range.min) / step) * step;
    DpiLevel::uniform(aligned.clamp(range.min, range.max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_with(levels: &[u16], active: u8) -> Profile {
        Profile {
            dpi_levels: levels
                .iter()
                .map(|value| DpiLevel::uniform(*value))
                .collect(),
            active_dpi: active,
            ..Profile::default()
        }
    }

    #[test]
    fn removing_active_stage_clamps_to_last_remaining() {
        let mut profile = profile_with(&[400, 800, 1600], 2);
        remove_level(&mut profile, 2).unwrap();
        assert_eq!(profile.dpi_levels.len(), 2);
        assert_eq!(profile.active_dpi, 1);
    }

    #[test]
    fn removing_earlier_stage_shifts_active_index_down() {
        let mut profile = profile_with(&[400, 800, 1600], 2);
        remove_level(&mut profile, 0).unwrap();
        assert_eq!(profile.dpi_levels.len(), 2);
        assert_eq!(profile.active_dpi, 1);
        assert_eq!(profile.dpi_levels[1], DpiLevel::uniform(1600));
    }

    #[test]
    fn removing_last_stage_is_rejected() {
        let mut profile = profile_with(&[800], 0);
        assert!(remove_level(&mut profile, 0).is_err());
        assert_eq!(profile.dpi_levels, vec![DpiLevel::uniform(800)]);
    }

    #[test]
    fn adding_respects_format_maximum() {
        let mut full = profile_with(&[400, 800, 1600, 3200, 6400], 0);
        assert!(add_level(&mut full, DpiLevel::uniform(12800)).is_err());
        let mut small = profile_with(&[800], 0);
        add_level(&mut small, DpiLevel::uniform(1600)).unwrap();
        assert_eq!(small.dpi_levels.len(), 2);
    }

    #[test]
    fn reset_repopulates_factory_ladder_and_clamps_active() {
        let mut profile = profile_with(&[100], 4);
        reset_levels(&mut profile, DpiRange::new(100, 3200, 50)).unwrap();
        assert_eq!(
            profile
                .dpi_levels
                .iter()
                .map(|level| level.x)
                .collect::<Vec<_>>(),
            vec![400, 800, 1600, 3200]
        );
        assert_eq!(profile.active_dpi, 3);
    }

    #[test]
    fn reset_uses_full_factory_ladder_for_default_range() {
        let mut profile = profile_with(&[800], 0);
        reset_levels(&mut profile, DpiRange::default()).unwrap();
        assert_eq!(
            profile
                .dpi_levels
                .iter()
                .map(|level| level.x)
                .collect::<Vec<_>>(),
            vec![400, 800, 1600, 3200, 6400]
        );
        assert_eq!(profile.active_dpi, 0);
    }

    #[test]
    fn next_level_doubles_and_clamps_to_range() {
        let range = DpiRange::new(100, 3200, 50);
        assert_eq!(
            next_level(range, &[DpiLevel::uniform(1600)]),
            DpiLevel::uniform(3200)
        );
        assert_eq!(
            next_level(range, &[DpiLevel::uniform(3200)]),
            DpiLevel::uniform(3200)
        );
    }
}
