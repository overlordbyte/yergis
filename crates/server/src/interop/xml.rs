//! XML yozish uchun yordamchilar.

pub const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

pub fn escape(text: &str) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut escaped, symbol| {
        match symbol {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            // XML 1.0 boshqaruv belgilarini umuman qabul qilmaydi.
            symbol if symbol.is_control() && !symbol.is_whitespace() => {}
            symbol => escaped.push(symbol),
        }
        escaped
    })
}

/// Ustun nomidan yaroqli element nomi: `2-qavat` → `_2_qavat`.
pub fn element_name(name: &str) -> String {
    let mut element: String = name
        .chars()
        .map(|symbol| if symbol.is_alphanumeric() || symbol == '_' { symbol } else { '_' })
        .collect();
    if !element.starts_with(|first: char| first.is_alphabetic() || first == '_') {
        element.insert(0, '_');
    }
    element
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_names_are_safe() {
        assert_eq!(escape("<a href=\"x\">\u{1}&"), "&lt;a href=&quot;x&quot;&gt;&amp;");
        assert_eq!(element_name("2-qavat"), "_2_qavat");
        assert_eq!(element_name("номи"), "номи");
        assert_eq!(element_name(""), "_");
    }
}
