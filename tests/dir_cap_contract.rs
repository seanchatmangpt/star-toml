// SPDX-License-Identifier: MIT
//! GAP-06 contract and adversarial tests for `src/dir_cap.rs` (wave lane L14).
//!
//! Subject binding: the module is compiled from the exact landed file bytes via
//! `#[path]`, so every test below executes the file on disk, not a copy.

#[path = "../src/dir_cap.rs"]
mod dir_cap;

use dir_cap::{
    admit, cwe_bit_index, cwe_for_bit, warranty_eligible, ActiveCwes, CweUnlockMask, DirCap,
    DirCapDraft, DirCapError, DirLease, UnlockToken, CWE_BIT_TABLE, RESERVED_CWE_BITS,
    VALID_CWE_BITS,
};

const ALPHA: &str = "/srv/aleph";
const BETA: &str = "/srv/beta";
const WAIVER: [u8; 32] = [0xA5; 32];
const EXPIRES: u64 = 1_760_000_000_000_000_000;
const NOW: u64 = EXPIRES - 1;
/// 64-char lowercase hex body (`a5` x 32) for hand-built documents.
const HEX64: &str = "a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5";

fn lease(directory: &str, cwe: u16) -> DirLease {
    DirLease::mint(directory, cwe, EXPIRES, WAIVER, NOW).expect("lease mints inside its window")
}

/// blake3 hex of `payload`, mirroring the module's trailer computation.
fn payload_digest(payload: &str) -> String {
    dir_cap_digest(payload.as_bytes())
}

// Re-export a tiny digest helper from the test's own view of blake3.
fn dir_cap_digest(bytes: &[u8]) -> String {
    use blake3::Hasher;
    let mut h = Hasher::new();
    h.update(bytes);
    h.finalize().to_hex().to_string()
}

/// Hand-build a document with a CORRECT digest over the given payload, so structural
/// gates (not the digest gate) are what refuse it.
fn sealed_document(payload: &str) -> String {
    format!("{payload}[cap_digest]\npayload_blake3 = \"{}\"\n", payload_digest(payload))
}

#[test]
fn cwe_bit_table_is_the_ratified_map() {
    assert_eq!(VALID_CWE_BITS, 0x0000_03FF);
    assert_eq!(RESERVED_CWE_BITS, !VALID_CWE_BITS);
    for (bit, cwe) in CWE_BIT_TABLE {
        assert_eq!(cwe_bit_index(cwe), Some(bit), "cwe {cwe}");
        assert_eq!(cwe_for_bit(bit), Some(cwe), "bit {bit}");
    }
    // bijection: no shared bits, no shared CWE ids
    for i in 0..CWE_BIT_TABLE.len() {
        for j in (i + 1)..CWE_BIT_TABLE.len() {
            assert_ne!(CWE_BIT_TABLE[i].0, CWE_BIT_TABLE[j].0);
            assert_ne!(CWE_BIT_TABLE[i].1, CWE_BIT_TABLE[j].1);
        }
    }
    // unratified ids and reserved bits map to nothing
    assert_eq!(cwe_bit_index(80), None);
    assert_eq!(cwe_bit_index(0), None);
    assert_eq!(cwe_bit_index(12345), None);
    assert_eq!(cwe_for_bit(10), None);
    assert_eq!(cwe_for_bit(31), None);
    assert_eq!(cwe_for_bit(255), None);
}

#[test]
fn mask_wire_layout_is_little_endian_and_gate_refuses_reserved() {
    assert_eq!(CweUnlockMask::CLEAR.to_le_bytes(), [0, 0, 0, 0]);
    // bit i -> byte i>>3, bit i&7
    for (bit, cwe) in CWE_BIT_TABLE {
        let mut bytes = [0u8; 4];
        bytes[bit as usize / 8] = 1 << (bit % 8);
        let mask = CweUnlockMask::from_le_bytes(bytes)
            .unwrap_or_else(|e| panic!("ratified bit {bit} (CWE-{cwe}) refused: {e}"));
        assert_eq!(mask.bits(), 1u32 << bit);
        assert_eq!(mask.mask_bytes(), bytes);
        assert_eq!(CweUnlockMask::from_le_bytes(mask.to_le_bytes()), Ok(mask));
        assert_eq!(mask.active_cwes().next(), Some(cwe));
    }
    assert_eq!(CweUnlockMask::from_le_bytes([1, 0, 0, 0]).unwrap().bits(), 1);
    assert_eq!(CweUnlockMask::from_le_bytes([0, 2, 0, 0]).unwrap().bits(), 1 << 9);
    // every reserved bit refuses, alone or combined with a valid bit
    for bit in 10u32..32 {
        let raw = 1u32 << bit;
        assert_eq!(
            CweUnlockMask::from_le_bytes(raw.to_le_bytes()),
            Err(DirCapError::ReservedBit { bit: bit as u8 }),
            "reserved bit {bit} must refuse"
        );
        let combined = 1u32 | raw;
        assert!(matches!(
            CweUnlockMask::from_le_bytes(combined.to_le_bytes()),
            Err(DirCapError::ReservedBit { .. })
        ));
    }
    assert_eq!(
        CweUnlockMask::from_le_bytes(RESERVED_CWE_BITS.to_le_bytes()),
        Err(DirCapError::ReservedBit { bit: 10 })
    );
}

#[test]
fn mask_is_clear_exactly_when_warranty_eligible_per_mapped_bit() {
    let clear = DirCapDraft::new(ALPHA).seal();
    assert!(clear.mask().is_clear());
    assert!(clear.is_clear());
    assert!(warranty_eligible(&clear));
    assert_eq!(clear.active_cwes().next(), None);

    // each single ratified bit voids the warranty for its exact CWE
    macro_rules! single_unlock {
        ($cwe:literal, $bit:literal) => {{
            let mut draft = DirCapDraft::new(ALPHA);
            let token: UnlockToken<$cwe> =
                admit::<$cwe>(&lease(ALPHA, $cwe), true, NOW).expect("admitted inside window");
            token.apply(&mut draft).expect("same directory");
            let cap = draft.seal();
            assert_eq!(cap.mask().bits(), 1u32 << $bit, "bit layout for CWE-{}", $cwe);
            assert_eq!(cap.active_cwes().next(), Some($cwe));
            assert!(!cap.is_clear());
            assert!(!warranty_eligible(&cap), "CWE-{} unlock must void warranty", $cwe);
            cap
        }};
    }
    let caps = [
        single_unlock!(79, 0),
        single_unlock!(78, 1),
        single_unlock!(89, 2),
        single_unlock!(22, 3),
        single_unlock!(352, 4),
        single_unlock!(434, 5),
        single_unlock!(502, 6),
        single_unlock!(915, 7),
        single_unlock!(94, 8),
        single_unlock!(200, 9),
    ];
    // size_hint is exact for the iterator
    for cap in &caps {
        let mut it: ActiveCwes = cap.active_cwes();
        assert_eq!(it.size_hint(), (1, Some(1)));
        assert!(it.next().is_some());
        assert_eq!(it.size_hint(), (0, Some(0)));
        assert_eq!(it.next(), None);
    }
    // revoking the only unlock restores the warranty-eligible state
    for cap in caps {
        let mut c = cap.clone();
        assert!(c.revoke(cap.active_cwes().next().expect("one unlock")));
        assert!(c.is_clear());
        assert!(warranty_eligible(&c));
        // revoking an inactive/unratified cwe is a no-op answer
        assert!(!c.revoke(79));
        assert!(!c.revoke(12345));
    }
}

#[test]
fn expiry_boundary_is_inclusive_and_expired_leases_cannot_be_constructed() {
    // mint inside the window works
    assert!(DirLease::mint(ALPHA, 89, EXPIRES, WAIVER, EXPIRES - 1).is_ok());
    // inclusive boundary: now == expires is expired, at mint and at admit
    assert_eq!(
        DirLease::mint(ALPHA, 89, EXPIRES, WAIVER, EXPIRES),
        Err(DirCapError::ExpiredLease {
            now_epoch_ns: EXPIRES,
            expires_epoch_ns: EXPIRES
        })
    );
    assert!(matches!(
        DirLease::mint(ALPHA, 89, EXPIRES, WAIVER, EXPIRES + 1),
        Err(DirCapError::ExpiredLease { .. })
    ));
    // zero expiry is always expired (now >= 0), fail-closed
    assert!(matches!(
        DirLease::mint(ALPHA, 89, 0, WAIVER, 0),
        Err(DirCapError::ExpiredLease { .. })
    ));
    // admit inside window works, at and past the boundary refuses
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, EXPIRES - 1)
        .expect("inside window")
        .apply(&mut draft)
        .expect("same directory");
    assert!(matches!(
        admit::<89>(&lease(ALPHA, 89), true, EXPIRES),
        Err(DirCapError::ExpiredLease { .. })
    ));
    assert!(matches!(
        admit::<89>(&lease(ALPHA, 89), true, EXPIRES + 1),
        Err(DirCapError::ExpiredLease { .. })
    ));
    // refusal order: wrong CWE beats not-admitted beats expiry
    assert!(matches!(
        admit::<78>(&lease(ALPHA, 89), false, EXPIRES + 1),
        Err(DirCapError::CweMismatch {
            lease_cwe: 89,
            requested_cwe: 78
        })
    ));
    assert_eq!(
        admit::<89>(&lease(ALPHA, 89), false, NOW).unwrap_err(),
        DirCapError::NotAdmitted
    );
    // a decoded document reports its expiry honestly
    let doc = draft.seal().to_cap_string().expect("canonical document");
    let cap = DirCap::from_cap_string(&doc).expect("verified document");
    assert_eq!(cap.expires_epoch_ns(), Some(EXPIRES));
    assert!(!cap.is_expired(EXPIRES - 1));
    assert!(cap.is_expired(EXPIRES));
    assert!(!DirCapDraft::new(BETA).seal().is_expired(u64::MAX));
}

#[test]
fn unratified_cwes_and_reserved_bits_cannot_be_expressed_through_any_path() {
    // mint refuses unratified ids
    assert!(matches!(
        DirLease::mint(ALPHA, 12345, EXPIRES, WAIVER, NOW),
        Err(DirCapError::UnratifiedCwe { cwe: 12345 })
    ));
    // a hand-forged lease for an unratified id cannot admit a token
    let forged = DirLease {
        directory: ALPHA.to_string(),
        cwe: 12345,
        expires_epoch_ns: EXPIRES,
        waiver_blake3: WAIVER,
    };
    assert!(matches!(
        admit::<12345>(&forged, true, NOW),
        Err(DirCapError::UnratifiedCwe { cwe: 12345 })
    ));
    // a ratified token cannot be minted from a mismatched lease
    assert!(matches!(
        admit::<78>(&lease(ALPHA, 89), true, NOW),
        Err(DirCapError::CweMismatch { .. })
    ));
    // a structurally valid document carrying a reserved mask byte, with a CORRECT
    // digest, is refused by the mask gate — not just by the digest gate
    let payload = "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [0, 4, 0, 0]\nunlocks = []\n";
    let doc = sealed_document(payload);
    assert!(matches!(
        DirCap::from_cap_string(&doc),
        Err(DirCapError::ReservedBit { bit: 10 })
    ));
}

#[test]
fn round_trip_is_byte_exact() {
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    admit::<79>(&lease(ALPHA, 79), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    let cap = draft.seal();
    // canonical order: unlocks ascending by bit
    let bits: Vec<u8> = cap.unlocks().iter().map(|u| u.bit).collect();
    assert_eq!(bits, [0, 2]);

    let doc = cap.to_cap_string().expect("canonical document");
    let back = DirCap::from_cap_string(&doc).expect("verified document");
    assert_eq!(back, cap);
    assert_eq!(back.to_cap_string().expect("canonical document"), doc);

    // the empty (warranty-eligible) capability round-trips too
    let empty = DirCapDraft::new(BETA).seal();
    let edoc = empty.to_cap_string().expect("canonical document");
    let eback = DirCap::from_cap_string(&edoc).expect("verified document");
    assert_eq!(eback, empty);
    assert_eq!(eback.to_cap_string().expect("canonical document"), edoc);
    assert!(warranty_eligible(&eback));

    // document shape: payload then digest trailer over exactly the payload bytes
    let idx = edoc.find("[cap_digest]\n").expect("trailer present");
    let payload = &edoc[..idx];
    assert_eq!(payload_digest(payload), {
        let start = idx + "[cap_digest]\n".len();
        let line = &edoc[start..];
        let quoted = line.trim_start_matches("payload_blake3 = \"").trim_end_matches("\"\n");
        quoted.to_string()
    });
    assert!(edoc.contains("[cap]\ndirectory = \"/srv/beta\"\nmask_bytes = [0, 0, 0, 0]"));
}

#[test]
fn a_lease_cannot_move_to_a_second_directory() {
    let l89 = lease(ALPHA, 89);
    let mut alpha = DirCapDraft::new(ALPHA);
    admit::<89>(&l89, true, NOW)
        .expect("admitted")
        .apply(&mut alpha)
        .expect("same directory");

    // the same lease, admitted again and applied into another directory, refuses
    let mut beta = DirCapDraft::new(BETA);
    assert_eq!(
        admit::<89>(&l89, true, NOW)
            .expect("admission re-runs on the lease, not the directory")
            .apply(&mut beta),
        Err(DirCapError::DirectoryMismatch {
            lease_directory: ALPHA.to_string(),
            draft_directory: BETA.to_string()
        })
    );
    // the refusal left no residue: beta is still clean and warranty-eligible
    assert!(beta.unlocks().is_empty());
    let bcap = beta.seal();
    assert!(bcap.mask().is_clear());
    assert!(warranty_eligible(&bcap));

    // the token itself names its directory before it is consumed
    let token = admit::<89>(&l89, true, NOW).expect("admitted");
    assert_eq!(token.directory(), ALPHA);
    assert_eq!(token.cwe(), 89);
    assert_eq!(token.bit_index(), 2);
    assert_eq!(token.waiver_blake3(), &WAIVER);

    // serialized capabilities stay directory-bound
    let adoc = alpha.seal().to_cap_string().expect("canonical document");
    let acap = DirCap::from_cap_string(&adoc).expect("verified document");
    assert_eq!(acap.directory(), ALPHA);
}

#[test]
fn a_second_unlock_of_the_same_cwe_is_refused() {
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    assert_eq!(
        admit::<89>(&lease(ALPHA, 89), true, NOW)
            .expect("second admission succeeds; second application cannot")
            .apply(&mut draft),
        Err(DirCapError::DuplicateUnlock { cwe: 89 })
    );
    // exactly one unlock recorded, mask still exactly one bit
    assert_eq!(draft.unlocks().len(), 1);
    assert_eq!(draft.mask().active_bit_count(), 1);
}

#[test]
fn decode_refuses_structurally_corrupt_documents_with_correct_digests() {
    let body = "expires_epoch_ns = 42\nwaiver_blake3 = \"HEX64\"\n";
    // (a) unlocks out of ascending bit order
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [5, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 2\ncwe = 89\n{body}\n[[cap.unlocks]]\nbit = 0\ncwe = 79\n{body}"
    );
    let payload = payload.replace("HEX64", HEX64);
    assert!(matches!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::UnsortedUnlock { bit: 0 })
    ));

    // (b) mask disagrees with the unlock table
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [1, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 2\ncwe = 89\n{body}"
    );
    let payload = payload.replace("HEX64", HEX64);
    assert_eq!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::InconsistentMask { mask: [1, 0, 0, 0] })
    );

    // (c) bit does not map to the declared CWE
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [1, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 0\ncwe = 89\n{body}"
    );
    let payload = payload.replace("HEX64", HEX64);
    assert!(matches!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::BitCweMismatch { bit: 0, cwe: 89 })
    ));

    // (d) wrong schema_version
    let payload = format!(
        "schema_version = 2\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [0, 0, 0, 0]\nunlocks = []\n"
    );
    assert_eq!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::UnsupportedSchemaVersion { found: 2, supported: 1 })
    );

    // (e) non-hex waiver digest fails at parse, not silently
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [1, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 0\ncwe = 79\nexpires_epoch_ns = 42\nwaiver_blake3 = \"{}\"\n",
        "zz".repeat(32)
    );
    assert!(matches!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::Toml(_))
    ));
}

#[test]
fn missing_or_corrupt_digest_trailer_is_refused() {
    let doc = DirCapDraft::new(ALPHA).seal().to_cap_string().expect("document");
    // no trailer at all
    let idx = doc.find("[cap_digest]\n").expect("trailer present");
    assert_eq!(
        DirCap::from_cap_string(&doc[..idx]),
        Err(DirCapError::MissingDigestTrailer)
    );
    // malformed trailer value
    let tampered = format!(
        "{}[cap_digest]\npayload_blake3 = \"not-hex\"\n",
        &doc[..idx]
    );
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::BadDigestTrailer(_))
    ));
    // wrong digest
    let tampered = format!(
        "{}[cap_digest]\npayload_blake3 = \"{}\"\n",
        &doc[..idx],
        "ab".repeat(32)
    );
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::DigestMismatch { .. })
    ));
}

#[test]
fn one_bit_flip_anywhere_in_the_serialized_form_fails_validation() {
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    admit::<200>(&lease(ALPHA, 200), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    let doc = draft.seal().to_cap_string().expect("canonical document");
    let bytes = doc.as_bytes();

    let mut flips = 0usize;
    for (i, byte) in bytes.iter().enumerate() {
        for b in 0..8u8 {
            let mut mutated = bytes.to_vec();
            mutated[i] = byte ^ (1 << b);
            let refused = match String::from_utf8(mutated) {
                // not even valid UTF-8: refuses to be a document at all
                Err(_) => true,
                Ok(s) => DirCap::from_cap_string(&s).is_err(),
            };
            assert!(
                refused,
                "flip at byte {i} bit {b} produced an accepted document: {:?}",
                doc.get(..64)
            );
            flips += 1;
        }
    }
    assert_eq!(flips, doc.len() * 8, "exhaustive single-bit coverage");

    // targeted: a semantic tamper that still parses as TOML is caught by the digest
    // gate, not by the parser
    let tampered = doc
        .replacen(&format!("expires_epoch_ns = {EXPIRES}"), &format!("expires_epoch_ns = {}", EXPIRES + 1), 1);
    assert_ne!(tampered, doc);
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::DigestMismatch { .. })
    ));
}

#[test]
fn repo_schema_engine_validates_the_cap_document() {
    use star_toml::Schema;

    let schema = Schema::new()
        .field("schema_version").range_i64(1, 1).done()
        .section(
            "cap",
            Schema::new()
                .field("directory").non_empty().done()
                .field("mask_bytes").required().done(),
        )
        .section(
            "cap_digest",
            Schema::new().field("payload_blake3").required().done(),
        );
    // anti-vacuity: the schema actually declares constraints
    assert!(schema.constraint_count() >= 4);

    let doc = DirCapDraft::new(ALPHA).seal().to_cap_string().expect("document");
    schema
        .validate_str(&doc)
        .expect("a well-formed capability document passes the repo schema");

    // corrupted schema_version is refused by the declarative engine
    let bad_version = doc.replace("schema_version = 1", "schema_version = 2");
    assert_ne!(bad_version, doc);
    let errs = schema.validate_str(&bad_version).expect_err("version gate");
    assert!(errs.errors().iter().any(|e| e.loc.to_string() == "schema_version"));

    // emptied directory is refused by the declarative engine
    let bad_dir = doc.replace("directory = \"/srv/aleph\"", "directory = \"\"");
    assert_ne!(bad_dir, doc);
    let errs = schema.validate_str(&bad_dir).expect_err("directory gate");
    assert!(errs.errors().iter().any(|e| e.loc.to_string() == "cap.directory"));

    // and the module's own decode refuses the same corruptions
    assert!(DirCap::from_cap_string(&bad_dir).is_err());
    let removed_digest = doc.replace("payload_blake3", "payload_sha256");
    assert!(DirCap::from_cap_string(&removed_digest).is_err());
}

// ---------------------------------------------------------------------------
// C05-DC-1 falsifiers: canonical-strict decode. Each test names the one-line
// module mutant it kills; removing that line must turn the test red.
// ---------------------------------------------------------------------------

#[test]
fn trailing_bytes_after_the_trailer_are_refused() {
    // Kills mutant M-SUFFIX (exact-suffix gate disabled: `if false &&` on the
    // document-suffix comparison in `from_cap_string`): proven in scratch — with
    // the gate off, this appended garbage was accepted (C05 executed proof a
    // against the pre-F05 code).
    let doc = DirCapDraft::new(ALPHA).seal().to_cap_string().expect("document");
    let tampered = format!("{doc}# court-tamper: arbitrary trailing bytes\n");
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::BadDigestTrailer(_))
    ));
    // a trailing extra TOML key is equally refused: the document ends exactly with
    // the trailer
    let tampered = format!("{doc}extra = 1\n");
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::BadDigestTrailer(_))
    ));
}

#[test]
fn a_shadow_trailer_cannot_reanchor_the_verified_payload() {
    // Defense-in-depth pin: the pre-F05 decode (whole-function revert to the
    // `rfind` anchor — the mutant the C05 court executed as proof b) accepted this
    // document. Under the current law NO single gate is solely responsible: the
    // duplicate-header scan, the TOML duplicate-key rule on the trailer, the
    // exact-suffix gate, and the canonical re-encode gate each refuse it
    // independently (scratch-proven: disabling the suffix or duplicate gate alone
    // leaves this green — a later layer still refuses), so removing any ONE line
    // does not flip this test; only the full revert does.
    let doc = DirCapDraft::new(ALPHA).seal().to_cap_string().expect("document");
    let shadow_payload = format!("{doc}# ");
    let shadow = format!(
        "{doc}# [cap_digest]\npayload_blake3 = \"{}\"\n",
        payload_digest(&shadow_payload)
    );
    assert!(matches!(
        DirCap::from_cap_string(&shadow),
        Err(DirCapError::BadDigestTrailer(_))
    ));
}

#[test]
fn a_corrupt_trailer_with_a_shadow_trailer_is_refused() {
    // Kills two scratch-proven mutants: M-ANCHOR (`find` reverted to `rfind` —
    // the LAST header re-anchors onto the shadow trailer and the pinned refusal
    // variant changes) and M-DUPSCAN (duplicate-header scan disabled with
    // `if false &&`). Under both, the C05 executed proof (c) applies: a visibly
    // corrupt trailer plus a valid shadow trailer behind it decoded to the
    // genuine capability.
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    let doc = draft.seal().to_cap_string().expect("document");
    let idx = doc.find("[cap_digest]\n").expect("trailer present");
    let payload = &doc[..idx];
    let forged = format!(
        "{payload}[cap_digest]\npayload_blake3 = \"{}\"\n[cap_digest]\npayload_blake3 = \"{}\"\n",
        "d".repeat(64),
        payload_digest(payload)
    );
    // the duplicate-header gate fires first (it precedes the digest gate by
    // design): the shadow trailer can never re-anchor the verified window
    assert!(matches!(
        DirCap::from_cap_string(&forged),
        Err(DirCapError::BadDigestTrailer(_))
    ));
}

#[test]
fn non_canonical_payload_encodings_are_refused_even_with_honest_digests() {
    // Kills mutant M2 (removal of the canonical re-encode gate in
    // `from_cap_string`): both documents below parse to a valid capability and
    // carry an honestly sealed digest over their own bytes, yet are not the
    // canonical encoding (C05 executed proof d: alternate integer forms decode to
    // the same value).
    let payload = "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [0,4,0,0]\nunlocks = []\n";
    let doc = sealed_document(payload);
    assert!(matches!(
        DirCap::from_cap_string(&doc),
        Err(DirCapError::BadDigestTrailer(_))
    ));

    // hexadecimal integer forms are TOML-legal but not canonical
    let payload =
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [0x00, 0x04, 0x00, 0x00]\nunlocks = []\n";
    let doc = sealed_document(payload);
    assert!(matches!(
        DirCap::from_cap_string(&doc),
        Err(DirCapError::BadDigestTrailer(_))
    ));

    // a stray comment inside the payload is equally non-canonical
    let payload = "schema_version = 1\n\n# sneaky\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [0, 0, 0, 0]\nunlocks = []\n";
    let doc = sealed_document(payload);
    assert!(matches!(
        DirCap::from_cap_string(&doc),
        Err(DirCapError::BadDigestTrailer(_))
    ));
}

#[test]
fn an_empty_directory_and_a_born_expired_unlock_do_not_decode() {
    // Kills mutant M3 (removal of the `cap.directory` non-empty guard): the empty
    // directory decoded fine with an honest digest (C05 executed proof, DC-2).
    let payload = "schema_version = 1\n\n[cap]\ndirectory = \"\"\nmask_bytes = [0, 0, 0, 0]\nunlocks = []\n";
    assert_eq!(
        DirCap::from_cap_string(&sealed_document(payload)),
        Err(DirCapError::EmptyDirectory)
    );

    // Kills mutant M4 (removal of the born-expired guard in the unlock loop): an
    // unlock with `expires_epoch_ns == 0` is expired at every instant under the
    // inclusive boundary and decoded fine with an honest digest (C05 executed
    // proof, DC-2).
    let body = format!("expires_epoch_ns = 0\nwaiver_blake3 = \"{HEX64}\"\n");
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [4, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 2\ncwe = 89\n{body}"
    );
    assert_eq!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::BornExpiredUnlock { bit: 2 })
    );

    // the born-expired law is not just an artifact of ordering: a valid unlock
    // followed by a born-expired one still refuses, naming the offending bit
    let body = format!(
        "expires_epoch_ns = {EXPIRES}\nwaiver_blake3 = \"{HEX64}\"\n"
    );
    let payload = format!(
        "schema_version = 1\n\n[cap]\ndirectory = \"/srv/aleph\"\nmask_bytes = [5, 0, 0, 0]\n\n[[cap.unlocks]]\nbit = 0\ncwe = 79\n{body}\n[[cap.unlocks]]\nbit = 2\ncwe = 89\nexpires_epoch_ns = 0\nwaiver_blake3 = \"{HEX64}\"\n"
    );
    assert_eq!(
        DirCap::from_cap_string(&sealed_document(&payload)),
        Err(DirCapError::BornExpiredUnlock { bit: 2 })
    );
}

#[test]
fn canonical_decode_accepts_the_sealed_form_and_still_refuses_semantic_tampering() {
    // Positive control for the canonical-strict law: every previously-admitted
    // canonical document still decodes, and the digest gate still catches semantic
    // edits (the M2/M1 mutants must not turn this green test red the other way).
    let mut draft = DirCapDraft::new(ALPHA);
    admit::<89>(&lease(ALPHA, 89), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    admit::<22>(&lease(ALPHA, 22), true, NOW)
        .expect("admitted")
        .apply(&mut draft)
        .expect("same directory");
    let cap = draft.seal();
    let doc = cap.to_cap_string().expect("canonical document");
    let back = DirCap::from_cap_string(&doc).expect("canonical document decodes");
    assert_eq!(back, cap);

    // semantic tamper with a stale digest is still a digest mismatch
    let tampered = doc.replacen("cwe = 89", "cwe = 22", 1);
    assert_ne!(tampered, doc);
    assert!(matches!(
        DirCap::from_cap_string(&tampered),
        Err(DirCapError::DigestMismatch { .. })
    ));
}
