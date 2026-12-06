-- Members and their passkeys.

CREATE TABLE member (
    id          INTEGER PRIMARY KEY,
    username    TEXT NOT NULL UNIQUE COLLATE NOCASE,
    email       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    -- 'initials' or a bundled image key (ticket 11).
    avatar      TEXT NOT NULL DEFAULT 'initials',
    -- WebAuthn user handle, a UUID; stored on the member's authenticators.
    user_handle TEXT NOT NULL UNIQUE,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE passkey (
    id            INTEGER PRIMARY KEY,
    member_id     INTEGER NOT NULL REFERENCES member(id) ON DELETE CASCADE,
    -- Credential id as lowercase hex, unique across all members.
    credential_id TEXT NOT NULL UNIQUE,
    -- Serialized webauthn-rs Passkey (JSON).
    passkey       TEXT NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX passkey_member_id ON passkey(member_id);
