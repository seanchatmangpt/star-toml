// SPDX-License-Identifier: MIT
//! GAP-06 directory capability: per-directory CVE unlock state (`DirCap`).
//!
//! PRD Part III §6 / WP-G2 / CTQ-G06: an unlock is **never global, never silent**.
//! This module carries the typed unlock surface into star-toml's own vocabulary: a
//! [`DirCap`] is the sealed, byte-exactly serializable capability for ONE directory,
//! recording which named CWE unlocks are active there, under which lease identity
//! (BLAKE3 waiver digest), and expiring when (`expires_epoch_ns`).
//!
//! # Admission law
//!
//! * A lease ([`DirLease`]) is minted for exactly one directory, admits exactly one
//!   ratified CWE, and cannot be constructed once `now_epoch_ns >= expires_epoch_ns`
//!   (the expiry boundary is inclusive — `now == expires` is expired).
//! * [`admit`] typestates the lease into an [`UnlockToken<const CWE>`] (refusing
//!   unratified CWEs, lease/token mismatches, unadmitted waivers, and expired windows).
//! * The token holds no `Copy`/`Clone`: applying it into a [`DirCapDraft`] consumes it,
//!   so one token is one `B = 1` call. Applying a token into a draft for a different
//!   directory refuses with [`DirCapError::DirectoryMismatch`] — a lease cannot move.
//! * A reserved unlock bit (bits `10..=31`) cannot be expressed: the wire mask gate
//!   [`CweUnlockMask::from_le_bytes`] refuses it, [`DirLease::mint`] only accepts
//!   ratified CWE ids, and document decode re-runs the same gate.
//! * The warranty law (`CTQ-G06`): the parametric warranty tier is eligible exactly
//!   when the directory's `cwe_unlock_mask == 0` ([`warranty_eligible`]).
//!
//! # Byte-exact serialization
//!
//! [`DirCap::to_cap_string`] emits a canonical TOML document:
//! the payload (`schema_version`, `[cap]` table, `[[cap.unlocks]]` entries) followed by
//! a `[cap_digest]` trailer whose `payload_blake3` is the BLAKE3 of the exact payload
//! bytes. [`DirCap::from_cap_string`] enforces the **canonical-strict decode law**:
//! the `[cap_digest]` header occurs exactly once in the document (comments included),
//! the document ends exactly with the trailer, the handed payload is re-encoded with
//! the canonical encoder and must reproduce itself byte-for-byte (one value has
//! exactly one encoding), and the digest is verified over exactly those canonical
//! bytes. Any 1-bit flip anywhere in the serialized form (keys, values, whitespace,
//! comments, or the trailer itself) fails validation, and so does any non-canonical
//! serialization of a semantically identical capability: trailing bytes after the
//! trailer, a shadow trailer re-anchoring the verified window (even inside a
//! comment), a visibly corrupt trailer followed by a valid one, alternate integer
//! forms, key reordering, or stray comments. Decode also re-checks every structural
//! invariant (schema version, non-empty directory, no born-expired unlock, reserved
//! bits, bit/CWE correspondence, unlock ordering, mask/unlock consistency), so a
//! document with a correct digest but corrupt structure is still refused.
//!
//! # Example
//!
//! ```
//! use star_toml::dir_cap::{admit, warranty_eligible, DirCap, DirCapDraft, DirLease};
//!
//! let lease = DirLease::mint("/srv/aleph", 89, 1_000, [7u8; 32], 999)
//!     .expect("lease mints inside its waiver window");
//! let mut draft = DirCapDraft::new("/srv/aleph");
//! let token = admit::<89>(&lease, true, 999).expect("admitted inside the window");
//! token.apply(&mut draft).expect("token is bound to the leased directory");
//! let cap = draft.seal();
//! assert_eq!(cap.mask().mask_bytes(), [4, 0, 0, 0]); // bit 2 (CWE-89), little-endian
//! assert!(!warranty_eligible(&cap));
//!
//! let doc = cap.to_cap_string().expect("canonical document");
//! let back = DirCap::from_cap_string(&doc).expect("digest and structure verified");
//! assert_eq!(back.to_cap_string().expect("canonical document"), doc); // byte-exact
//! ```

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Ratified CWE bit map (identical to the fmam-abi contract, GAP-06)
// ---------------------------------------------------------------------------

/// Width of the wire mask projection in bytes.
pub const CWE_UNLOCK_MASK_BYTES: usize = 4;

/// Bitwise table of the ratified CWE bit map (bit index -> CWE id), per GAP-06. Bits
/// `10..=31` are reserved and must remain clear; they are absent from this table.
pub const CWE_BIT_TABLE: [(u8, u16); 10] = [
    (0, 79),  // CWE-79 cross-site scripting
    (1, 78),  // CWE-78 OS command injection
    (2, 89),  // CWE-89 SQL injection
    (3, 22),  // CWE-22 path traversal
    (4, 352), // CWE-352 cross-site request forgery
    (5, 434), // CWE-434 unrestricted upload of file with dangerous type
    (6, 502), // CWE-502 deserialization of untrusted data
    (7, 915), // CWE-915 improperly controlled modification of dynamically-determined object attributes
    (8, 94),  // CWE-94 code injection
    (9, 200), // CWE-200 exposure of sensitive information
];

/// Bitmask of the valid (non-reserved) unlock bits: `0x0000_03FF`.
pub const VALID_CWE_BITS: u32 = 0x0000_03FF;

/// Bitmask of the reserved unlock bits (bits `10..=31`): `0xFFFF_FC00`.
pub const RESERVED_CWE_BITS: u32 = 0xFFFF_FC00;

/// Cap document format version produced and accepted by this module.
const SCHEMA_VERSION: u8 = 1;

const _: () = assert!(VALID_CWE_BITS == (1u32 << 10) - 1);
const _: () = assert!(RESERVED_CWE_BITS == !VALID_CWE_BITS);

/// Bit index for a ratified CWE id, or `None` if the CWE is not in [`CWE_BIT_TABLE`].
#[inline]
#[must_use]
pub const fn cwe_bit_index(cwe: u16) -> Option<u8> {
    match cwe {
        79 => Some(0),
        78 => Some(1),
        89 => Some(2),
        22 => Some(3),
        352 => Some(4),
        434 => Some(5),
        502 => Some(6),
        915 => Some(7),
        94 => Some(8),
        200 => Some(9),
        _ => None,
    }
}

/// CWE id for a bit index, or `None` for reserved/unassigned bits.
#[inline]
#[must_use]
pub const fn cwe_for_bit(bit: u8) -> Option<u16> {
    match bit {
        0 => Some(79),
        1 => Some(78),
        2 => Some(89),
        3 => Some(22),
        4 => Some(352),
        5 => Some(434),
        6 => Some(502),
        7 => Some(915),
        8 => Some(94),
        9 => Some(200),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Everything that can go wrong while minting, admitting, sealing, or decoding a
/// directory capability.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DirCapError {
    /// A reserved mask bit (10..=31) was present; reserved bits cannot be expressed.
    #[error("reserved unlock bit {bit} cannot be expressed (bits 10..=31 are reserved)")]
    ReservedBit {
        /// The lowest reserved bit found set.
        bit: u8,
    },

    /// The CWE id has no ratified bit in [`CWE_BIT_TABLE`].
    #[error("unratified CWE id {cwe}: no unlock bit is assigned in CWE_BIT_TABLE")]
    UnratifiedCwe {
        /// The refused CWE id.
        cwe: u16,
    },

    /// The lease admits a different CWE than the requested unlock.
    #[error("lease admits CWE {lease_cwe} but unlock {requested_cwe} was requested")]
    CweMismatch {
        /// CWE id carried by the lease.
        lease_cwe: u16,
        /// CWE id requested at `admit`.
        requested_cwe: u16,
    },

    /// The caller-supplied ODRL admission outcome was negative.
    #[error("unlock refused: the ODRL waiver was not admitted")]
    NotAdmitted,

    /// `now_epoch_ns >= expires_epoch_ns` (inclusive expiry boundary).
    #[error("lease expired: now {now_epoch_ns} >= expires {expires_epoch_ns}")]
    ExpiredLease {
        /// The `now` instant of the refused attempt.
        now_epoch_ns: u64,
        /// The lease's expiry instant.
        expires_epoch_ns: u64,
    },

    /// The lease is bound to another directory; a lease cannot move.
    #[error(
        "lease is bound to directory {lease_directory:?}; cannot apply into {draft_directory:?}"
    )]
    DirectoryMismatch {
        /// Directory the lease was minted for.
        lease_directory: String,
        /// Directory of the draft the token was applied to.
        draft_directory: String,
    },

    /// The directory already holds an active unlock for this CWE; one unlock is bound
    /// to exactly one lease and one `B = 1` call.
    #[error("CWE {cwe} already has an active unlock in this directory")]
    DuplicateUnlock {
        /// The duplicated CWE id.
        cwe: u16,
    },

    /// The `[cap_digest]` trailer is missing: byte-exact verification is impossible.
    #[error("missing [cap_digest] trailer: byte-exact verification is impossible")]
    MissingDigestTrailer,

    /// The `[cap_digest]` trailer is present but malformed.
    #[error("malformed [cap_digest] trailer: {0}")]
    BadDigestTrailer(String),

    /// Stored digest does not equal the BLAKE3 of the handed payload bytes.
    #[error("document digest mismatch: expected {expected}, found {found}")]
    DigestMismatch {
        /// Recomputed digest of the handed payload bytes.
        expected: String,
        /// Digest carried by the trailer.
        found: String,
    },

    /// A TOML parse or serialize failure inside the cap document.
    #[error("cap document TOML error: {0}")]
    Toml(String),

    /// The document declares a different `schema_version`.
    #[error("unsupported cap schema_version {found}; this build reads version {supported}")]
    UnsupportedSchemaVersion {
        /// Version found in the document.
        found: u8,
        /// Version this build supports.
        supported: u8,
    },

    /// The mask bytes disagree with the unlock table (OR of unlock bits differs).
    #[error("mask bytes {mask:?} disagree with the unlock table")]
    InconsistentMask {
        /// The refused mask bytes.
        mask: [u8; CWE_UNLOCK_MASK_BYTES],
    },

    /// Unlock entries are out of ascending bit order or duplicate a bit.
    #[error("unlock table out of order or duplicated at bit {bit}")]
    UnsortedUnlock {
        /// The offending bit.
        bit: u8,
    },

    /// An unlock entry's bit does not map to its declared CWE id.
    #[error("unlock bit {bit} does not map to declared CWE {cwe}")]
    BitCweMismatch {
        /// The entry's bit.
        bit: u8,
        /// The entry's declared CWE id.
        cwe: u16,
    },

    /// The `[cap]` table carries an empty `directory`: a capability is always bound
    /// to a real directory path.
    #[error("cap directory must be non-empty")]
    EmptyDirectory,

    /// An unlock entry is born expired: `expires_epoch_ns == 0` is already expired
    /// under the inclusive boundary at every `now`, so it cannot decode as active
    /// unlock state.
    #[error("unlock at bit {bit} is born expired: expires_epoch_ns = 0 is expired at every instant")]
    BornExpiredUnlock {
        /// The offending entry's bit.
        bit: u8,
    },
}

// ---------------------------------------------------------------------------
// Wire mask
// ---------------------------------------------------------------------------

/// 32-bit `cwe_unlock_mask` carried on the wire. The inner `u32` is private: the only
/// ways to build or mutate a mask are [`CweUnlockMask::from_le_bytes`] (refuses
/// reserved bits with [`DirCapError::ReservedBit`]), [`CweUnlockMask::CLEAR`], and the
/// admission/revoke paths inside this module, all of which touch ratified bits only.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct CweUnlockMask(u32);

impl CweUnlockMask {
    /// The cleared mask (`0x0000_0000`): the warranty-eligible state.
    pub const CLEAR: CweUnlockMask = CweUnlockMask(0);

    /// Decode the 4-byte little-endian wire projection. Reserved bits (`10..=31`)
    /// refuse with [`DirCapError::ReservedBit`] — the mask gate.
    #[inline]
    #[must_use]
    pub const fn from_le_bytes(bytes: [u8; CWE_UNLOCK_MASK_BYTES]) -> Result<Self, DirCapError> {
        let raw = u32::from_le_bytes(bytes);
        let reserved = raw & RESERVED_CWE_BITS;
        if reserved != 0 {
            return Err(DirCapError::ReservedBit { bit: reserved.trailing_zeros() as u8 });
        }
        Ok(Self(raw))
    }

    /// Encode the 4-byte little-endian wire projection.
    #[inline]
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; CWE_UNLOCK_MASK_BYTES] {
        self.0.to_le_bytes()
    }

    /// Alias of [`CweUnlockMask::to_le_bytes`] naming the witness projection: these are
    /// the 4 bytes a `DirCap` stores as `mask_bytes`.
    #[inline]
    #[must_use]
    pub const fn mask_bytes(self) -> [u8; CWE_UNLOCK_MASK_BYTES] {
        self.to_le_bytes()
    }

    /// Raw mask value (validated: never carries reserved bits).
    #[inline]
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// `true` iff no unlock bit is active — the warranty-eligible state.
    #[inline]
    #[must_use]
    pub const fn is_clear(self) -> bool {
        self.0 == 0
    }

    /// Iterator over the active CWE ids in ascending bit order.
    #[inline]
    #[must_use]
    pub const fn active_cwes(self) -> ActiveCwes {
        ActiveCwes { remaining: self.0 & VALID_CWE_BITS }
    }

    /// Number of active unlock bits.
    #[inline]
    #[must_use]
    pub const fn active_bit_count(self) -> u32 {
        (self.0 & VALID_CWE_BITS).count_ones()
    }
}

/// Iterator over the active CWE ids of a [`CweUnlockMask`], ascending bit order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveCwes {
    remaining: u32,
}

impl Iterator for ActiveCwes {
    type Item = u16;

    fn next(&mut self) -> Option<u16> {
        if self.remaining == 0 {
            return None;
        }
        let bit = self.remaining.trailing_zeros() as u8;
        self.remaining &= self.remaining - 1;
        match cwe_for_bit(bit) {
            Some(cwe) => Some(cwe),
            // unreachable for validated masks (from_le_bytes refuses reserved bits); a
            // violation is a hard bug, not a skippable state
            None => panic!("validated cwe_unlock_mask carried reserved bit {bit}"),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.remaining & VALID_CWE_BITS).count_ones() as usize;
        (n, Some(n))
    }
}

// ---------------------------------------------------------------------------
// Hex helpers (lowercase, fixed length — canonical only, no silent fallback)
// ---------------------------------------------------------------------------

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn is_lower_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex_decode_32(s: &str) -> Option<[u8; 32]> {
    if !is_lower_hex(s) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, chunk) in s.as_bytes().chunks_exact(2).enumerate() {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

fn blake3_hex(data: &[u8]) -> String {
    hex_encode(blake3::hash(data).as_bytes())
}

/// Serde adapter: `[u8; 32]` as 64-char lowercase hex, refusing anything else.
mod serde_hex32 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::hex_encode(v))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        super::hex_decode_32(&s)
            .ok_or_else(|| serde::de::Error::custom("waiver_blake3 must be 64-char lowercase hex"))
    }
}

// ---------------------------------------------------------------------------
// Lease, token, draft, sealed capability
// ---------------------------------------------------------------------------

/// One admitted `odrl:Permission` waiver for one CWE, minted for exactly one directory.
/// A lease cannot be constructed once expired, and cannot move to a second directory
/// (its [`DirLease::directory`] is carried into every token minted from it).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirLease {
    /// The single directory this lease is bound to.
    pub directory: String,
    /// The single CWE id this waiver admits (must equal the `admit::<CWE>` parameter).
    pub cwe: u16,
    /// Expiry instant in epoch nanoseconds (inclusive: `now == expires` is expired).
    pub expires_epoch_ns: u64,
    /// BLAKE3 of the admitting waiver document; copied onto the token so any capability
    /// sealed from this unlock is tainted with the waiver identity.
    pub waiver_blake3: [u8; 32],
}

impl DirLease {
    /// Mint a lease bound to `directory` for the ratified `cwe`. Refuses unratified
    /// CWE ids ([`DirCapError::UnratifiedCwe`]) and expired windows
    /// ([`DirCapError::ExpiredLease`], inclusive boundary) — an expired lease cannot
    /// be constructed.
    #[inline]
    pub fn mint(
        directory: impl Into<String>,
        cwe: u16,
        expires_epoch_ns: u64,
        waiver_blake3: [u8; 32],
        now_epoch_ns: u64,
    ) -> Result<Self, DirCapError> {
        if cwe_bit_index(cwe).is_none() {
            return Err(DirCapError::UnratifiedCwe { cwe });
        }
        if now_epoch_ns >= expires_epoch_ns {
            return Err(DirCapError::ExpiredLease { now_epoch_ns, expires_epoch_ns });
        }
        Ok(Self { directory: directory.into(), cwe, expires_epoch_ns, waiver_blake3 })
    }
}

/// Single-use, non-duplicable proof that one CWE unlock was admitted under a valid,
/// unexpired waiver for one directory. Const-parameterized by the CWE so the type
/// itself names the unlock. Holds no `Copy` and no `Clone`: it cannot be duplicated,
/// and [`UnlockToken::apply`] consumes it — one token is one `B = 1` call.
#[derive(Debug)]
pub struct UnlockToken<const CWE: u16> {
    bit: u8,
    directory: String,
    expires_epoch_ns: u64,
    waiver_blake3: [u8; 32],
}

impl<const CWE: u16> UnlockToken<CWE> {
    /// The unlocked CWE id (the const parameter).
    #[inline]
    #[must_use]
    pub const fn cwe(&self) -> u16 {
        CWE
    }

    /// Bit index this token sets in the mask.
    #[inline]
    #[must_use]
    pub const fn bit_index(&self) -> u8 {
        self.bit
    }

    /// Directory the admitting lease is bound to.
    #[inline]
    #[must_use]
    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// Expiry instant carried from the admitting lease (epoch ns).
    #[inline]
    #[must_use]
    pub const fn expires_epoch_ns(&self) -> u64 {
        self.expires_epoch_ns
    }

    /// Waiver identity taint: any capability sealed from this unlock carries these bytes.
    #[inline]
    #[must_use]
    pub const fn waiver_blake3(&self) -> &[u8; 32] {
        &self.waiver_blake3
    }

    /// Consume the token, adding exactly one [`DirUnlock`] to `draft` and setting its
    /// bit in the draft mask. Refuses with [`DirCapError::DirectoryMismatch`] when the
    /// draft is for a different directory (a lease cannot move) and with
    /// [`DirCapError::DuplicateUnlock`] when the CWE already has an active unlock there.
    pub fn apply(self, draft: &mut DirCapDraft) -> Result<(), DirCapError> {
        if draft.directory != self.directory {
            return Err(DirCapError::DirectoryMismatch {
                lease_directory: self.directory,
                draft_directory: draft.directory.clone(),
            });
        }
        if draft.unlocks.iter().any(|u| u.cwe == CWE || u.bit == self.bit) {
            return Err(DirCapError::DuplicateUnlock { cwe: CWE });
        }
        draft.mask.0 |= 1u32 << self.bit;
        draft.unlocks.push(DirUnlock {
            bit: self.bit,
            cwe: CWE,
            expires_epoch_ns: self.expires_epoch_ns,
            waiver_blake3: self.waiver_blake3,
        });
        Ok(())
    }
}

/// Typestate admission gate for one CWE unlock on one directory lease.
///
/// Order of refusal (each checked only after the previous passed):
/// 1. `CWE` is not a ratified bit -> [`DirCapError::UnratifiedCwe`];
/// 2. `lease.cwe != CWE` -> [`DirCapError::CweMismatch`];
/// 3. the caller-supplied ODRL admission result is `false` -> [`DirCapError::NotAdmitted`];
/// 4. `now_epoch_ns >= lease.expires_epoch_ns` (inclusive boundary) ->
///    [`DirCapError::ExpiredLease`].
///
/// This module performs no signature check on its own: `admitted` is the caller's real
/// ODRL admission outcome for the AS-01-signed waiver.
#[inline]
pub fn admit<const CWE: u16>(
    lease: &DirLease,
    admitted: bool,
    now_epoch_ns: u64,
) -> Result<UnlockToken<CWE>, DirCapError> {
    let Some(bit) = cwe_bit_index(CWE) else {
        return Err(DirCapError::UnratifiedCwe { cwe: CWE });
    };
    if lease.cwe != CWE {
        return Err(DirCapError::CweMismatch { lease_cwe: lease.cwe, requested_cwe: CWE });
    }
    if !admitted {
        return Err(DirCapError::NotAdmitted);
    }
    if now_epoch_ns >= lease.expires_epoch_ns {
        return Err(DirCapError::ExpiredLease {
            now_epoch_ns,
            expires_epoch_ns: lease.expires_epoch_ns,
        });
    }
    Ok(UnlockToken {
        bit,
        directory: lease.directory.clone(),
        expires_epoch_ns: lease.expires_epoch_ns,
        waiver_blake3: lease.waiver_blake3,
    })
}

/// Per-directory unlock state under construction. Tokens are applied here; [`DirCapDraft::seal`]
/// produces the sealed, serializable [`DirCap`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirCapDraft {
    directory: String,
    mask: CweUnlockMask,
    unlocks: Vec<DirUnlock>,
}

impl DirCapDraft {
    /// Start an empty (warranty-eligible) capability for `directory`.
    #[inline]
    #[must_use]
    pub fn new(directory: impl Into<String>) -> Self {
        Self { directory: directory.into(), mask: CweUnlockMask::CLEAR, unlocks: Vec::new() }
    }

    /// The directory this draft is bound to.
    #[inline]
    #[must_use]
    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// Current wire mask.
    #[inline]
    #[must_use]
    pub fn mask(&self) -> CweUnlockMask {
        self.mask
    }

    /// Unlocks admitted so far (ascending bit order after [`DirCapDraft::seal`]).
    #[inline]
    #[must_use]
    pub fn unlocks(&self) -> &[DirUnlock] {
        &self.unlocks
    }

    /// Seal the draft into a [`DirCap`], sorting unlocks into canonical ascending bit
    /// order so serialization is deterministic.
    #[must_use]
    pub fn seal(mut self) -> DirCap {
        self.unlocks.sort_by_key(|u| u.bit);
        DirCap { directory: self.directory, mask: self.mask, unlocks: self.unlocks }
    }
}

/// One recorded unlock inside a [`DirCap`]: the ratified bit, the CWE id it maps to,
/// the expiry carried from the admitting lease, and the waiver identity taint.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DirUnlock {
    /// Ratified bit index (0..=9).
    pub bit: u8,
    /// CWE id this bit maps to (must satisfy [`cwe_for_bit`]).
    pub cwe: u16,
    /// Expiry instant in epoch nanoseconds (inclusive boundary).
    pub expires_epoch_ns: u64,
    /// BLAKE3 of the admitting waiver document.
    #[serde(with = "serde_hex32")]
    pub waiver_blake3: [u8; 32],
}

/// Sealed directory capability: the per-directory `cwe_unlock_mask`, the unlock table
/// backing it, and byte-exact TOML serialization with a BLAKE3 digest trailer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirCap {
    directory: String,
    mask: CweUnlockMask,
    unlocks: Vec<DirUnlock>,
}

impl DirCap {
    /// The directory this capability is bound to.
    #[inline]
    #[must_use]
    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// The directory's wire mask (`cwe_unlock_mask`).
    #[inline]
    #[must_use]
    pub fn mask(&self) -> CweUnlockMask {
        self.mask
    }

    /// The unlock table, ascending bit order.
    #[inline]
    #[must_use]
    pub fn unlocks(&self) -> &[DirUnlock] {
        &self.unlocks
    }

    /// The active unlock for `cwe`, if any.
    #[inline]
    #[must_use]
    pub fn unlock_for(&self, cwe: u16) -> Option<&DirUnlock> {
        let bit = cwe_bit_index(cwe)?;
        self.unlocks.iter().find(|u| u.bit == bit)
    }

    /// `true` iff no unlock bit is active in this directory.
    #[inline]
    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.mask.is_clear()
    }

    /// Active CWE ids in ascending bit order.
    #[inline]
    #[must_use]
    pub fn active_cwes(&self) -> ActiveCwes {
        self.mask.active_cwes()
    }

    /// Earliest expiry among the active unlocks (`None` when the mask is clear).
    #[inline]
    #[must_use]
    pub fn expires_epoch_ns(&self) -> Option<u64> {
        self.unlocks.iter().map(|u| u.expires_epoch_ns).min()
    }

    /// `true` when at least one active unlock has passed its inclusive expiry instant.
    #[inline]
    #[must_use]
    pub fn is_expired(&self, now_epoch_ns: u64) -> bool {
        self.expires_epoch_ns().is_some_and(|e| e <= now_epoch_ns)
    }

    /// Revoke the unlock for `cwe`: removes its entry and rebuilds the mask from the
    /// remaining unlocks. Returns `false` when the CWE has no active unlock here.
    pub fn revoke(&mut self, cwe: u16) -> bool {
        let Some(bit) = cwe_bit_index(cwe) else {
            return false;
        };
        let Some(pos) = self.unlocks.iter().position(|u| u.bit == bit) else {
            return false;
        };
        self.unlocks.remove(pos);
        let mut raw = 0u32;
        for u in &self.unlocks {
            raw |= 1u32 << u.bit;
        }
        self.mask = CweUnlockMask(raw);
        true
    }

    /// Warranty law (CTQ-G06): the parametric warranty tier is eligible exactly when
    /// this directory's `cwe_unlock_mask == 0`.
    #[inline]
    #[must_use]
    pub fn warranty_eligible(&self) -> bool {
        self.mask.is_clear()
    }

    /// Serialize the canonical document: payload TOML followed by the `[cap_digest]`
    /// trailer whose `payload_blake3` is the BLAKE3 of the exact payload bytes.
    pub fn to_cap_string(&self) -> Result<String, DirCapError> {
        let payload = toml::to_string(&CapPayload {
            schema_version: SCHEMA_VERSION,
            cap: DirCapWire {
                directory: self.directory.clone(),
                mask_bytes: self.mask.to_le_bytes(),
                unlocks: self.unlocks.clone(),
            },
        })
        .map_err(|e| DirCapError::Toml(e.to_string()))?;
        // the digest covers the payload bytes exactly as serialized (including the
        // final newline); the trailer is appended after them
        let mut doc = payload.clone();
        doc.push_str(DIGEST_HEADER);
        doc.push_str("payload_blake3 = \"");
        doc.push_str(&blake3_hex(payload.as_bytes()));
        doc.push_str("\"\n");
        Ok(doc)
    }

    /// Decode and fully verify a serialized capability document under the
    /// canonical-strict law:
    ///
    /// 1. the `[cap_digest]` header occurs exactly once in the whole document
    ///    (comments included) and the trailer it begins is the document's exact
    ///    final bytes;
    /// 2. the digest gate: BLAKE3 of the handed payload bytes equals `payload_blake3`;
    /// 3. the canonical re-encode gate: re-encoding the parsed payload with the
    ///    canonical encoder reproduces the handed payload byte-for-byte, so one
    ///    value has exactly one encoding (no stray comments, alternate integer
    ///    forms, key reordering, or whitespace variants);
    /// 4. every structural invariant (schema version, non-empty directory, no
    ///    born-expired unlock, reserved-bit mask gate, bit/CWE correspondence,
    ///    ascending bit order, mask/unlock consistency).
    ///
    /// Any 1-bit flip anywhere in the serialized form fails here, and so does any
    /// non-canonical serialization of a semantically identical capability.
    pub fn from_cap_string(document: &str) -> Result<Self, DirCapError> {
        // Canonical anchor law: the FIRST header occurrence is the trailer. Any
        // second occurrence anywhere after it — a comment included — is an
        // attacker-controlled re-anchor and refuses outright; the verified payload
        // window is therefore never attacker-shiftable.
        let idx = document.find(DIGEST_HEADER).ok_or(DirCapError::MissingDigestTrailer)?;
        if document[idx + DIGEST_HEADER.len()..].contains(DIGEST_HEADER) {
            return Err(DirCapError::BadDigestTrailer(
                "duplicate [cap_digest] header: the trailer must occur exactly once".to_string(),
            ));
        }
        // idx is the start of the "[cap_digest]\n" header == the exact end of the
        // payload; the digest covers the payload bytes exactly as handed
        let payload = &document[..idx];
        let trailer = &document[idx + DIGEST_HEADER.len()..];
        let trailer_val: DigestTrailer =
            toml::from_str(trailer).map_err(|e| DirCapError::BadDigestTrailer(e.to_string()))?;
        if !is_lower_hex(&trailer_val.payload_blake3) {
            return Err(DirCapError::BadDigestTrailer(
                "payload_blake3 must be 64-char lowercase hex".to_string(),
            ));
        }
        let expected = blake3_hex(payload.as_bytes());
        if trailer_val.payload_blake3 != expected {
            return Err(DirCapError::DigestMismatch {
                expected,
                found: trailer_val.payload_blake3,
            });
        }
        let parsed: CapPayload =
            toml::from_str(payload).map_err(|e| DirCapError::Toml(e.to_string()))?;
        // Canonical re-encode gate: the handed payload must BE the canonical
        // encoding of its own value. Refuses every non-canonical spelling that
        // parses to the same capability (integer forms, spacing, key order, and
        // comments), even when its digest is honestly sealed over the handed bytes.
        let canonical = toml::to_string(&parsed).map_err(|e| DirCapError::Toml(e.to_string()))?;
        if canonical != payload {
            return Err(DirCapError::BadDigestTrailer(
                "payload is not the canonical encoding of its value".to_string(),
            ));
        }
        // Exact-suffix law: nothing may trail the digest line — the document ends
        // exactly with the canonical trailer bytes.
        let expect_trailer =
            format!("[cap_digest]\npayload_blake3 = \"{}\"\n", trailer_val.payload_blake3);
        if &document[idx..] != expect_trailer {
            return Err(DirCapError::BadDigestTrailer(
                "trailer is not the exact canonical document suffix".to_string(),
            ));
        }
        if parsed.schema_version != SCHEMA_VERSION {
            return Err(DirCapError::UnsupportedSchemaVersion {
                found: parsed.schema_version,
                supported: SCHEMA_VERSION,
            });
        }
        if parsed.cap.directory.is_empty() {
            return Err(DirCapError::EmptyDirectory);
        }
        let mask = CweUnlockMask::from_le_bytes(parsed.cap.mask_bytes)?;
        let mut prev: Option<u8> = None;
        let mut or_acc: u32 = 0;
        for u in &parsed.cap.unlocks {
            if cwe_for_bit(u.bit) != Some(u.cwe) {
                return Err(DirCapError::BitCweMismatch { bit: u.bit, cwe: u.cwe });
            }
            if u.expires_epoch_ns == 0 {
                // Inclusive boundary: an unlock with `expires_epoch_ns == 0` is
                // expired at now == 0, i.e. at every instant. Born-expired state
                // cannot decode as active unlock state.
                return Err(DirCapError::BornExpiredUnlock { bit: u.bit });
            }
            if let Some(p) = prev {
                if u.bit <= p {
                    return Err(DirCapError::UnsortedUnlock { bit: u.bit });
                }
            }
            prev = Some(u.bit);
            or_acc |= 1u32 << u.bit;
        }
        if or_acc != mask.bits() {
            return Err(DirCapError::InconsistentMask { mask: parsed.cap.mask_bytes });
        }
        Ok(Self { directory: parsed.cap.directory, mask, unlocks: parsed.cap.unlocks })
    }
}

/// Warranty law (CTQ-G06) in function form, mirroring the fmam-abi contract.
#[inline]
#[must_use]
pub fn warranty_eligible(cap: &DirCap) -> bool {
    cap.warranty_eligible()
}

// ---------------------------------------------------------------------------
// Wire document shapes (private)
// ---------------------------------------------------------------------------

const DIGEST_HEADER: &str = "[cap_digest]\n";

#[derive(Serialize, Deserialize)]
struct CapPayload {
    schema_version: u8,
    cap: DirCapWire,
}

#[derive(Serialize, Deserialize)]
struct DirCapWire {
    directory: String,
    mask_bytes: [u8; CWE_UNLOCK_MASK_BYTES],
    #[serde(default)]
    unlocks: Vec<DirUnlock>,
}

#[derive(Serialize, Deserialize)]
struct DigestTrailer {
    payload_blake3: String,
}
