-- Full-text tier for ai-core (PostgreSQL on the DGX). Complete extracted text of every document and every
-- spreadsheet row — the in-memory/vector index only holds what is needed to *find* documents; agent tools
-- (grep_documents, read_document, query_sheet) read the complete data here. Idempotent.

CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS unaccent;

-- immutable wrapper so unaccent() can be used in an index expression; `SET search_path` stops the planner
-- from inlining the body (inlining would expose the STABLE unaccent() and the index would be rejected)
CREATE OR REPLACE FUNCTION ft_fold(t text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    SET search_path = public, pg_temp
    AS $$ SELECT lower(public.unaccent('public.unaccent'::regdictionary, t)) $$;

CREATE TABLE IF NOT EXISTS ft_documents (
    media_id   text PRIMARY KEY,
    tenant_id  text NOT NULL,
    file_name  text NOT NULL,
    path       text,
    acl_mode   text NOT NULL DEFAULT 'open',          -- open | acl
    allow      text[] NOT NULL DEFAULT '{}',           -- Windows SIDs allowed to read
    deny       text[] NOT NULL DEFAULT '{}',
    parts      integer NOT NULL DEFAULT 0,
    chars      bigint NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ft_documents_tenant ON ft_documents (tenant_id);
CREATE INDEX IF NOT EXISTS ft_documents_allow ON ft_documents USING gin (allow);

-- complete text, one row per part (PDF page / sheet block / document section), in reading order
CREATE TABLE IF NOT EXISTS ft_text (
    media_id  text NOT NULL REFERENCES ft_documents (media_id) ON DELETE CASCADE,
    part      integer NOT NULL,
    page      integer,
    label     text,                                    -- e.g. "Sheet 1" / heading
    body      text NOT NULL,
    PRIMARY KEY (media_id, part)
);
CREATE INDEX IF NOT EXISTS ft_text_trgm ON ft_text USING gin (ft_fold(body) gin_trgm_ops);

-- spreadsheets: every row, cells as text[] (first row of a sheet = header when present)
CREATE TABLE IF NOT EXISTS ft_sheet (
    media_id  text NOT NULL REFERENCES ft_documents (media_id) ON DELETE CASCADE,
    sheet     integer NOT NULL,
    name      text NOT NULL,
    columns   text[] NOT NULL DEFAULT '{}',
    rows      integer NOT NULL DEFAULT 0,
    PRIMARY KEY (media_id, sheet)
);
CREATE TABLE IF NOT EXISTS ft_sheet_row (
    media_id  text NOT NULL,
    sheet     integer NOT NULL,
    row_no    integer NOT NULL,
    cells     text[] NOT NULL,
    PRIMARY KEY (media_id, sheet, row_no),
    FOREIGN KEY (media_id, sheet) REFERENCES ft_sheet (media_id, sheet) ON DELETE CASCADE
);
-- array_to_string() is STABLE ⇒ wrap it (same no-inline trick as ft_fold)
CREATE OR REPLACE FUNCTION ft_fold_cells(c text[]) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    SET search_path = public, pg_temp
    AS $$ SELECT ft_fold(array_to_string(c, ' | ')) $$;
CREATE INDEX IF NOT EXISTS ft_sheet_row_trgm ON ft_sheet_row USING gin (ft_fold_cells(cells) gin_trgm_ops);
