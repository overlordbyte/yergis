-- Xatoga chidamli qidiruv uchun; PostgreSQL bilan birga keladi.
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- Bir xil o'qiladigan yozuvlarni tenglashtiradi: «Қўқон», «Qoʻqon», «Qo'qon» va «QÕQON» – hammasi `qoqon`.
CREATE FUNCTION yergis.fold(value text) RETURNS text
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
RETURN btrim(regexp_replace(translate(
    replace(replace(replace(replace(replace(replace(replace(replace(replace(
        -- `lower` ba'zi sozlamada (masalan, «C») faqat inglizcha harflarni kichraytiradi.
        -- Kirillcha «е» so'z boshida va unlidan keyin «ye» o'qiladi.
        regexp_replace(translate(lower(value),
            'АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯЁЎҚҒҲŞÇÖÕĞ', 'абвгдежзийклмнопрстуфхцчшщъыьэюяёўқғҳşçöõğ'),
             '(^|[^а-яёўқғҳ]|[аеёиоуўэюяъь])е', '\1ye', 'g'),
        'ш', 'sh'), 'щ', 'sh'), 'ş', 'sh'), 'ч', 'ch'), 'ç', 'ch'), 'ю', 'yu'), 'я', 'ya'), 'ё', 'yo'), 'ц', 'ts'),
    'абвгдежзийклмнопрстуфхэыўқғҳöõōğıъьʻʼ‘’`´''',
    'abvgdejziyklmnoprstufxeioqghooogi'), '\s+', ' ', 'g'));
