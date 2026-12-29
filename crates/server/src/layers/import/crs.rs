//! `.prj` faylidagi WKT matnidan SRID aniqlash.

/// Tizim ishonchli aniqlanmasa, `None`: taxmin qilib ma'lumotni noto'g'ri joyga qo'ygandan ko'ra so'ragan ma'qul.
pub fn srid_from_wkt(wkt: &str) -> Option<i32> {
    let wkt = wkt.trim().trim_start_matches('\u{feff}');
    root_authority(wkt).or_else(|| srid_from_name(wkt))
}

/// Eng tashqi tugunning `AUTHORITY["EPSG","4326"]` yoki `ID["EPSG",4326]` belgisi.
fn root_authority(wkt: &str) -> Option<i32> {
    let compact: String = wkt.chars().filter(|symbol| !symbol.is_whitespace()).collect();
    let start = compact.rfind("AUTHORITY[\"EPSG\",").or_else(|| compact.rfind("ID[\"EPSG\","))?;
    let tail = &compact[start..];
    let end = tail.find(']')?;
    // Ildizning o'ziga tegishli bo'lsa, undan keyin faqat bitta yopuvchi qavs qoladi.
    if tail[end + 1..] != *"]" {
        return None;
    }
    tail[..end].rsplit(',').next()?.trim_matches('"').parse().ok()
}

/// Esri `.prj` fayllarida EPSG raqami yo'q, faqat nom bor.
fn srid_from_name(wkt: &str) -> Option<i32> {
    let (keyword, rest) = wkt.split_once('[')?;
    let name = rest.trim_start().strip_prefix('"')?.split('"').next()?;
    let name = name.to_uppercase().replace([' ', '/', '-'], "_").replace("__", "_").replace("__", "_");
    if keyword.trim().to_uppercase().starts_with("GEO") {
        return match name.as_str() {
            "GCS_WGS_1984" | "WGS_84" | "WGS84" | "WGS_1984" => Some(4326),
            "GCS_PULKOVO_1942" | "PULKOVO_1942" => Some(4284),
            _ => None,
        };
    }
    if name.contains("PSEUDO_MERCATOR") || name.contains("WEB_MERCATOR") {
        return Some(3857);
    }
    let zone = |prefix: &str| -> Option<(i32, &str)> {
        let rest = name.strip_prefix(prefix)?;
        let digits = rest.find(|symbol: char| !symbol.is_ascii_digit()).unwrap_or(rest.len());
        Some((rest[..digits].parse().ok()?, &rest[digits..]))
    };
    for prefix in ["WGS_1984_UTM_ZONE_", "WGS_84_UTM_ZONE_"] {
        match zone(prefix) {
            Some((number @ 1..=60, "N")) => return Some(32_600 + number),
            Some((number @ 1..=60, "S")) => return Some(32_700 + number),
            _ => {}
        }
    }
    // Gauss–Kryuger, 6 gradusli zonalar. `N` bilan tugagani zona raqamisiz (500000) siljish bilan.
    for prefix in ["PULKOVO_1942_GK_ZONE_", "PULKOVO_1942_GAUSS_KRUGER_ZONE_"] {
        match zone(prefix) {
            Some((number @ 2..=32, "")) => return Some(28_400 + number),
            Some((number @ 2..=32, "N")) => return Some(28_460 + number),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::srid_from_wkt;

    #[test]
    fn common_systems_are_recognised() {
        let esri =
            |name: &str| format!(r#"PROJCS["{name}",GEOGCS["GCS_WGS_1984",DATUM["D",SPHEROID["S",1,2]]]]"#);
        for (name, srid) in [
            ("WGS_1984_UTM_Zone_42N", 32_642),
            ("WGS 84 / UTM zone 41N", 32_641),
            ("Pulkovo_1942_GK_Zone_12", 28_412),
            ("Pulkovo_1942_GK_Zone_12N", 28_472),
            ("WGS_1984_Web_Mercator_Auxiliary_Sphere", 3857),
        ] {
            assert_eq!(srid_from_wkt(&esri(name)), Some(srid), "{name}");
        }
        assert_eq!(srid_from_wkt(r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984"]]"#), Some(4326));
    }

    #[test]
    fn inner_authority_is_not_mistaken_for_the_system() {
        let local = r#"PROJCS["Mahalliy",GEOGCS["WGS 84",AUTHORITY["EPSG","4326"]],UNIT["m",1]]"#;
        assert_eq!(srid_from_wkt(local), None);
        let known = r#"PROJCS["X",GEOGCS["WGS 84",AUTHORITY["EPSG","4326"]],AUTHORITY["EPSG","32642"]]"#;
        assert_eq!(srid_from_wkt(known), Some(32_642));
    }
}
