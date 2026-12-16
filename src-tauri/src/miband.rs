//! miband.rs - Huami (Mi Band / Amazfit) protocol, without Bluetooth I/O.
//!
//! Ported from the old web app's src/miband.js. Each authenticator takes what
//! the band notifies and returns what to write back, so the handshake can be
//! unit tested (the tests also play the band's side).
//!
//! UUIDs
//!   SERVICE_MIBAND1 / SERVICE_MIBAND2   0xFEE0 (advertised) / 0xFEE1
//!   CHAR_AUTH                           Mi Band 4/5 auth
//!   CHAR_CHUNKED_WRITE / _READ          Mi Band 6 "chunked 2021" transport
//!   CHAR_HR_MEASURE / CHAR_HR_CONTROL   0x2A37 / 0x2A39
//!   uuid16 / huami                      build standard / Huami base UUIDs
//!
//! Heart rate commands
//!   HR_STOP_MANUAL, HR_STOP_CONTINUOUS, HR_START_CONTINUOUS
//!   HR_PING   must be sent every ~12 s or the band stops measuring
//!
//! Functions
//!   parse_auth_key(text)   32 hex chars (optional 0x) -> 16 bytes
//!   parse_heart_rate(v)    bpm from a 0x2A37 value (u8 or u16 format)
//!   chunked_packets(kind, handle, data)
//!                          splits data into chunked-2021 writes
//!                          (MTU 23: 11-byte header first, then 5-byte headers)
//!
//! AuthStep   Wait | Write(char, values) | Authenticated | Failed(message)
//!
//! LegacyAuth (Mi Band 4/5)
//!   write [2,0] -> band sends 10 02 01 + challenge
//!   -> reply [3,0] + AES(key, challenge) -> 10 03 01 ok, 10 03 xx rejected
//!
//! ChunkedAuth (Mi Band 6)
//!   start: send our ECDH public key (04 02 00 02 + key)
//!   band replies 10 04 01 + random(16) + its public key(48), over several packets
//!   session key = shared[8..24] xor auth key
//!   reply 05 + AES(key, random) + AES(session, random) -> 10 05 01 ok
//!   session_key is kept for later encrypted traffic (not needed for heart rate)

use uuid::Uuid;

use crate::crypto::{aes128_encrypt_block, KeyPair, ECC_PUB_KEY_SIZE};

const fn uuid16(short: u16) -> Uuid {
    Uuid::from_u128(((short as u128) << 96) | 0x0000_0000_0000_1000_8000_0080_5f9b_34fb)
}

const fn huami(short: u16) -> Uuid {
    Uuid::from_u128(((short as u128) << 96) | 0x0000_0000_0000_3512_2118_0009_af10_0700)
}

pub const SERVICE_MIBAND1: Uuid = uuid16(0xfee0);
pub const SERVICE_MIBAND2: Uuid = uuid16(0xfee1);

pub const CHAR_AUTH: Uuid = huami(0x0009);
pub const CHAR_CHUNKED_WRITE: Uuid = huami(0x0016);
pub const CHAR_CHUNKED_READ: Uuid = huami(0x0017);
pub const CHAR_HR_MEASURE: Uuid = uuid16(0x2a37);
pub const CHAR_HR_CONTROL: Uuid = uuid16(0x2a39);

pub const HR_STOP_MANUAL: [u8; 3] = [0x15, 0x02, 0x00];
pub const HR_STOP_CONTINUOUS: [u8; 3] = [0x15, 0x01, 0x00];
pub const HR_START_CONTINUOUS: [u8; 3] = [0x15, 0x01, 0x01];
pub const HR_PING: [u8; 1] = [0x16];

pub fn parse_auth_key(text: &str) -> Result<[u8; 16], String> {
    let t = text.trim();
    let t = t.strip_prefix("0x").unwrap_or(t);
    let bytes = hex::decode(t).map_err(|_| "Auth key must be 32 hex characters (0-9, a-f).".to_string())?;
    bytes.try_into().map_err(|_| "Auth key must be exactly 32 hex characters.".to_string())
}

pub fn parse_heart_rate(value: &[u8]) -> Option<u16> {
    let flags = *value.first()?;
    if flags & 0x01 == 0 {
        value.get(1).map(|&b| b as u16)
    } else {
        Some(u16::from_le_bytes([*value.get(1)?, *value.get(2)?]))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AuthStep {
    Wait,
    Write(Uuid, Vec<Vec<u8>>),
    Authenticated,
    Failed(String),
}

pub struct LegacyAuth {
    key: [u8; 16],
}

impl LegacyAuth {
    pub fn new(key: [u8; 16]) -> Self {
        LegacyAuth { key }
    }

    pub fn start(&self) -> (Uuid, Vec<u8>) {
        (CHAR_AUTH, vec![0x02, 0x00])
    }

    pub fn on_notify(&mut self, uuid: Uuid, value: &[u8]) -> AuthStep {
        if uuid != CHAR_AUTH || value.len() < 3 || value[0] != 0x10 {
            return AuthStep::Wait;
        }
        match (value[1], value[2]) {
            (0x02, 0x01) => {
                let Ok(challenge) = <[u8; 16]>::try_from(&value[3..]) else {
                    return AuthStep::Failed("Unexpected challenge length from the band.".into());
                };
                let mut reply = vec![0x03, 0x00];
                reply.extend_from_slice(&aes128_encrypt_block(&self.key, &challenge));
                AuthStep::Write(CHAR_AUTH, vec![reply])
            }
            (0x03, 0x01) => AuthStep::Authenticated,
            (0x03, _) => AuthStep::Failed("The band rejected the auth key.".into()),
            (0x02, code) => AuthStep::Failed(format!("The band refused authentication (code {code}).")),
            _ => AuthStep::Wait,
        }
    }
}

const CHUNKED2021_ENDPOINT_AUTH: u16 = 0x82;
const MTU: usize = 23;

pub fn chunked_packets(kind: u16, handle: u8, data: &[u8]) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    let mut remaining = data.len();
    let mut count: u8 = 0;
    let mut header = 11;
    while remaining > 0 {
        let max_chunk = MTU - 3 - header;
        let n = remaining.min(max_chunk);
        let mut chunk = vec![0u8; header + n];
        let mut flags = 0u8;
        if count == 0 {
            flags |= 0x01;
            chunk[5..9].copy_from_slice(&(data.len() as u32).to_le_bytes());
            chunk[9..11].copy_from_slice(&kind.to_le_bytes());
        }
        if remaining <= max_chunk {
            flags |= 0x06;
        }
        chunk[0] = 0x03;
        chunk[1] = flags;
        chunk[2] = 0;
        chunk[3] = handle;
        chunk[4] = count;
        let start = data.len() - remaining;
        chunk[header..].copy_from_slice(&data[start..start + n]);
        packets.push(chunk);
        remaining -= n;
        header = 5;
        count = count.wrapping_add(1);
    }
    packets
}

pub struct ChunkedAuth {
    key: [u8; 16],
    keys: KeyPair,
    handle: u8,
    buffer: Vec<u8>,
    expected: usize,
    last_seq: u8,
    pub session_key: Option<[u8; 16]>,
}

impl ChunkedAuth {
    pub fn new(key: [u8; 16]) -> anyhow::Result<Self> {
        Ok(Self::with_keys(key, KeyPair::generate()?))
    }

    fn with_keys(key: [u8; 16], keys: KeyPair) -> Self {
        ChunkedAuth { key, keys, handle: 0, buffer: Vec::new(), expected: 0, last_seq: 0, session_key: None }
    }

    fn next_handle(&mut self) -> u8 {
        let h = self.handle;
        self.handle = self.handle.wrapping_add(1);
        h
    }

    pub fn start(&mut self) -> (Uuid, Vec<Vec<u8>>) {
        let mut cmd = vec![0x04, 0x02, 0x00, 0x02];
        cmd.extend_from_slice(&self.keys.public);
        let handle = self.next_handle();
        (CHAR_CHUNKED_READ, chunked_packets(CHUNKED2021_ENDPOINT_AUTH, handle, &cmd))
    }

    pub fn on_notify(&mut self, uuid: Uuid, v: &[u8]) -> AuthStep {
        if uuid != CHAR_CHUNKED_READ || v.len() < 5 || v[0] != 0x03 {
            return AuthStep::Wait;
        }
        let seq = v[4];
        let is_auth = v.len() >= 14 && v[9] == 0x82 && v[10] == 0x00 && v[11] == 0x10;
        let header;
        if seq == 0 && is_auth && v[12] == 0x04 {
            if v[13] != 0x01 {
                return AuthStep::Failed(format!("The band refused authentication (code {}).", v[13]));
            }
            header = 14;
            self.buffer.clear();
            self.expected = (u32::from_le_bytes([v[5], v[6], v[7], v[8]]) as usize).saturating_sub(3);
        } else if seq == 0 && is_auth && v[12] == 0x05 {
            return if v[13] == 0x01 {
                AuthStep::Authenticated
            } else {
                AuthStep::Failed("The band rejected the auth key.".into())
            };
        } else if seq > 0 && self.expected > 0 {
            if seq != self.last_seq.wrapping_add(1) {
                return AuthStep::Failed("Lost part of the band's reply; try again.".into());
            }
            header = 5;
        } else {
            return AuthStep::Wait;
        }

        self.buffer.extend_from_slice(&v[header..]);
        self.last_seq = seq;
        if self.buffer.len() < self.expected {
            return AuthStep::Wait;
        }
        if self.buffer.len() < 16 + ECC_PUB_KEY_SIZE {
            return AuthStep::Failed("The band's reply was too short.".into());
        }

        let random: [u8; 16] = self.buffer[..16].try_into().unwrap();
        let band_public: [u8; ECC_PUB_KEY_SIZE] = self.buffer[16..16 + ECC_PUB_KEY_SIZE].try_into().unwrap();
        self.expected = 0;
        let Some(shared) = self.keys.shared_secret(&band_public) else {
            return AuthStep::Failed("The band sent an invalid public key.".into());
        };
        let mut session = [0u8; 16];
        for i in 0..16 {
            session[i] = shared[i + 8] ^ self.key[i];
        }
        self.session_key = Some(session);

        let mut cmd = Vec::with_capacity(33);
        cmd.push(0x05);
        cmd.extend_from_slice(&aes128_encrypt_block(&self.key, &random));
        cmd.extend_from_slice(&aes128_encrypt_block(&session, &random));
        let handle = self.next_handle();
        AuthStep::Write(CHAR_CHUNKED_WRITE, chunked_packets(CHUNKED2021_ENDPOINT_AUTH, handle, &cmd))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 16] = [
        0x94, 0x35, 0x9d, 0x5b, 0x8b, 0x09, 0x2e, 0x12, 0x86, 0xa4, 0x3c, 0xfb, 0x62, 0xee, 0x79, 0x23,
    ];

    #[test]
    fn auth_key_parsing() {
        assert_eq!(parse_auth_key("94359d5b8b092e1286a43cfb62ee7923").unwrap(), KEY);
        assert_eq!(parse_auth_key(" 0x94359D5B8B092E1286A43CFB62EE7923 ").unwrap(), KEY);
        assert!(parse_auth_key("94359d5b8b092e1286a43cfb62ee792").is_err());
        assert!(parse_auth_key("zz359d5b8b092e1286a43cfb62ee7923").is_err());
    }

    #[test]
    fn heart_rate_parsing() {
        assert_eq!(parse_heart_rate(&[0x00, 72]), Some(72));
        assert_eq!(parse_heart_rate(&[0x01, 0x2c, 0x01]), Some(300));
        assert_eq!(parse_heart_rate(&[0x00]), None);
        assert_eq!(parse_heart_rate(&[]), None);
    }

    #[test]
    fn chunking_round_trip() {
        let data: Vec<u8> = (0..52).collect();
        let packets = chunked_packets(0x82, 7, &data);
        assert_eq!(packets[0][..11], [0x03, 0x01, 0x00, 7, 0, 52, 0, 0, 0, 0x82, 0x00]);
        assert!(packets.iter().all(|p| p.len() <= MTU - 3));
        assert_eq!(packets.last().unwrap()[1] & 0x06, 0x06);
        let mut joined = packets[0][11..].to_vec();
        for (i, p) in packets[1..].iter().enumerate() {
            assert_eq!(p[4] as usize, i + 1);
            joined.extend_from_slice(&p[5..]);
        }
        assert_eq!(joined, data);
    }

    #[test]
    fn legacy_handshake() {
        let mut auth = LegacyAuth::new(KEY);
        assert_eq!(auth.start(), (CHAR_AUTH, vec![0x02, 0x00]));
        let challenge = [0xabu8; 16];
        let mut msg = vec![0x10, 0x02, 0x01];
        msg.extend_from_slice(&challenge);
        let mut expected = vec![0x03, 0x00];
        expected.extend_from_slice(&aes128_encrypt_block(&KEY, &challenge));
        assert_eq!(auth.on_notify(CHAR_AUTH, &msg), AuthStep::Write(CHAR_AUTH, vec![expected]));
        assert_eq!(auth.on_notify(CHAR_AUTH, &[0x10, 0x03, 0x01]), AuthStep::Authenticated);
        assert!(matches!(auth.on_notify(CHAR_AUTH, &[0x10, 0x03, 0x08]), AuthStep::Failed(_)));
    }

    #[test]
    fn chunked_handshake_against_simulated_band() {
        let mut auth = ChunkedAuth::new(KEY).unwrap();
        let (sub, first) = auth.start();
        assert_eq!(sub, CHAR_CHUNKED_READ);

        let mut ours = first[0][11..].to_vec();
        for p in &first[1..] {
            ours.extend_from_slice(&p[5..]);
        }
        assert_eq!(ours[..4], [0x04, 0x02, 0x00, 0x02]);
        let our_public: [u8; 48] = ours[4..].try_into().unwrap();

        let band = KeyPair::generate().unwrap();
        let random = [0x5au8; 16];
        let mut reply = vec![0x10, 0x04, 0x01];
        reply.extend_from_slice(&random);
        reply.extend_from_slice(&band.public);
        let packets = chunked_packets(0x82, 0, &reply);
        let mut step = AuthStep::Wait;
        for p in &packets {
            step = auth.on_notify(CHAR_CHUNKED_READ, p);
        }
        let AuthStep::Write(target, writes) = step else { panic!("expected write, got {step:?}") };
        assert_eq!(target, CHAR_CHUNKED_WRITE);

        let mut answer = writes[0][11..].to_vec();
        for p in &writes[1..] {
            answer.extend_from_slice(&p[5..]);
        }
        let shared = band.shared_secret(&our_public).unwrap();
        let mut session = [0u8; 16];
        for i in 0..16 {
            session[i] = shared[i + 8] ^ KEY[i];
        }
        assert_eq!(answer[0], 0x05);
        assert_eq!(answer[1..17], aes128_encrypt_block(&KEY, &random));
        assert_eq!(answer[17..33], aes128_encrypt_block(&session, &random));
        assert_eq!(auth.session_key, Some(session));

        let ok = [0x03, 0x07, 0x00, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x82, 0x00, 0x10, 0x05, 0x01];
        assert_eq!(auth.on_notify(CHAR_CHUNKED_READ, &ok), AuthStep::Authenticated);
        let mut bad = ok;
        bad[13] = 0x02;
        assert!(matches!(auth.on_notify(CHAR_CHUNKED_READ, &bad), AuthStep::Failed(_)));
    }
}
