# Signing-key rotation (2026-09-24)

Recorded 2026-09-24 (fleet key scan after the single-repo migration). Base `94d8a1b64063` of `star-toml`.
The `.ggen/keys` ggen keypair (added in f1cd924) leaves git tracking in f4abc25, and a key-directory
`.gitignore` now covers both halves. Unlike the sibling fleet-rotation records (mmdio, rocket-craft), these
keys were **never pushed**: no remote branch contains them, so no third party ever had them. They are
untracked, not rotated — no revocation was required — and the same pair continues in this checkout, now
untracked.

A fresh clone carries no keys: its first `ggen sync` refuses with [FM-KEY-010/011] until per-checkout keys
are provisioned (ggen generates a pair on first use; see `.ggen/keys/.gitignore` for the rationale).

| key dir | untracked private key sha256 | untracked public key sha256 | new public key |
|---|---|---|---|
| `.ggen/keys` | `806f94f902dd4ec18dc4143a64dd8d5694acaad7b75320f26e92bb477490b48f` | `b6947d4d2d2152bd85c8039860688a938d60002a7d0add8377ae08ac5a15376b` | none — same pair continues in this checkout (never pushed, so never rotated) |
