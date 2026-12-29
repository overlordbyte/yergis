//! Dinamik SQL uchun yordamchilar. Qiymatlar doim parametr bo'lib boradi, nomlar esa shu yerda ekranlanadi.

/// SQL identifikatorini ekranlaydi: `a"b` → `"a""b"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Sarlavhadan jadval va manzil uchun xavfsiz nom yasaydi.
pub fn slug(title: &str) -> String {
    let mut slug = String::new();
    for symbol in title.to_lowercase().chars() {
        match symbol {
            'a'..='z' | '0'..='9' => slug.push(symbol),
            // O'zbekcha tutuq belgilari so'zni bo'lmaydi: "yo'l" → "yol".
            '\'' | '`' | 'ʻ' | 'ʼ' | '‘' | '’' => {}
            _ if slug.ends_with('_') || slug.is_empty() => {}
            _ => slug.push('_'),
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_end_matches('_');
    if slug.starts_with(|first: char| first.is_ascii_lowercase()) {
        slug.to_owned()
    } else if slug.is_empty() {
        "qatlam".to_owned()
    } else {
        format!("q_{slug}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_escaped() {
        assert_eq!(ident(r#"a"; DROP TABLE x"#), r#""a""; DROP TABLE x""#);
    }

    #[test]
    fn slugs_are_safe() {
        assert_eq!(slug("Yo'llar va ko‘chalar"), "yollar_va_kochalar");
        assert_eq!(slug("2026 reja!"), "q_2026_reja");
        assert_eq!(slug("Дороги"), "qatlam");
    }
}
