use aes_gcm::{
    Aes128Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use anyhow::{Result, anyhow, bail};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

const LABEL_HS: &[u8] = b"manjuu/gate-handshake/v3";
const LABEL_C2S: &[u8] = b"manjuu/gate/v3/c2s";
const LABEL_S2C: &[u8] = b"manjuu/gate/v3/s2c";

pub type Key20 = [u8; 20];

#[derive(Clone, Debug)]
pub struct DirectionKeys {
    pub c2s: Key20,
    pub s2c: Key20,
}

#[derive(Clone, Debug)]
pub struct SessionKeys {
    pub cli: DirectionKeys,
    pub srv: DirectionKeys,
}

pub fn derive(
    shared_cli: &[u8; 32],
    shared_srv: &[u8; 32],
    our_pub: &[u8; 32],
    client_pub: &[u8; 32],
    server_pub: &[u8; 32],
) -> SessionKeys {
    let cli_salt = salt_v4(our_pub, client_pub);
    let srv_salt = salt_v4(server_pub, our_pub);
    SessionKeys {
        cli: DirectionKeys {
            c2s: expand(&prk(&cli_salt, shared_cli), LABEL_C2S),
            s2c: expand(&prk(&cli_salt, shared_cli), LABEL_S2C),
        },
        srv: DirectionKeys {
            c2s: expand(&prk(&srv_salt, shared_srv), LABEL_C2S),
            s2c: expand(&prk(&srv_salt, shared_srv), LABEL_S2C),
        },
    }
}

fn salt_v4(pk_a: &[u8; 32], pk_b: &[u8; 32]) -> Vec<u8> {
    let mut salt = Vec::with_capacity(2 + LABEL_HS.len() + 4 + 64);
    salt.extend_from_slice(b"\x00\x18");
    salt.extend_from_slice(LABEL_HS);
    salt.extend_from_slice(b"\x00\x00\x00\x03");
    salt.extend_from_slice(pk_b);
    salt.extend_from_slice(pk_a);
    salt
}

fn prk(salt: &[u8], shared: &[u8; 32]) -> [u8; 32] {
    let salt_hash = Sha256::digest(salt);
    hmac_sha256(&salt_hash, shared)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn expand(prk: &[u8; 32], info: &[u8]) -> Key20 {
    let mut out = Vec::with_capacity(20);
    let mut block = Vec::new();
    let mut counter = 1u8;
    while out.len() < 20 {
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(prk).expect("HMAC accepts any key length");
        mac.update(&block);
        mac.update(info);
        mac.update(&[counter]);
        block = mac.finalize().into_bytes().to_vec();
        out.extend_from_slice(&block);
        counter = counter.wrapping_add(1);
    }
    let mut key = [0u8; 20];
    key.copy_from_slice(&out[..20]);
    key
}

#[derive(Clone, Debug)]
pub struct GcmFrame {
    pub header: [u8; 25],
    pub seq: u64,
    pub ciphertext: Vec<u8>,
    pub tag: [u8; 16],
}

impl GcmFrame {
    pub fn split(raw: &[u8]) -> Option<Self> {
        if raw.len() < 25 + 8 + 16 {
            return None;
        }
        let body = &raw[25..];
        let seq = u64::from_be_bytes(body[..8].try_into().ok()?);
        let ciphertext = body[8..body.len() - 16].to_vec();
        let tag: [u8; 16] = body[body.len() - 16..].try_into().ok()?;
        let mut header = [0u8; 25];
        header.copy_from_slice(&raw[..25]);
        Some(Self {
            header,
            seq,
            ciphertext,
            tag,
        })
    }

    fn nonce(&self, okm: &Key20) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&okm[16..20]);
        nonce[4..].copy_from_slice(&self.seq.to_be_bytes());
        nonce
    }

    fn aad(&self) -> Vec<u8> {
        let mut aad = Vec::with_capacity(33);
        aad.extend_from_slice(&self.header);
        aad.extend_from_slice(&self.seq.to_be_bytes());
        aad
    }
}

pub fn decrypt(okm: &Key20, frame: &GcmFrame) -> Result<Vec<u8>> {
    let cipher = Aes128Gcm::new_from_slice(&okm[..16]).map_err(|_| anyhow!("AES key"))?;
    let nonce = frame.nonce(okm);
    let mut payload = frame.ciphertext.clone();
    payload.extend_from_slice(&frame.tag);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &payload,
                aad: &frame.aad(),
            },
        )
        .map_err(|_| anyhow!("AES-GCM tag mismatch"))
}

pub fn encrypt(okm: &Key20, header: &[u8; 25], seq: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher = Aes128Gcm::new_from_slice(&okm[..16]).map_err(|_| anyhow!("AES key"))?;
    let mut frame = GcmFrame {
        header: *header,
        seq,
        ciphertext: Vec::new(),
        tag: [0; 16],
    };
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&okm[16..20]);
    nonce[4..].copy_from_slice(&seq.to_be_bytes());
    let aad = frame.aad();
    let sealed = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| anyhow!("AES-GCM encrypt"))?;
    if sealed.len() < 16 {
        bail!("AES-GCM produced a short frame");
    }
    let split = sealed.len() - 16;
    frame.ciphertext = sealed[..split].to_vec();
    frame.tag.copy_from_slice(&sealed[split..]);
    let mut out = Vec::with_capacity(25 + 8 + frame.ciphertext.len() + 16);
    out.extend_from_slice(header);
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&frame.ciphertext);
    out.extend_from_slice(&frame.tag);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gcm_round_trip() {
        let okm = [7u8; 20];
        let header = [0u8; 25];
        let raw = encrypt(&okm, &header, 42, b"hello").unwrap();
        let frame = GcmFrame::split(&raw).unwrap();
        assert_eq!(frame.seq, 42);
        assert_eq!(decrypt(&okm, &frame).unwrap(), b"hello");
    }

    #[test]
    fn matches_reference_gcm_vector() {
        let okm: [u8; 20] = std::array::from_fn(|i| i as u8);
        let header: [u8; 25] = hex::decode("00000031042a94000000000007000000090001020304050607")
            .unwrap()
            .try_into()
            .unwrap();
        let expected = "00000031042a940000000000070000000900010203040506070000000000000007682fbd08b4a60f8717e419f859d53a67950d5c29d9";
        let raw = encrypt(&okm, &header, 7, b"hello").unwrap();
        assert_eq!(hex::encode(&raw), expected);
        let frame = GcmFrame::split(&raw).unwrap();
        assert_eq!(decrypt(&okm, &frame).unwrap(), b"hello");
    }

    #[test]
    fn matches_reference_derived_keys() {
        use x25519_dalek::{PublicKey, StaticSecret};

        let our_secret = StaticSecret::from(std::array::from_fn(|i| i as u8));
        let client_secret = StaticSecret::from(std::array::from_fn(|i| (i + 32) as u8));
        let server_secret = StaticSecret::from(std::array::from_fn(|i| (i + 64) as u8));
        let our_public = PublicKey::from(&our_secret);
        let client_public = PublicKey::from(&client_secret);
        let server_public = PublicKey::from(&server_secret);
        let shared_cli = our_secret.diffie_hellman(&client_public).to_bytes();
        let shared_srv = our_secret.diffie_hellman(&server_public).to_bytes();
        let keys = derive(
            &shared_cli,
            &shared_srv,
            our_public.as_bytes(),
            client_public.as_bytes(),
            server_public.as_bytes(),
        );
        assert_eq!(
            hex::encode(keys.cli.c2s),
            "a3a1a8d303434d0cf7401e45843502eac3f19f0c"
        );
        assert_eq!(
            hex::encode(keys.cli.s2c),
            "630f6c8927036e40ac5215d2d9b3e38afebce5fd"
        );
        assert_eq!(
            hex::encode(keys.srv.c2s),
            "36e920d4d7309dd73376a2891100b3030a16c2bb"
        );
        assert_eq!(
            hex::encode(keys.srv.s2c),
            "a9591cc29513f6944a70af3127ac071b18cfb409"
        );
    }
}
