// SPDX-License-Identifier: GPL-3.0-or-later
//! Secure Boot support, written from scratch in pure Rust.
//!
//! Marsa makes a **new signing key for every stick**. The key signs the
//! stick's GRUB (an Authenticode signature, the format UEFI firmware and shim
//! check). The matching certificate goes on the stick as `MARSA-KEY.cer`, and
//! the person who owns the machine enrols it once (shim's blue "MOK" screen).
//! The private key never touches the stick; it stays in the user's key folder
//! so `marsa update` can sign again later.
//!
//! No code here comes from another signing tool. The formats are implemented
//! from the public specifications: Microsoft's Authenticode PE specification,
//! RFC 2315 (PKCS #7) and RFC 5280 (X.509). `tests` check the output with the
//! independent `sbverify` tool when it is installed.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime};

use const_oid::ObjectIdentifier;
use der::{Decode, Encode};
use pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rsa::pkcs1v15::SigningKey;
use rsa::signature::{Keypair, SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use sha2::{Digest, Sha256};
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::SubjectPublicKeyInfoOwned;
use x509_cert::time::{Time, Validity};
use x509_cert::Certificate;

use crate::{Error, Result};

/// The certificate file placed on the stick for MokManager to enrol.
pub const KEY_FILE: &str = "MARSA-KEY.cer";
/// Records on the stick which key signed it (the fingerprint only; never the key).
pub const INFO_FILE: &str = "marsa/secureboot.txt";

const RSA_BITS: usize = 2048;
const VALID_YEARS: u64 = 20;

fn sb_err(m: impl std::fmt::Display) -> Error {
    Error::Refused(format!("secure boot: {m}"))
}

// ---------------------------------------------------------------------------
// A tiny DER writer (enough for Authenticode / PKCS #7).

fn der_len(n: usize) -> Vec<u8> {
    if n < 0x80 {
        vec![n as u8]
    } else if n <= 0xff {
        vec![0x81, n as u8]
    } else if n <= 0xffff {
        vec![0x82, (n >> 8) as u8, n as u8]
    } else {
        vec![0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8]
    }
}

fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend(der_len(content.len()));
    v.extend_from_slice(content);
    v
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    tlv(0x30, &cat(parts))
}

fn oid(dotted: &str) -> Vec<u8> {
    let o = ObjectIdentifier::from_str(dotted).expect("valid OID");
    tlv(0x06, o.as_bytes())
}

fn int_small(n: u8) -> Vec<u8> {
    tlv(0x02, &[n])
}

const NULL: [u8; 2] = [0x05, 0x00];

fn alg_sha256() -> Vec<u8> {
    seq(&[&oid("2.16.840.1.101.3.4.2.1"), &NULL])
}

fn alg_rsa() -> Vec<u8> {
    seq(&[&oid("1.2.840.113549.1.1.1"), &NULL])
}

fn attribute(type_oid: &str, value: &[u8]) -> Vec<u8> {
    seq(&[&oid(type_oid), &tlv(0x31, value)])
}

// ---------------------------------------------------------------------------
// Keys

/// A signing key and its self-signed certificate.
pub struct SbKey {
    key: RsaPrivateKey,
    cert_der: Vec<u8>,
}

impl SbKey {
    /// Make a brand-new key. Takes a moment (RSA 2048 key generation).
    pub fn generate() -> Result<Self> {
        let mut rng = rand::rngs::OsRng;
        let key = RsaPrivateKey::new(&mut rng, RSA_BITS).map_err(sb_err)?;
        let signer = SigningKey::<Sha256>::new(key.clone());

        let mut id = [0u8; 4];
        rand::RngCore::fill_bytes(&mut rng, &mut id);
        let subject = Name::from_str(&format!(
            "CN=Marsa stick key {},O=Marsa",
            id.iter().map(|b| format!("{b:02x}")).collect::<String>()
        ))
        .map_err(sb_err)?;

        let mut serial = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rng, &mut serial);
        serial[0] = (serial[0] & 0x7f) | 0x40; // positive, never zero
        let serial = SerialNumber::new(&serial).map_err(sb_err)?;

        let now = SystemTime::now();
        let validity = Validity {
            not_before: Time::try_from(now - Duration::from_secs(86_400)).map_err(sb_err)?,
            not_after: Time::try_from(now + Duration::from_secs(VALID_YEARS * 365 * 86_400))
                .map_err(sb_err)?,
        };
        let spki = SubjectPublicKeyInfoOwned::from_key(signer.verifying_key()).map_err(sb_err)?;
        let mut b = CertificateBuilder::new(
            Profile::Manual { issuer: None },
            serial,
            validity,
            subject,
            spki,
            &signer,
        )
        .map_err(sb_err)?;
        b.add_extension(&BasicConstraints {
            ca: true,
            path_len_constraint: None,
        })
        .map_err(sb_err)?;
        // id-kp-codeSigning
        b.add_extension(&ExtendedKeyUsage(vec![ObjectIdentifier::new_unwrap(
            "1.3.6.1.5.5.7.3.3",
        )]))
        .map_err(sb_err)?;
        let cert = b.build::<rsa::pkcs1v15::Signature>().map_err(sb_err)?;
        Ok(Self {
            key,
            cert_der: cert.to_der().map_err(sb_err)?,
        })
    }

    pub fn from_pem(key_pem: &str, cert_pem: &str) -> Result<Self> {
        let key = RsaPrivateKey::from_pkcs8_pem(key_pem).map_err(sb_err)?;
        let (label, cert_der) = pem_decode(cert_pem)?;
        if label != "CERTIFICATE" {
            return Err(sb_err("not a certificate"));
        }
        Certificate::from_der(&cert_der).map_err(sb_err)?;
        Ok(Self { key, cert_der })
    }

    pub fn key_pem(&self) -> Result<String> {
        Ok(self
            .key
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(sb_err)?
            .to_string())
    }

    pub fn cert_pem(&self) -> String {
        pem_encode("CERTIFICATE", &self.cert_der)
    }

    /// The certificate in DER form: this is what firmware and MokManager enrol.
    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    /// The name in the certificate ("Marsa stick key 1a2b3c4d"): what MokManager shows.
    pub fn name(&self) -> String {
        Certificate::from_der(&self.cert_der)
            .ok()
            .map(|c| c.tbs_certificate.subject.to_string())
            .and_then(|s| {
                s.strip_prefix("CN=")
                    .map(|r| r.split(',').next().unwrap_or(r).to_string())
            })
            .unwrap_or_else(|| "Marsa stick key".to_string())
    }

    /// SHA-256 of the certificate, lower-case hex. Identifies the key.
    pub fn fingerprint(&self) -> String {
        fingerprint_of(&self.cert_der)
    }

    /// Sign a PE/COFF EFI binary (Authenticode, SHA-256, RSA PKCS #1 v1.5).
    pub fn sign_pe(&self, pe: &[u8]) -> Result<Vec<u8>> {
        let mut image = strip_signature(pe)?;
        while image.len() % 8 != 0 {
            image.push(0);
        }
        let info = pe_info(&image)?;
        let digest = authenticode_hash(&image, &info);

        // SpcIndirectDataContent
        let obsolete: Vec<u8> = "<<<Obsolete>>>"
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect();
        let link = tlv(0xa0, &tlv(0xa2, &tlv(0x80, &obsolete)));
        let pe_image_data = seq(&[&tlv(0x03, &[0x00]), &link]);
        let attr_value = seq(&[&oid("1.3.6.1.4.1.311.2.1.15"), &pe_image_data]);
        let digest_info = seq(&[&alg_sha256(), &tlv(0x04, &digest)]);
        let indirect = seq(&[&attr_value, &digest_info]);
        // The message digest covers the contents of the SEQUENCE, not its header.
        let indirect_contents = &indirect[indirect.len() - content_len(&indirect)..];
        let md = Sha256::digest(indirect_contents);

        let spc_indirect_oid = "1.3.6.1.4.1.311.2.1.4";
        let mut attrs = [
            attribute("1.2.840.113549.1.9.3", &oid(spc_indirect_oid)),
            attribute("1.3.6.1.4.1.311.2.1.12", &seq(&[])),
            attribute("1.2.840.113549.1.9.4", &tlv(0x04, &md)),
        ];
        attrs.sort(); // DER: SET OF is ordered by encoding
        let attrs_body = attrs.concat();
        let to_sign = tlv(0x31, &attrs_body);
        let signer = SigningKey::<Sha256>::new(self.key.clone());
        let sig = signer.try_sign(&to_sign).map_err(sb_err)?.to_vec();

        let cert = Certificate::from_der(&self.cert_der).map_err(sb_err)?;
        let issuer = cert.tbs_certificate.issuer.to_der().map_err(sb_err)?;
        let serial = cert
            .tbs_certificate
            .serial_number
            .to_der()
            .map_err(sb_err)?;
        let signer_info = seq(&[
            &int_small(1),
            &seq(&[&issuer, &serial]),
            &alg_sha256(),
            &tlv(0xa0, &attrs_body),
            &alg_rsa(),
            &tlv(0x04, &sig),
        ]);
        let signed_data = seq(&[
            &int_small(1),
            &tlv(0x31, &alg_sha256()),
            &seq(&[&oid(spc_indirect_oid), &tlv(0xa0, &indirect)]),
            &tlv(0xa0, &self.cert_der),
            &tlv(0x31, &signer_info),
        ]);
        let pkcs7 = seq(&[&oid("1.2.840.113549.1.7.2"), &tlv(0xa0, &signed_data)]);

        // WIN_CERTIFICATE, padded to 8 bytes, appended to the file.
        let mut table = Vec::new();
        let total = (8 + pkcs7.len()).next_multiple_of(8);
        table.extend((total as u32).to_le_bytes());
        table.extend(0x0200u16.to_le_bytes()); // revision 2.0
        table.extend(0x0002u16.to_le_bytes()); // PKCS #7 SignedData
        table.extend(&pkcs7);
        table.resize(total, 0);

        let cert_off = image.len() as u32;
        let mut out = image;
        out.extend(&table);
        out[info.certdir_off..info.certdir_off + 4].copy_from_slice(&cert_off.to_le_bytes());
        out[info.certdir_off + 4..info.certdir_off + 8]
            .copy_from_slice(&(table.len() as u32).to_le_bytes());
        let sum = pe_checksum(&out, info.checksum_off);
        out[info.checksum_off..info.checksum_off + 4].copy_from_slice(&sum.to_le_bytes());
        Ok(out)
    }
}

/// Length of the contents of a DER item (everything after tag and length).
fn content_len(item: &[u8]) -> usize {
    let (_, n) = read_len(item, 1).expect("our own DER");
    n
}

fn read_len(buf: &[u8], at: usize) -> Option<(usize, usize)> {
    let b = *buf.get(at)?;
    if b < 0x80 {
        return Some((at + 1, b as usize));
    }
    let n = (b & 0x7f) as usize;
    let mut v = 0usize;
    for i in 0..n {
        v = (v << 8) | *buf.get(at + 1 + i)? as usize;
    }
    Some((at + 1 + n, v))
}

pub fn fingerprint_of(cert_der: &[u8]) -> String {
    Sha256::digest(cert_der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------
// PEM (only what we need)

fn pem_encode(label: &str, der: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for c in der.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                b64.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                b64.push('=');
            }
        }
    }
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn pem_decode(pem: &str) -> Result<(String, Vec<u8>)> {
    let mut lines = pem.lines().map(str::trim).filter(|l| !l.is_empty());
    let head = lines.next().ok_or_else(|| sb_err("empty PEM"))?;
    let label = head
        .strip_prefix("-----BEGIN ")
        .and_then(|h| h.strip_suffix("-----"))
        .ok_or_else(|| sb_err("bad PEM header"))?
        .to_string();
    let mut bits = 0u32;
    let mut nbits = 0;
    let mut out = Vec::new();
    for l in lines {
        if l.starts_with("-----END") {
            return Ok((label, out));
        }
        for ch in l.bytes() {
            let v = match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => continue,
                _ => return Err(sb_err("bad PEM body")),
            } as u32;
            bits = (bits << 6) | v;
            nbits += 6;
            if nbits >= 8 {
                nbits -= 8;
                out.push((bits >> nbits) as u8);
                bits &= (1 << nbits) - 1;
            }
        }
    }
    Err(sb_err("PEM has no END line"))
}

// ---------------------------------------------------------------------------
// PE / Authenticode

struct PeInfo {
    checksum_off: usize,
    certdir_off: usize,
    headers_size: usize,
    /// (raw data pointer, raw data size)
    sections: Vec<(usize, usize)>,
}

fn rd32(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| sb_err("truncated PE file"))
}

fn rd16(b: &[u8], at: usize) -> Result<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| sb_err("truncated PE file"))
}

fn pe_info(b: &[u8]) -> Result<PeInfo> {
    if b.get(..2) != Some(b"MZ") {
        return Err(sb_err("not a PE file"));
    }
    let pe = rd32(b, 0x3c)? as usize;
    if b.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err(sb_err("not a PE file"));
    }
    let nsec = rd16(b, pe + 6)? as usize;
    let opt_size = rd16(b, pe + 20)? as usize;
    let opt = pe + 24;
    let dirs = match rd16(b, opt)? {
        0x20b => opt + 112,
        0x10b => opt + 96,
        _ => return Err(sb_err("unknown PE optional header")),
    };
    let sec = opt + opt_size;
    let mut sections = Vec::new();
    for i in 0..nsec {
        let s = sec + i * 40;
        sections.push((rd32(b, s + 20)? as usize, rd32(b, s + 16)? as usize));
    }
    Ok(PeInfo {
        checksum_off: opt + 64,
        certdir_off: dirs + 4 * 8,
        headers_size: rd32(b, opt + 60)? as usize,
        sections,
    })
}

/// Remove an existing signature, if any, so a file can be signed again.
fn strip_signature(pe: &[u8]) -> Result<Vec<u8>> {
    let info = pe_info(pe)?;
    let off = rd32(pe, info.certdir_off)? as usize;
    let size = rd32(pe, info.certdir_off + 4)? as usize;
    let mut out = pe.to_vec();
    if size != 0 {
        if off.checked_add(size).map_or(true, |e| e > pe.len()) {
            return Err(sb_err("bad certificate table in PE file"));
        }
        out.truncate(off);
        out[info.certdir_off..info.certdir_off + 8].fill(0);
    }
    Ok(out)
}

fn authenticode_hash(b: &[u8], info: &PeInfo) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(&b[..info.checksum_off]);
    h.update(&b[info.checksum_off + 4..info.certdir_off]);
    h.update(&b[info.certdir_off + 8..info.headers_size.min(b.len())]);
    let mut hashed = info.headers_size;
    let mut secs = info.sections.clone();
    secs.sort();
    for (ptr, size) in secs {
        if size == 0 {
            continue;
        }
        let end = (ptr + size).min(b.len());
        if ptr < end {
            h.update(&b[ptr..end]);
        }
        hashed += size;
    }
    if b.len() > hashed {
        h.update(&b[hashed..]);
    }
    h.finalize().to_vec()
}

fn pe_checksum(b: &[u8], checksum_off: usize) -> u32 {
    let mut sum: u64 = 0;
    for (i, c) in b.chunks(2).enumerate() {
        if i * 2 == checksum_off || i * 2 == checksum_off + 2 {
            continue;
        }
        let w = if c.len() == 2 {
            u16::from_le_bytes([c[0], c[1]])
        } else {
            c[0] as u16
        };
        sum += w as u64;
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum = (sum & 0xffff) + (sum >> 16);
    (sum as u32 & 0xffff) + b.len() as u32
}

// ---------------------------------------------------------------------------
// Text that goes on the stick

/// Folder on the EFI partition that holds the stick's own signing key.
///
/// Why the private key may live on the stick: Marsa's boot loader starts any
/// kernel without checking it (owner trust), so the key protects nothing that a
/// person holding the stick could not already change. What it buys is updating
/// the stick from any computer, with no key file to carry around.
pub const STICK_KEY_DIR: &str = "marsa/signing";

pub fn info_text(fingerprint: &str) -> String {
    format!("fingerprint={fingerprint}\n")
}

pub fn parse_info(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("fingerprint="))
        .map(|f| f.trim().to_lowercase())
        .filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// `READ-ME-FIRST.txt` for the EFI partition. The steps match the screens that
/// shim's MokManager really shows (checked by driving it in QEMU).
pub fn readme_text(name: &str, fingerprint: &str) -> String {
    let t = format!(
        "MARSA - first boot on a computer with Secure Boot ON
=====================================================

If Secure Boot is OFF on that computer, you can ignore this file.

Secure Boot only starts programs it has been told to trust. This stick has
its own key (made on the computer that created it). You tell each computer
to trust it ONCE, like this:

  1. Boot the stick. A blue screen says: ERROR - Verification failed:
     (0x1A) Security Violation. That is expected. Press Enter on OK.
  2. A screen \"Shim UEFI key management\" counts down from 10 seconds.
     Press any key before it ends. (If you miss it, the error comes back:
     press Enter and try again.)
  3. In \"Perform MOK management\", choose \"Enroll key from disk\".
  4. Choose the drive MARSAEFI, then the file {KEY_FILE}
     (it is in the top folder of that drive).
  5. In \"Enroll MOK\" you can choose \"View key 0\" to check the name says
     \"{name}\", then choose \"Continue\".
  6. \"Enroll the key(s)?\" starts on No. Move down to \"Yes\" and press Enter.
  7. Choose \"Reboot\". Boot the stick again: the Marsa menu appears.

You only do this once per computer.

What you are trusting: files signed by this stick's key can start on that
computer. Marsa then loads the ISOs on the stick WITHOUT checking them, like
any multi-boot stick. Only enrol this key on computers you own or manage,
and keep the stick with you. To remove the key again later, use:
  mokutil --delete {KEY_FILE}
or the \"Delete key\" entry of MokManager.

Key name:    {name}
Fingerprint: {fingerprint} (SHA-256 of the certificate)

The matching private key is NOT on this stick. It stays on the computer that
made it, in ~/.config/marsa/keys, and is needed to update the stick.
"
    );
    t.replace('\n', "\r\n")
}

// ---------------------------------------------------------------------------
// Key store

/// Where keys are kept: `$MARSA_KEY_DIR`, else `~/.config/marsa/keys`. Under
/// `sudo` that is the invoking user's folder, not root's.
pub fn key_dir() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("MARSA_KEY_DIR") {
        return Ok(PathBuf::from(d));
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        if std::env::var_os("SUDO_USER").is_none() {
            return Ok(PathBuf::from(x).join("marsa/keys"));
        }
    }
    let home = invoking_home().ok_or_else(|| {
        sb_err("cannot find your home folder to keep the key in; set MARSA_KEY_DIR")
    })?;
    Ok(home.join(".config/marsa/keys"))
}

fn invoking_home() -> Option<PathBuf> {
    if let Ok(user) = std::env::var("SUDO_USER") {
        if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
            for line in passwd.lines() {
                let f: Vec<&str> = line.split(':').collect();
                if f.len() > 5 && f[0] == user {
                    return Some(PathBuf::from(f[5]));
                }
            }
        }
    }
    std::env::var_os("HOME").map(PathBuf::from)
}

fn chown_to_invoker(p: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(u), Ok(g)) = (std::env::var("SUDO_UID"), std::env::var("SUDO_GID")) else {
        return;
    };
    let (Ok(u), Ok(g)) = (u.parse::<u32>(), g.parse::<u32>()) else {
        return;
    };
    if let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) {
        // SAFETY: valid NUL-terminated path; failure is harmless.
        unsafe { libc::chown(c.as_ptr(), u, g) };
    }
}

impl SbKey {
    /// Save into the key store (`<dir>/<fingerprint>/{key.pem,cert.pem,cert.cer}`).
    pub fn save(&self, dir: &Path) -> Result<PathBuf> {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let d = dir.join(self.fingerprint());
        let mut made = vec![];
        let mut p = d.clone();
        while !p.as_os_str().is_empty() && !p.exists() {
            made.push(p.clone());
            if !p.pop() {
                break;
            }
        }
        std::fs::create_dir_all(&d)?;
        for m in made.iter().rev() {
            std::fs::set_permissions(m, std::fs::Permissions::from_mode(0o700))?;
            chown_to_invoker(m);
        }
        let key_path = d.join("key.pem");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&key_path)?;
        std::io::Write::write_all(&mut f, self.key_pem()?.as_bytes())?;
        std::fs::write(d.join("cert.pem"), self.cert_pem())?;
        std::fs::write(d.join("cert.cer"), &self.cert_der)?;
        for n in ["key.pem", "cert.pem", "cert.cer"] {
            chown_to_invoker(&d.join(n));
        }
        Ok(d)
    }

    /// Load a key by (a prefix of) its fingerprint.
    pub fn load(dir: &Path, fingerprint: &str) -> Result<Option<Self>> {
        let fingerprint = fingerprint.trim().to_lowercase();
        if fingerprint.len() < 8 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Ok(None);
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&fingerprint) && e.path().join("key.pem").is_file() {
                let k = std::fs::read_to_string(e.path().join("key.pem"))?;
                let c = std::fs::read_to_string(e.path().join("cert.pem"))?;
                return Ok(Some(Self::from_pem(&k, &c)?));
            }
        }
        Ok(None)
    }

    /// Fingerprints of the keys in the store.
    pub fn list(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().join("key.pem").is_file())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A minimal but valid PE32+ file with one section.
    fn tiny_pe() -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        b[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes()); // machine
        b[0x46..0x48].copy_from_slice(&1u16.to_le_bytes()); // sections
        b[0x54..0x56].copy_from_slice(&240u16.to_le_bytes()); // optional header size
        b[0x56..0x58].copy_from_slice(&0x0022u16.to_le_bytes()); // characteristics
        let opt = 0x58;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        b[opt + 16..opt + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // entry
        b[opt + 24..opt + 32].copy_from_slice(&0x1_4000_0000u64.to_le_bytes()); // image base
        b[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // section align
        b[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes()); // file align
        b[opt + 56..opt + 60].copy_from_slice(&0x2000u32.to_le_bytes()); // image size
        b[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes()); // headers
        b[opt + 68..opt + 70].copy_from_slice(&10u16.to_le_bytes()); // EFI application
        b[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // data dirs
        let sec = opt + 240;
        b[sec..sec + 5].copy_from_slice(b".text");
        b[sec + 8..sec + 12].copy_from_slice(&0x100u32.to_le_bytes()); // virtual size
        b[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes()); // virtual addr
        b[sec + 16..sec + 20].copy_from_slice(&0x100u32.to_le_bytes()); // raw size
        b[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes()); // raw ptr
        b[sec + 36..sec + 40].copy_from_slice(&0x6000_0020u32.to_le_bytes());
        b.extend(std::iter::repeat_n(0xcc, 0x100));
        b.extend(b"trailing data that is hashed too");
        b
    }

    #[test]
    fn name_and_readme() {
        let key = SbKey::generate().unwrap();
        assert!(key.name().starts_with("Marsa stick key "), "{}", key.name());
        let t = readme_text(&key.name(), &key.fingerprint());
        assert!(t.contains(&key.name()) && t.contains(KEY_FILE));
        assert!(t.contains("\r\n") && !t.replace("\r\n", "").contains('\n'));
        assert_eq!(
            parse_info(&info_text(&key.fingerprint())),
            Some(key.fingerprint())
        );
    }

    #[test]
    fn pem_roundtrip() {
        for n in 0..40usize {
            let data: Vec<u8> = (0..n as u8).collect();
            let (l, back) = pem_decode(&pem_encode("X", &data)).unwrap();
            assert_eq!((l.as_str(), back), ("X", data));
        }
    }

    #[test]
    fn sign_save_load_and_verify() {
        let key = SbKey::generate().unwrap();
        let signed = key.sign_pe(&tiny_pe()).unwrap();
        assert!(signed.len() > tiny_pe().len() + 256);
        assert_eq!(signed.len() % 8, 0);

        // Save, reload, and sign again (also re-signs an already signed file).
        let dir = tempfile::tempdir().unwrap();
        key.save(dir.path()).unwrap();
        assert_eq!(SbKey::list(dir.path()), vec![key.fingerprint()]);
        let again = SbKey::load(dir.path(), &key.fingerprint()[..12])
            .unwrap()
            .expect("found by prefix");
        assert_eq!(again.fingerprint(), key.fingerprint());
        let resigned = again.sign_pe(&signed).unwrap();
        assert_eq!(resigned.len(), signed.len());

        // An independent tool must accept it.
        if Command::new("sbverify").arg("--help").output().is_err() {
            eprintln!("sbverify not installed; skipping independent check");
            return;
        }
        let d = dir.path();
        std::fs::write(d.join("a.efi"), &signed).unwrap();
        std::fs::write(d.join("good.pem"), key.cert_pem()).unwrap();
        let ok = Command::new("sbverify")
            .args(["--cert", "good.pem", "a.efi"])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "sbverify: {}{}",
            String::from_utf8_lossy(&ok.stdout),
            String::from_utf8_lossy(&ok.stderr)
        );
        // A different key must be rejected.
        let other = SbKey::generate().unwrap();
        std::fs::write(d.join("bad.pem"), other.cert_pem()).unwrap();
        let bad = Command::new("sbverify")
            .args(["--cert", "bad.pem", "a.efi"])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(!bad.status.success());
        // A modified file must be rejected.
        let mut tampered = signed.clone();
        tampered[0x210] ^= 0xff;
        std::fs::write(d.join("t.efi"), tampered).unwrap();
        let t = Command::new("sbverify")
            .args(["--cert", "good.pem", "t.efi"])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(!t.status.success());
    }
}
