# YerGIS

PostGIS uchun ochiq kodli GIS server. Vector tile, tahrirlash API'si, rollar, boshqaruv paneli va xarita
bitta Rust binarida.

> 0.1 – dastlabki versiya. Production'dan oldin o'z ma'lumotingiz va yuklamangizda sinab ko'ring.

![Xarita, atributlar jadvali va obyekt paneli](docs/xarita.png)

## Oyna tuzilishi

QGIS yoki ArcGIS Pro bilan ishlagan odam buyruqlarni o'rgangan joyidan topadi:

- **Tepada** lenta: Xarita, Tahrirlash, Tahlil, Ko'rinish, Boshqaruv. Har kim faqat huquqi bor varaqlarni ko'radi
- **Chapda** Qatlamlar (surib tartiblash, o'ng tugma menyusi) va Brauzer (bazadagi jadvallar, rastr fayllar)
- **O'ngda** tanlangan obyekt va tahlil asboblari
- **Pastda** atributlar jadvali, uning tagida koordinata, masshtab va proyeksiya

Panellar kengligi suriladi, yopiladi va eslab qolinadi. Yorug' va qorong'i mavzu bor.

![Qatlam xossalari oynasi](docs/boshqaruv.png)

## Imkoniyatlar

- **Xarita:** qatlamlar daraxti, nuqta, chiziq va poligon chizish, qo'shni nuqtaga yopishtirish, bo'lish va birlashtirish, masofa va maydon o'lchash, 3D ko'rinish
- **Ma'lumot:** atributlar jadvali, filtr, umumiy qidiruv, obyektga fayl biriktirish, Excel, Shapefile, GeoPackage va GeoJSON eksport, PDF qilib chop etish
- **Qatlamlar:** PostGIS jadvalini nashr qilish, Shapefile, GeoPackage va GeoJSON import, bo'sh qatlam yaratish, guruhlar, qiymatiga qarab ranglash, yozuvlar
- **Ruxsatlar:** tayyor va o'zingiz yaratadigan rollar, har bir qatlam uchun ko'rish yoki tahrirlash huquqi, amallar jurnali
- **Ishonchlilik:** o'zgarishlar tarixi, o'chirilganni tiklash, bir vaqtda tahrirlashdan himoya
- **Rastr:** ortofoto va sun'iy yo'ldosh suratlari (GeoTIFF, COG) istalgan koordinata tizimida, oldindan tayyorlamasdan
- **Geokodlash:** nom bo'yicha topish va nuqta bo'yicha aniqlash; kirill, lotin va yangi alifbo farqlanmaydi, imlo xatosi kechiriladi
- **Marshrut:** yo'llar qatlami bo'yicha eng qisqa yoki eng tez yo'l, bir nechta nuqta orqali, bir tomonlama harakatni hisobga olib
- **Tahlil:** bufer, kesishma, birlashtirish, markaz nuqtalar, qavariq qobiq
- **Moslik:** ArcGIS REST `FeatureServer` (o'qish, statistika va tahrirlash) va `GeocodeServer`, Nominatim, WMS 1.1.1 va 1.3.0, WFS 2.0 (o'qish), OGC API – Features, XYZ vector tile

Hozircha yo'q: 3D modellar (faqat binoni balandligiga qarab ko'tarish bor), OneID.

## Ishga tushirish

```sh
cp .env.example .env      # ikkala parolni to'ldiring
docker compose up --build
```

<http://localhost:8080> ni oching va `admin` nomi bilan kiring.

Yig'ishda `SSL certificate … unable to get local issuer certificate` chiqsa, tarmog'ingiz HTTPS'ni o'z sertifikati bilan
tekshiradi. Windows'da avval `powershell -ExecutionPolicy Bypass -File docker/sertifikat.ps1` ni bajaring; boshqa tizimda
tashkilot sertifikatini `docker/certs/` ga `.crt` kengaytmasi bilan qo'ying.

### Docker'siz

Rust 1.88+, PostgreSQL 18 va PostGIS 3 kerak (`docker compose up -d db` ham bazani beradi). Ilk ishga tushishda
baza foydalanuvchisi `CREATE EXTENSION postgis` huquqiga ega bo'lishi yoki kengaytma oldindan o'rnatilgan bo'lishi kerak.

```sh
rustup target add wasm32-unknown-unknown
cargo xtask build
DATABASE_URL=postgres://foydalanuvchi:parol@localhost/yergis ./target/release/yergis serve
```

`YERGIS_ADMIN_PASSWORD` berilmasa, `admin` paroli tasodifiy yaratilib, logga bir marta yoziladi. Parolni almashtirish:
`yergis reset-password admin`.

## Sozlamalar

| O'zgaruvchi | Standart qiymat | Vazifasi |
|---|---|---|
| `DATABASE_URL` | – | PostgreSQL manzili |
| `YERGIS_LISTEN` | `127.0.0.1:8080` | Tinglanadigan manzil |
| `YERGIS_SECURE_COOKIE` | `false` | HTTPS ortida `true` qiling |
| `YERGIS_TILE_CACHE_MB` | `256` | Tile kesh hajmi |
| `YERGIS_TILE_CACHE_TTL` | `60` | Baza chetdan o'zgarsa, kesh yangilanadigan muddat, soniya |
| `YERGIS_MAX_UPLOAD_MB` | `256` | Import qilinadigan faylning eng katta hajmi |
| `YERGIS_BASEMAP_FILE` | – | O'z asos xaritangiz (`.mbtiles`) |
| `YERGIS_BASEMAP_URL` | OpenStreetMap | Raster asos xarita (`{z}/{x}/{y}`); bo'sh qiymat o'chiradi |
| `YERGIS_RASTER_DIR` | – | GeoTIFF fayllar papkasi |
| `YERGIS_LDAP_URL` | – | LDAP yoki Active Directory, masalan `ldaps://ad.tashkilot.uz` |
| `YERGIS_LDAP_USER` | – | Kirish nomi shabloni: `{username}@tashkilot.uz` yoki `uid={username},ou=people,dc=tashkilot,dc=uz` |
| `YERGIS_LDAP_ROLE` | `Kuzatuvchi` | LDAP orqali birinchi marta kirganlarga beriladigan rol |
| `YERGIS_METRICS_TOKEN` | – | `/metrics` (Prometheus) uchun Bearer token; berilmasa yopiq |
| `YERGIS_MAX_CONNECTIONS` | `20` | Baza ulanishlari soni |

### O'z asos xaritangiz

OpenStreetMap'ning ochiq tile serveri katta yuklama uchun emas va internet talab qiladi. O'zingiznikini shunday yasaysiz:

1. [Geofabrik](https://download.geofabrik.de/asia/uzbekistan.html) dan `uzbekistan-latest.osm.pbf` ni oling.
2. [Planetiler](https://github.com/onthegomap/planetiler) bilan `.mbtiles` faylini yarating.
3. `YERGIS_BASEMAP_FILE` da shu faylni ko'rsating.

Raster (`png`, `jpg`, `webp`) MBTiles ham ishlaydi.

## Import

- **Shapefile:** `.shp`, `.dbf`, `.prj` va bo'lsa `.cpg` fayllarini bitta zip'ga joylang. Zip'da bir nechta Shapefile bo'lishi mumkin.
- **GeoPackage:** har bir qatlami alohida qatlam bo'lib, bitta guruhga tushadi.
- **Koordinata tizimi** fayldan olinadi: WGS 84, Web Mercator, UTM va SK-42 (Gauss–Kryuger) nomidan taniladi. Boshqa
  tizimlar uchun SRID raqamini kiriting. Ma'lumot WGS 84 da saqlanadi, balandlik (Z) saqlanmaydi.
- **Kirill matni:** kodirovka `.cpg` yoki `.dbf` dan olinadi, ko'rsatilmagan bo'lsa UTF-8 yoki CP1251 deb aniqlanadi.

## Rastr

Faylni `YERGIS_RASTER_DIR` papkasiga joylab, chap tomondagi **Brauzer** panelida + tugmasi bilan nashr qiling. Katta suratni avval COG qiling:

```sh
gdal_translate -of COG -co COMPRESS=JPEG kirish.tif chiqish.tif
```

8 bitli kulrang, RGB va RGBA rasmlar o'qiladi. Faylda EPSG raqami bo'lishi kerak.

## Boshqa dasturlardan ulanish

| Dastur | Manzil |
|---|---|
| QGIS, GDAL (OGC API – Features) | `http://server/ogc` |
| ArcGIS Pro, QGIS (FeatureServer) | `http://server/arcgis/rest/services/<qatlam>/FeatureServer` |
| WMS | `http://server/wms` |
| WFS | `http://server/wfs` |
| ArcGIS (manzil qidirish) | `http://server/arcgis/rest/services/Qidiruv/GeocodeServer` |
| Nominatim biladigan dasturlar | `http://server/nominatim` |
| Vector tile | `http://server/tiles/<qatlam>/{z}/{x}/{y}.pbf` |

ArcGIS Pro'da **Add ArcGIS Server** orqali `http://server/arcgis/rest/services` ni qo'shing va YerGIS login-paroli bilan kiring.
Tahrirlash uchun qatlam sozlamasida tahrirga ruxsat yoqilgan, rolda esa "Obyektlarni tahrirlash" imkoniyati bo'lishi kerak.
Parol tarmoqdan o'tadi, shuning uchun production'da faqat HTTPS ishlating.

QGIS'da ochiq bo'lmagan qatlam uchun ulanish oynasida **Authentication → Basic** ni tanlab, YerGIS login-parolini kiriting.
WMS, WFS, OGC API, FeatureServer va vector tile shu usulda ishlaydi. FeatureServer orqali QGIS'dan tahrirlash ham mumkin.
O'z dasturingizda `Authorization: Bearer <token>` ishlating; tokenni `POST /api/auth/login` qaytaradi.

QGIS 3.34 bilan tekshirilgan: to'rtta xizmatdan o'qish, vector tile, FeatureServer orqali qo'shish, o'zgartirish va o'chirish.
Esri'ning rasmiy `arcgis` Python kutubxonasi (2.4) bilan: so'rov, statistika, tahrirlash va geokodlash. ArcGIS Pro'ning o'zida hali sinalmagan.

## Geokodlash

Qatlam xossalarida **Umumiy qidiruvda ishlatiladigan ustun** tanlansa, u qidiruv oynasida va yuqoridagi manzillarda topiladi.
Tayyor manzillar bazasi yo'q: o'zingizning manzil qatlamingizni yoki Geofabrik'dagi `gis_osm_places` ni yuklang.

- «Қўқон», «Qoʻqon», «Qo'qon» va «QÕQON» bir xil hisoblanadi, «samarkand» esa «Samarqand» ni topadi.
- Xaritada o'ng tugma → **Bu yerda nima bor?** shu nuqta atrofidagi obyektlarni ko'rsatadi.
- YerGIS yaratgan jadvalga indeks avtomatik qo'yiladi. Tashqi katta jadvalga o'zingiz qo'ying, aks holda qidiruv 2 soniyada to'xtatiladi:

```sql
CREATE INDEX ON sxema.jadval USING gin (yergis.fold("nomi"::text) gin_trgm_ops);
CREATE INDEX ON sxema.jadval ((left(yergis.fold("nomi"::text), 200) COLLATE "C"));
```

## Marshrut

**Tahlil → Marshrut** da yo'llar qatlamini tanlab, xaritada nuqtalarni bosing. Istalgan chiziqli qatlam bo'ladi, masalan
[Geofabrik](https://download.geofabrik.de/asia/uzbekistan.html) dagi `gis_osm_roads` Shapefile.

![Uch nuqtali marshrut](docs/marshrut.png)

- Yo'llar umumiy nuqtada ulanadi. Umumiy nuqtasiz kesishgan chiziqlar ko'prik deb qaraladi, ular orasida burilib bo'lmaydi.
- **Tezlik ustuni** (km/soat) berilsa eng tez, berilmasa eng qisqa yo'l topiladi. Tezligi yozilmagan yo'l 50 km/soat deb olinadi.
- **Bir tomonlama harakat ustuni** OSM (`yes`, `-1`) va Geofabrik (`F`, `T`, `B`) belgilarini tushunadi.
- Burilish taqiqlari, svetofor va tirbandlik hisobga olinmaydi, vaqt shuning uchun taxminiy.
- Tarmoq birinchi so'rovda xotiraga yuklanadi. Baza chetdan o'zgarsa, 10 daqiqagacha eskisi ishlatiladi.

## Filtr

`aholi > 100000 AND nomi LIKE 'A%'` ko'rinishida: `=`, `<>`, `<`, `<=`, `>`, `>=`, `LIKE`, `IN`, `IS NULL`, `AND`, `OR`,
`NOT` va qavslar. `LIKE` katta-kichik harfni farqlamaydi.

## Bir nechta server

Bir bazaga bir nechta nusxani ulash mumkin: sessiyalar bazada, tile kesh esa qatlam versiyasiga bog'langan. MBTiles va
GeoTIFF fayllari hamma nusxada bir xil bo'lishi kerak. Kirish urinishlari soni har nusxada alohida sanaladi.

## Kod tuzilishi

| Papka | Vazifasi |
|---|---|
| `crates/core` | Server va interfeys uchun umumiy tiplar |
| `crates/server` | axum + sqlx: API, tile, ruxsatlar, tahlil |
| `crates/web` | Leptos (WebAssembly) interfeysi; xarita uchun MapLibre GL va Terra Draw |
| `xtask` | Yig'ish buyruqlari |

Qatlamga kirish qoidasi bitta joyda: `crates/server/src/auth/policy.rs`. Foydalanuvchi matni SQL'ga faqat parametr
bo'lib o'tadi, ustun va jadval nomlari `sql.rs` da ekranlanadi.

```sh
docker compose up -d --build db
DATABASE_URL=postgres://yergis:$POSTGRES_PASSWORD@localhost/yergis cargo test
```

## Yangi versiya chiqarish

1. GitHub'da `DOCKERHUB_USERNAME` va `DOCKERHUB_TOKEN` sirlarini bir marta qo'shing (Settings → Secrets → Actions).
2. `Cargo.toml` dagi `version` ni oshiring va commit qiling.
3. `git tag v0.1.0 && git push origin v0.1.0`

GitHub Actions image'ni Docker Hub'ga `0.1.0`, `0.1` va `latest` nomlari bilan chiqaradi (linux/amd64).

## Litsenziya

Apache-2.0. `crates/web/static/vendor` ichidagi MapLibre GL (BSD-3-Clause) va Terra Draw (MIT) o'z litsenziyasida.
