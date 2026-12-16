//! crypto.rs - cryptography for the Huami (Mi Band) authentication.
//!
//! AES-128 on one 16-byte block (the old app used aes-js CBC with a zero IV on
//! one block, which equals ECB).
//! ECDH on sect163r2 (NIST B-163), ported from kokke/tiny-ECDH-c (the old
//! ecdh.wasm). Keys are little-endian u32 words, 24 bytes per coordinate.
//! Not constant-time, like the original; used only for the band handshake.
//!
//! Constants
//!   ECC_PRV_KEY_SIZE / ECC_PUB_KEY_SIZE  24 / 48 bytes
//!   CURVE_DEGREE, POLYNOMIAL             field GF(2^163), x^163+x^7+x^6+x^3+1
//!   COEFF_B, BASE_X, BASE_Y, BASE_ORDER  curve parameters (a = 1)
//!
//! Field elements (Elem = [u32; 6])
//!   get_bit, clr_bit, is_zero, is_one, degree (highest set bit + 1), lshift
//!   add (xor), mul (mod POLYNOMIAL), inv
//!
//! Point (x, y; all zero = point at infinity)
//!   double, add_assign, mul_scalar (double-and-add)
//!   on_curve  checks y^2 + xy = x^3 + x^2 + b
//!   from_bytes / to_bytes, elem_from_bytes / elem_to_bytes
//!
//! Public
//!   aes128_encrypt_block(key, block)
//!   KeyPair::from_random(bytes)  like ecdh_generate_keys: None if the bytes are
//!                                too small; clears the bits above the order
//!   KeyPair::generate()          from the OS random number generator
//!   KeyPair::shared_secret(pub)  None if pub is not a point on the curve
//!
//! Tests compare with vectors made by the original ecdh.wasm (tests/ecdh_vectors.json).

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use aes::Aes128;

pub const ECC_PRV_KEY_SIZE: usize = 24;
pub const ECC_PUB_KEY_SIZE: usize = 2 * ECC_PRV_KEY_SIZE;

pub fn aes128_encrypt_block(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut b = GenericArray::clone_from_slice(block);
    cipher.encrypt_block(&mut b);
    b.into()
}

const CURVE_DEGREE: u32 = 163;
const NWORDS: usize = 6;
const NBITS: u32 = (NWORDS as u32) * 32;

type Elem = [u32; NWORDS];

const POLYNOMIAL: Elem = [0x0000_00c9, 0, 0, 0, 0, 0x0000_0008];
const COEFF_B: Elem = [0x4a32_05fd, 0x512f_7874, 0x1481_eb10, 0xb8c9_53ca, 0x0a60_1907, 0x0000_0002];
const BASE_X: Elem = [0xe834_3e36, 0xd499_4637, 0xa099_1168, 0x86a2_d57e, 0xf0eb_a162, 0x0000_0003];
const BASE_Y: Elem = [0x7973_24f1, 0xb11c_5c0c, 0xa2cd_d545, 0x71a0_094f, 0xd51f_bc6c, 0x0000_0000];
const BASE_ORDER: Elem = [0xa423_4c33, 0x77e7_0c12, 0x0002_92fe, 0, 0, 0x0000_0004];

const ZERO: Elem = [0; NWORDS];

fn get_bit(x: &Elem, idx: u32) -> bool {
    (x[(idx / 32) as usize] >> (idx & 31)) & 1 == 1
}

fn clr_bit(x: &mut Elem, idx: u32) {
    x[(idx / 32) as usize] &= !(1u32 << (idx & 31));
}

fn is_zero(x: &Elem) -> bool {
    x.iter().all(|&w| w == 0)
}

fn degree(x: &Elem) -> i32 {
    for i in (0..NWORDS).rev() {
        if x[i] != 0 {
            return (i as i32) * 32 + (32 - x[i].leading_zeros() as i32);
        }
    }
    0
}

fn lshift(y: &Elem, nbits: u32) -> Elem {
    let nwords = (nbits / 32) as usize;
    let mut x = ZERO;
    for i in nwords..NWORDS {
        x[i] = y[i - nwords];
    }
    let n = nbits & 31;
    if n != 0 {
        for i in (1..NWORDS).rev() {
            x[i] = (x[i] << n) | (x[i - 1] >> (32 - n));
        }
        x[0] <<= n;
    }
    x
}

fn add(x: &Elem, y: &Elem) -> Elem {
    let mut z = ZERO;
    for i in 0..NWORDS {
        z[i] = x[i] ^ y[i];
    }
    z
}

fn is_one(x: &Elem) -> bool {
    x[0] == 1 && x[1..].iter().all(|&w| w == 0)
}

fn mul(x: &Elem, y: &Elem) -> Elem {
    let mut tmp = *x;
    let mut z = if get_bit(y, 0) { *x } else { ZERO };
    for i in 1..CURVE_DEGREE {
        tmp = lshift(&tmp, 1);
        if get_bit(&tmp, CURVE_DEGREE) {
            tmp = add(&tmp, &POLYNOMIAL);
        }
        if get_bit(y, i) {
            z = add(&z, &tmp);
        }
    }
    z
}

fn inv(x: &Elem) -> Elem {
    let mut u = *x;
    let mut v = POLYNOMIAL;
    let mut g = ZERO;
    let mut z = ZERO;
    z[0] = 1;
    while !is_one(&u) {
        let mut i = degree(&u) - degree(&v);
        if i < 0 {
            std::mem::swap(&mut u, &mut v);
            std::mem::swap(&mut g, &mut z);
            i = -i;
        }
        u = add(&u, &lshift(&v, i as u32));
        z = add(&z, &lshift(&g, i as u32));
    }
    z
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    x: Elem,
    y: Elem,
}

impl Point {
    const ZERO: Point = Point { x: ZERO, y: ZERO };

    fn is_zero(&self) -> bool {
        is_zero(&self.x) && is_zero(&self.y)
    }

    fn double(&mut self) {
        if is_zero(&self.x) {
            self.y = ZERO;
            return;
        }
        let mut l = mul(&inv(&self.x), &self.y);
        l = add(&l, &self.x);
        let mut y = mul(&self.x, &self.x);
        let mut x = mul(&l, &l);
        l[0] ^= 1;
        x = add(&x, &l);
        l = mul(&l, &x);
        y = add(&y, &l);
        self.x = x;
        self.y = y;
    }

    fn add_assign(&mut self, q: &Point) {
        if q.is_zero() {
            return;
        }
        if self.is_zero() {
            *self = *q;
            return;
        }
        if self.x == q.x {
            if self.y == q.y {
                self.double();
            } else {
                *self = Point::ZERO;
            }
            return;
        }
        let mut a = add(&self.y, &q.y);
        let b = add(&self.x, &q.x);
        let c = mul(&inv(&b), &a);
        let mut d = mul(&c, &c);
        d = add(&d, &c);
        d = add(&d, &b);
        d[0] ^= 1;
        let x1 = add(&self.x, &d);
        a = mul(&x1, &c);
        a = add(&a, &d);
        self.y = add(&self.y, &a);
        self.x = d;
    }

    fn mul_scalar(&self, exp: &Elem) -> Point {
        let mut acc = Point::ZERO;
        for i in (0..degree(exp)).rev() {
            acc.double();
            if get_bit(exp, i as u32) {
                acc.add_assign(self);
            }
        }
        acc
    }

    fn on_curve(&self) -> bool {
        let (x, y) = (&self.x, &self.y);
        let mut a = mul(x, x);
        let b = mul(&a, x);
        a = add(&a, &b);
        a = add(&a, &COEFF_B);
        let b = add(&mul(y, y), &mul(x, y));
        a == b
    }

    fn from_bytes(bytes: &[u8; ECC_PUB_KEY_SIZE]) -> Point {
        Point {
            x: elem_from_bytes(&bytes[..ECC_PRV_KEY_SIZE]),
            y: elem_from_bytes(&bytes[ECC_PRV_KEY_SIZE..]),
        }
    }

    fn to_bytes(self) -> [u8; ECC_PUB_KEY_SIZE] {
        let mut out = [0u8; ECC_PUB_KEY_SIZE];
        out[..ECC_PRV_KEY_SIZE].copy_from_slice(&elem_to_bytes(&self.x));
        out[ECC_PRV_KEY_SIZE..].copy_from_slice(&elem_to_bytes(&self.y));
        out
    }
}

fn elem_from_bytes(b: &[u8]) -> Elem {
    let mut e = ZERO;
    for (i, w) in e.iter_mut().enumerate() {
        *w = u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
    }
    e
}

fn elem_to_bytes(e: &Elem) -> [u8; ECC_PRV_KEY_SIZE] {
    let mut out = [0u8; ECC_PRV_KEY_SIZE];
    for (i, w) in e.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

pub struct KeyPair {
    private: Elem,
    pub public: [u8; ECC_PUB_KEY_SIZE],
}

impl KeyPair {
    pub fn from_random(bytes: &[u8; ECC_PRV_KEY_SIZE]) -> Option<KeyPair> {
        let mut private = elem_from_bytes(bytes);
        if degree(&private) < (CURVE_DEGREE / 2) as i32 {
            return None;
        }
        for i in (degree(&BASE_ORDER) as u32 - 1)..NBITS {
            clr_bit(&mut private, i);
        }
        let public = Point { x: BASE_X, y: BASE_Y }.mul_scalar(&private).to_bytes();
        Some(KeyPair { private, public })
    }

    pub fn generate() -> anyhow::Result<KeyPair> {
        loop {
            let mut bytes = [0u8; ECC_PRV_KEY_SIZE];
            getrandom::getrandom(&mut bytes)?;
            if let Some(kp) = KeyPair::from_random(&bytes) {
                return Ok(kp);
            }
        }
    }

    pub fn shared_secret(&self, other_public: &[u8; ECC_PUB_KEY_SIZE]) -> Option<[u8; ECC_PUB_KEY_SIZE]> {
        let p = Point::from_bytes(other_public);
        if p.is_zero() || !p.on_curve() {
            return None;
        }
        Some(p.mul_scalar(&self.private).to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: &str = include_str!("../tests/ecdh_vectors.json");

    fn arr<const N: usize>(v: &serde_json::Value) -> [u8; N] {
        let bytes: Vec<u8> = v.as_array().unwrap().iter().map(|b| b.as_u64().unwrap() as u8).collect();
        bytes.try_into().unwrap()
    }

    #[test]
    fn matches_original_wasm() {
        let vectors: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
        let vectors = vectors.as_array().unwrap();
        assert!(!vectors.is_empty());
        for v in vectors {
            let a = KeyPair::from_random(&arr(&v["prv_a"])).expect("key a");
            let b = KeyPair::from_random(&arr(&v["prv_b"])).expect("key b");
            assert_eq!(a.public, arr::<48>(&v["pub_a"]));
            assert_eq!(b.public, arr::<48>(&v["pub_b"]));
            let s_ab = a.shared_secret(&b.public).expect("valid point");
            assert_eq!(s_ab, arr::<48>(&v["shared"]));
            assert_eq!(b.shared_secret(&a.public).unwrap(), s_ab);
        }
    }

    #[test]
    fn rejects_point_off_curve() {
        let kp = KeyPair::generate().unwrap();
        let mut bad = kp.public;
        bad[0] ^= 1;
        assert!(kp.shared_secret(&bad).is_none());
        assert!(kp.shared_secret(&[0u8; 48]).is_none());
    }

    #[test]
    fn aes_fips197_vector() {
        let key: [u8; 16] = hex::decode("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let pt: [u8; 16] = hex::decode("00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        assert_eq!(hex::encode(aes128_encrypt_block(&key, &pt)), "69c4e0d86a7b0430d8cdb78070b4c55a");
    }
}
