-- Har bir tahrirdan OLDINGI holat. Qatlam nashrdan olinsa ham tarix qoladi, shuning uchun bog'lanish yo'q.
CREATE TABLE yergis.feature_history (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    layer_id   bigint NOT NULL,
    feature_id bigint NOT NULL,
    at         timestamptz NOT NULL DEFAULT now(),
    username   text,
    action     text NOT NULL CHECK (action IN ('create', 'update', 'delete')),
    -- Yaratishda ikkalasi ham bo'sh.
    properties jsonb,
    geom       geometry
);
CREATE INDEX ON yergis.feature_history (layer_id, feature_id, id DESC);
CREATE INDEX ON yergis.feature_history (layer_id, id DESC) WHERE action = 'delete';
