use std::path::PathBuf;

use lxhub_audio::EqProfileStore;
use lxhub_audio::profiles::builtin_profiles;
use lxhub_core::EqPreset;

fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("lxhub-profiles-test-{}-{name}", std::process::id()))
        .join("profiles")
        .join("audio-0aaa-eq.json")
}

#[test]
fn new_store_holds_read_only_builtins_with_flat_active() {
    let store = EqProfileStore::new(5);
    let ids: Vec<&str> = store.profiles().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["flat", "fps", "bass", "voice"]);
    assert!(store.profiles().iter().all(|p| p.is_builtin));
    assert_eq!(store.active_id(), "flat");
    assert_eq!(store.active_profile().unwrap().bands, vec![0, 0, 0, 0, 0]);
    assert_eq!(
        store.profile("bass").unwrap().bands,
        EqPreset::Bass.gains(5)
    );
    let summaries = store.summaries();
    assert!(summaries[0].is_builtin && summaries[0].is_active);
    assert!(summaries[1].is_builtin && !summaries[1].is_active);
    assert_eq!(summaries.iter().filter(|s| s.is_active).count(), 1);
}

#[test]
fn create_profile_clamps_bands_and_generates_unique_ids() {
    let mut store = EqProfileStore::new(5);
    let first = store.create_profile("My Game", &[13, -13, 3]).unwrap();
    assert_eq!(first.id, "custom-my-game");
    assert_eq!(first.bands, vec![12, -12, 3, 0, 0]);
    assert!(!first.is_builtin);
    assert_eq!(store.active_id(), "custom-my-game");

    let second = store.create_profile("My Game", &[1, 1, 1, 1, 1]).unwrap();
    assert_eq!(second.id, "custom-my-game-2");
    assert_eq!(store.profiles().len(), 6);

    assert!(store.create_profile("   ", &[]).is_err());
}

#[test]
fn custom_profiles_persist_and_reload_with_factory_builtins() {
    let path = temp_file("roundtrip");
    let mut store = EqProfileStore::new(10);
    let saved = store.create_profile("Late Night", &[1, 2, 3]).unwrap();
    store.set_metadata(&saved.id, Some(40), Some(75), Some(15));
    store.save_file(&path).unwrap();

    let reloaded = EqProfileStore::load_file(&path, 10).unwrap();
    assert_eq!(reloaded.active_id(), "custom-late-night");
    assert_eq!(reloaded.profiles().len(), 5);
    let custom = reloaded.profile("custom-late-night").unwrap();
    assert_eq!(custom.name, "Late Night");
    assert!(!custom.is_builtin);
    assert_eq!(custom.bands, vec![1, 2, 3, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(custom.sidetone, Some(40));
    assert_eq!(custom.mic_gain, Some(75));
    assert_eq!(custom.auto_sleep, Some(15));
    // Built-ins are re-synthesized from EqPreset, never read from user data.
    for preset in [
        EqPreset::Flat,
        EqPreset::Fps,
        EqPreset::Bass,
        EqPreset::Voice,
    ] {
        assert_eq!(
            reloaded.profile(preset.as_str()).unwrap().bands,
            preset.gains(10)
        );
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

#[test]
fn save_profile_overwrites_same_named_custom_only() {
    let mut store = EqProfileStore::new(5);
    let created = store.save_profile("Focus", &[1, 0, 0, 7, 0]).unwrap();
    let updated = store.save_profile("focus", &[2, 2, 2, 2, 2]).unwrap();
    assert_eq!(created.id, updated.id);
    assert_eq!(updated.bands, vec![2, 2, 2, 2, 2]);
    assert_eq!(
        store
            .profiles()
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case("focus"))
            .count(),
        1
    );
    // A custom profile named like a built-in never overwrites the factory preset.
    let duplicate = store.save_profile("Bass", &[4, 4, 4, 4, 4]).unwrap();
    assert!(!duplicate.is_builtin);
    assert_ne!(duplicate.id, "bass");
    assert_eq!(
        store.profile("bass").unwrap().bands,
        EqPreset::Bass.gains(5)
    );
}

#[test]
fn rename_and_update_custom_rejects_builtins_and_unknowns() {
    let mut store = EqProfileStore::new(5);
    let created = store.create_profile("Old", &[0, 1, 0, 0, 0]).unwrap();
    let updated = store
        .rename_or_update_profile(&created.id, "New", &[5, 4, 3, 2, 1])
        .unwrap();
    assert_eq!(updated.name, "New");
    assert_eq!(updated.bands, vec![5, 4, 3, 2, 1]);

    for id in ["flat", "fps", "bass", "voice"] {
        let err = store
            .rename_or_update_profile(id, "Hacked", &[9, 9, 9, 9, 9])
            .unwrap_err();
        assert!(err.to_string().contains("read-only"), "{err}");
    }
    assert!(store.rename_or_update_profile("missing", "X", &[]).is_err());
    assert!(
        store
            .rename_or_update_profile(&created.id, " ", &[])
            .is_err()
    );
}

#[test]
fn delete_rejects_builtins_and_removes_custom_profiles() {
    let mut store = EqProfileStore::new(5);
    for id in ["flat", "fps", "bass", "voice"] {
        let err = store.delete_profile(id).unwrap_err();
        assert!(err.to_string().contains("built-in"), "{err}");
    }
    let custom = store.create_profile("Temp", &[1, 2, 3, 4, 5]).unwrap();
    store.delete_profile(&custom.id).unwrap();
    assert!(store.profile(&custom.id).is_none());
    assert_eq!(store.profiles().len(), 4);
    // Deleting the active custom falls back to the flat built-in.
    let active = store.create_profile("Active", &[0, 0, 0, 0, 1]).unwrap();
    store.delete_profile(&active.id).unwrap();
    assert_eq!(store.active_id(), "flat");
    assert!(store.delete_profile("missing").is_err());
}

#[test]
fn reset_restores_factory_curve_and_flattens_custom() {
    let mut store = EqProfileStore::new(10);
    store.set_active("bass").unwrap();
    let reset = store.reset_profile("bass").unwrap();
    assert_eq!(reset.bands, EqPreset::Bass.gains(10));
    assert_eq!(store.active_id(), "bass");
    assert_eq!(reset.bands, vec![5, 4, 2, 1, 0, 0, 0, 0, 0, 0]);

    let custom = store
        .create_profile("Sculpted", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
        .unwrap();
    let reset_custom = store.reset_profile(&custom.id).unwrap();
    assert_eq!(reset_custom.bands, vec![0; 10]);
    assert_eq!(store.active_id(), &custom.id);
    assert_eq!(store.profile(&custom.id).unwrap().bands, vec![0; 10]);
    assert!(store.reset_profile("missing").is_err());
}

#[test]
fn restore_defaults_clears_customs_and_keeps_exact_factory_curves() {
    let mut store = EqProfileStore::new(5);
    store.create_profile("One", &[1, 1, 1, 1, 1]).unwrap();
    store.save_profile("Two", &[2, 2, 2, 2, 2]).unwrap();
    store.restore_defaults();
    let ids: Vec<&str> = store.profiles().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["flat", "fps", "bass", "voice"]);
    assert_eq!(store.active_id(), "flat");
    for preset in [
        EqPreset::Flat,
        EqPreset::Fps,
        EqPreset::Bass,
        EqPreset::Voice,
    ] {
        assert_eq!(
            store.profile(preset.as_str()).unwrap().bands,
            preset.gains(5)
        );
    }
    assert_eq!(builtin_profiles(5).len(), store.profiles().len());
}

#[test]
fn load_missing_file_yields_defaults() {
    let path = temp_file("missing");
    let store = EqProfileStore::load_file(&path, 5).unwrap();
    assert_eq!(store.profiles().len(), 4);
    assert_eq!(store.active_id(), "flat");
}
