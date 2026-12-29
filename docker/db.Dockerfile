# PostgreSQL 18 va PGDG repozitoriysidagi eng yangi PostGIS.
FROM postgres:18
# Tashkilot tarmog'idagi proksi eski nusxa berib, "Hash Sum mismatch" chiqarishi mumkin: keshsiz so'raymiz va
# qayta urinamiz. PostGIS uchun kerak bo'lmagan `trixie-updates` ro'yxati esa umuman olinmaydi.
RUN sed -i 's/ [a-z]*-updates//' /etc/apt/sources.list.d/debian.sources \
    && printf 'Acquire::http::No-Cache "true";\nAcquire::http::Pipeline-Depth "0";\nAcquire::Retries "5";\n' \
        > /etc/apt/apt.conf.d/80-yergis \
    && for attempt in 1 2 3 4 5; do \
        apt-get update && apt-get install -y --no-install-recommends postgresql-18-postgis-3 && break; \
        rm -rf /var/lib/apt/lists/*; sleep 5; \
    done \
    && dpkg -s postgresql-18-postgis-3 > /dev/null \
    && rm -rf /var/lib/apt/lists/*
