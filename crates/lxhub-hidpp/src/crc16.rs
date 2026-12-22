//! CRC-16/CCITT-FALSE used to protect Logitech onboard memory sectors.
//!
//! Parameters: polynomial `0x1021`, initial value `0xFFFF`, MSB-first, no input
//! or output reflection, no final XOR. Check value for `"123456789"` is `0x29B1`.
//! Per sector the 16-bit CRC is appended as the final two bytes, big-endian.

use crate::error::HidppError;

pub const CRC16_POLY: u16 = 0x1021;
pub const CRC16_INIT: u16 = 0xFFFF;

/// Computes CRC-16/CCITT-FALSE over `data`.
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc = CRC16_INIT;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ CRC16_POLY;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Appends the big-endian CRC-16 of `buf` to the end of `buf`.
pub fn append_crc16(buf: &mut Vec<u8>) -> u16 {
    let crc = crc16_ccitt_false(buf);
    buf.extend_from_slice(&crc.to_be_bytes());
    crc
}

/// Verifies a buffer whose final two bytes are a big-endian CRC-16.
pub fn verify_crc16(buf: &[u8]) -> Result<(), HidppError> {
    if buf.len() < 2 {
        return Err(HidppError::InvalidData(
            "buffer too short to carry a CRC-16".into(),
        ));
    }
    let split = buf.len() - 2;
    let expected = u16::from_be_bytes([buf[split], buf[split + 1]]);
    let actual = crc16_ccitt_false(&buf[..split]);
    if expected == actual {
        Ok(())
    } else {
        Err(HidppError::Crc { expected, actual })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_value_matches_ccitt_false() {
        assert_eq!(crc16_ccitt_false(b"123456789"), 0x29B1);
    }

    #[test]
    fn empty_input_is_init_value() {
        assert_eq!(crc16_ccitt_false(&[]), CRC16_INIT);
    }

    #[test]
    fn append_and_verify_round_trip() {
        let mut buf = vec![1u8, 2, 3, 4, 5];
        let crc = append_crc16(&mut buf);
        assert_eq!(buf.len(), 7);
        assert_eq!(&buf[5..], &crc.to_be_bytes());
        assert!(verify_crc16(&buf).is_ok());
    }

    #[test]
    fn corrupted_payload_reports_crc_error() {
        let mut buf = vec![0xAAu8; 32];
        append_crc16(&mut buf);
        buf[7] ^= 0x01;
        match verify_crc16(&buf) {
            Err(HidppError::Crc { expected, actual }) => assert_ne!(expected, actual),
            other => panic!("expected CRC error, got {other:?}"),
        }
    }

    #[test]
    fn short_buffer_is_rejected() {
        assert!(matches!(
            verify_crc16(&[1]),
            Err(HidppError::InvalidData(_))
        ));
    }
}
