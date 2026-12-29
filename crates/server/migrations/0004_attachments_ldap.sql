-- Obyekt o'chirilsa ham fayllari qoladi: u tarixdan tiklanishi mumkin.
CREATE TABLE yergis.attachments (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    layer_id   bigint NOT NULL,
    feature_id bigint NOT NULL,
    name       text NOT NULL,
    mime       text NOT NULL,
    size       bigint NOT NULL,
    data       bytea NOT NULL,
    username   text,
    at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON yergis.attachments (layer_id, feature_id);

-- LDAP orqali kiradigan foydalanuvchining paroli bu yerda saqlanmaydi.
ALTER TABLE yergis.users ALTER COLUMN password_hash DROP NOT NULL;
