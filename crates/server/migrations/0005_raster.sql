-- Rastr qatlam faylda turadi: bazada faqat nomi va Web Mercator'dagi qamrovi.
ALTER TABLE yergis.layers
    ADD COLUMN raster_path text,
    ADD COLUMN raster_extent double precision[],
    ADD CHECK (raster_path IS NULL OR (table_name IS NULL AND cardinality(raster_extent) = 4));
