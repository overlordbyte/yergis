CREATE EXTENSION IF NOT EXISTS postgis;
CREATE SCHEMA IF NOT EXISTS yergis;
-- YerGIS o'zi yaratgan ma'lumot jadvallari shu yerda turadi.
CREATE SCHEMA IF NOT EXISTS gis;

CREATE TABLE yergis.roles (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name         text NOT NULL UNIQUE,
    capabilities text[] NOT NULL DEFAULT '{}',
    builtin      boolean NOT NULL DEFAULT false
);

INSERT INTO yergis.roles (name, capabilities, builtin) VALUES
    ('Administrator', '{manage_users,manage_layers,edit_features}', true),
    ('Nashriyotchi',  '{manage_layers,edit_features}', true),
    ('Muharrir',      '{edit_features}', true),
    ('Kuzatuvchi',    '{}', true);

CREATE TABLE yergis.users (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username      text NOT NULL UNIQUE CHECK (username = lower(username)),
    full_name     text NOT NULL DEFAULT '',
    password_hash text NOT NULL,
    role_id       bigint NOT NULL REFERENCES yergis.roles,
    active        boolean NOT NULL DEFAULT true,
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE yergis.sessions (
    token_hash bytea PRIMARY KEY,
    user_id    bigint NOT NULL REFERENCES yergis.users ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);
CREATE INDEX ON yergis.sessions (user_id);

-- Guruh va qatlamlar bitta daraxtda: jadvali bo'lmagan yozuv – guruh.
CREATE TABLE yergis.layers (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name          text NOT NULL UNIQUE,
    title         text NOT NULL,
    description   text NOT NULL DEFAULT '',
    parent_id     bigint REFERENCES yergis.layers ON DELETE SET NULL,
    sort_order    integer NOT NULL DEFAULT 0,
    visibility    text NOT NULL DEFAULT 'restricted'
                  CHECK (visibility IN ('public', 'authenticated', 'restricted')),
    editable      boolean NOT NULL DEFAULT false,
    style         jsonb NOT NULL,
    min_zoom      integer NOT NULL DEFAULT 0,
    max_zoom      integer NOT NULL DEFAULT 24,
    version       bigint NOT NULL DEFAULT 1,
    schema_name   text,
    table_name    text,
    id_column     text,
    geom_column   text,
    geometry_type text,
    srid          integer,
    CHECK (num_nulls(schema_name, table_name, id_column, geom_column, geometry_type, srid) IN (0, 6)),
    CHECK (0 <= min_zoom AND min_zoom <= max_zoom AND max_zoom <= 24),
    CHECK (parent_id <> id)
);
CREATE INDEX ON yergis.layers (parent_id);

CREATE TABLE yergis.layer_grants (
    layer_id bigint NOT NULL REFERENCES yergis.layers ON DELETE CASCADE,
    role_id  bigint NOT NULL REFERENCES yergis.roles ON DELETE CASCADE,
    can_edit boolean NOT NULL DEFAULT false,
    PRIMARY KEY (layer_id, role_id)
);

CREATE TABLE yergis.audit_log (
    id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at       timestamptz NOT NULL DEFAULT now(),
    username text,
    action   text NOT NULL,
    target   text NOT NULL
);
