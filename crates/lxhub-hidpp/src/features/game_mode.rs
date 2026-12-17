//! HID++ 2.0 feature 0x4522 – GameMode.
//!
//! Toggles the gaming lock that blocks the Windows/Menu keys while playing.
//! Functions: 0 `getGameMode()` -> byte 0 = current state (0/1), byte 1 =
//! default state (0/1), byte 2 = game mode capabilities; 1 `setGameMode(state)`
//! -> byte 0 = 0/1.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x4522;

const FN_GET_GAME_MODE: u8 = 0x00;
const FN_SET_GAME_MODE: u8 = 0x01;

/// Reply of `getGameMode()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameModeState {
    pub enabled: bool,
    pub default_enabled: bool,
}

/// Handler namespace for feature 0x4522.
pub struct GameMode;

impl GameMode {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getGameMode()`.
    pub fn get<T: Transport>(client: &mut HidppClient<T>) -> Result<GameModeState, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_GAME_MODE, &[])?;
        let params = reply.params();
        require_params(params, 2, "GameMode.getGameMode")?;
        Ok(GameModeState {
            enabled: params[0] != 0,
            default_enabled: params[1] != 0,
        })
    }

    /// `setGameMode(state)`.
    pub fn set<T: Transport>(client: &mut HidppClient<T>, enabled: bool) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_GAME_MODE, &[u8::from(enabled)])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, 8);
        client
    }

    #[test]
    fn parses_current_and_default_state() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_GAME_MODE => req.reply(&[1, 0, 0]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let state = GameMode::get(&mut client).unwrap();
        assert!(state.enabled);
        assert!(!state.default_enabled);
    }

    #[test]
    fn set_game_mode_writes_enabled_flag() {
        let mut client = client(|req| req.reply(&[]));
        GameMode::set(&mut client, true).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_SET_GAME_MODE);
        assert_eq!(request.params()[0], 1);
        GameMode::set(&mut client, false).unwrap();
        assert_eq!(client.transport().last_written().unwrap().params()[0], 0);
    }

}
