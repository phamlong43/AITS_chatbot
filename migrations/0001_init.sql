-- Draft schema mirroring data/db.json (timeline B1.2). Not applied anywhere yet.

CREATE TABLE users (
    id            TEXT PRIMARY KEY,
    username      TEXT UNIQUE,
    email         TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('admin', 'user')),
    provider      TEXT NOT NULL CHECK (provider IN ('local', 'otp', 'ldap', 'google')),
    active        BOOLEAN NOT NULL DEFAULT TRUE,
    password_hash TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE departments (
    id          TEXT PRIMARY KEY,            -- slug, also the RAG tenant id
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_by  TEXT NOT NULL REFERENCES users (id),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    department_id TEXT NOT NULL REFERENCES departments (id) ON DELETE CASCADE,
    user_id       TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role          TEXT NOT NULL CHECK (role IN ('owner', 'member')),
    joined_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (department_id, user_id)
);

CREATE TABLE documents (
    id            TEXT PRIMARY KEY,          -- = media_id in ai-core
    department_id TEXT NOT NULL REFERENCES departments (id) ON DELETE CASCADE,
    file_name     TEXT NOT NULL,
    size_bytes    BIGINT NOT NULL,
    uploaded_by   TEXT NOT NULL REFERENCES users (id),
    status        TEXT NOT NULL CHECK (status IN ('PENDING_APPROVAL', 'PUBLISHED', 'REJECTED')),
    reject_reason TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX documents_department_idx ON documents (department_id);

CREATE TABLE refresh_tokens (
    token_hash TEXT PRIMARY KEY,             -- sha256 of the opaque refresh token
    user_id    TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ
);

CREATE TABLE otp_challenges (
    email        TEXT PRIMARY KEY,
    code_hash    TEXT NOT NULL,
    expires_at   TIMESTAMPTZ NOT NULL,
    attempts     INT NOT NULL DEFAULT 0,
    last_sent_at TIMESTAMPTZ NOT NULL
);
