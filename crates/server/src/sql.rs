//! Dinamik SQL uchun yordamchilar. Qiymatlar doim parametr bo'lib boradi, nomlar esa shu yerda ekranlanadi.

/// SQL identifikatorini ekranlaydi: `a"b` → `"a""b"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Kirill va yangi o'zbek alifbosidagi harfning lotincha ko'rinishi; qolganlari uchun bo'sh.
fn latin(symbol: char) -> &'static str {
    match symbol {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' | 'ғ' | 'ğ' => "g",
        'д' => "d",
        'е' | 'э' => "e",
        'ё' => "yo",
        'ж' => "j",
        'з' => "z",
        'и' | 'ы' | 'ı' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' | 'ñ' => "n",
        'о' | 'ў' | 'õ' | 'ö' | 'ō' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' | 'ü' => "u",
        'ф' => "f",
        'х' => "x",
        'ҳ' => "h",
        'қ' => "q",
        'ц' => "ts",
        'ч' | 'ç' => "ch",
        'ш' | 'щ' | 'ş' => "sh",
        'ю' => "yu",
        'я' => "ya",
        _ => "",
    }
}

/// `latin` o'girmagan belgining o'zi; «ъ» va «ь» tushib qoladi.
fn plain(symbol: char) -> Option<char> {
    (latin(symbol).is_empty() && !matches!(symbol, 'ъ' | 'ь')).then_some(symbol)
}

/// Sarlavhadan jadval va manzil uchun xavfsiz nom yasaydi.
pub fn slug(title: &str) -> String {
    let mut slug = String::new();
    for symbol in title.to_lowercase().chars().flat_map(|symbol| latin(symbol).chars().chain(plain(symbol))) {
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
        assert_eq!(slug("Йўллар (Тошкент)"), "yollar_toshkent");
        assert_eq!(slug("Şapefile çegara"), "shapefile_chegara");
        assert_eq!(slug("道路"), "qatlam");
    }
}
