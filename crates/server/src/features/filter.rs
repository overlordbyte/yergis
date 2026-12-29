//! Atribut filtri: SQL `WHERE` ga o'xshash cheklangan til.
//!
//! Matn avval daraxtga aylantiriladi. SQL'ga faqat jadvaldagi mavjud ustun nomlari va parametrlar
//! o'tadi, shuning uchun foydalanuvchi matni hech qachon SQL bo'lib bajarilmaydi.

use sqlx::{Postgres, QueryBuilder};
use yergis_core::Field;

use crate::{
    error::{Error, Result},
    sql::ident,
};

const MAX_DEPTH: usize = 32;
const MAX_LENGTH: usize = 4_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    Not(Box<Filter>),
    Compare { left: Operand, operator: Operator, right: Literal },
    In { field: Field, values: Vec<Literal>, negated: bool },
    IsNull { field: Field, negated: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Field(Field),
    /// `1=1` kabi ifodalar uchun: ArcGIS mijozlari shunday so'raydi.
    Literal(Literal),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Number(f64),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Like,
    NotLike,
}

impl Operator {
    const fn sql(self) -> &'static str {
        match self {
            Self::Equal => " = ",
            Self::NotEqual => " <> ",
            Self::Less => " < ",
            Self::LessOrEqual => " <= ",
            Self::Greater => " > ",
            Self::GreaterOrEqual => " >= ",
            Self::Like => " ILIKE ",
            Self::NotLike => " NOT ILIKE ",
        }
    }
}

impl Filter {
    pub fn parse(text: &str, fields: &[Field]) -> Result<Self> {
        if text.len() > MAX_LENGTH {
            return Err(Error::bad_request("filtr juda uzun"));
        }
        let mut parser = Parser { tokens: tokenize(text)?, position: 0, fields, depth: 0 };
        let filter = parser.any()?;
        if parser.position < parser.tokens.len() {
            return Err(syntax("ortiqcha belgi bor"));
        }
        Ok(filter)
    }

    pub fn push_sql(&self, query: &mut QueryBuilder<'_, Postgres>) {
        match self {
            Self::All(parts) => push_joined(query, parts, " AND "),
            Self::Any(parts) => push_joined(query, parts, " OR "),
            Self::Not(inner) => {
                query.push("NOT (");
                inner.push_sql(query);
                query.push(")");
            }
            Self::Compare { left, operator, right } => {
                let numeric = match (left, right, operator) {
                    (_, _, Operator::Like | Operator::NotLike) => false,
                    (Operand::Field(field), Literal::Number(_), _) => field.kind.is_numeric(),
                    (Operand::Literal(Literal::Number(_)), Literal::Number(_), _) => true,
                    _ => false,
                };
                match left {
                    Operand::Field(field) => push_field(query, field, numeric),
                    Operand::Literal(literal) => push_literal(query, literal, numeric),
                }
                query.push(operator.sql());
                push_literal(query, right, numeric);
            }
            Self::In { field, values, negated } => {
                let numeric =
                    field.kind.is_numeric() && values.iter().all(|value| matches!(value, Literal::Number(_)));
                push_field(query, field, numeric);
                query.push(if *negated { " NOT IN (" } else { " IN (" });
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        query.push(", ");
                    }
                    push_literal(query, value, numeric);
                }
                query.push(")");
            }
            Self::IsNull { field, negated } => {
                query.push("t.").push(ident(&field.name));
                query.push(if *negated { " IS NOT NULL" } else { " IS NULL" });
            }
        }
    }
}

fn push_joined(query: &mut QueryBuilder<'_, Postgres>, parts: &[Filter], separator: &str) {
    query.push("(");
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            query.push(separator);
        }
        part.push_sql(query);
    }
    query.push(")");
}

/// Sonlar son sifatida, qolgan hammasi (sana ham, ISO ko'rinishida) matn sifatida solishtiriladi.
fn push_field(query: &mut QueryBuilder<'_, Postgres>, field: &Field, numeric: bool) {
    query.push("t.").push(ident(&field.name)).push(if numeric { "::float8" } else { "::text" });
}

fn push_literal(query: &mut QueryBuilder<'_, Postgres>, literal: &Literal, numeric: bool) {
    match literal {
        Literal::Number(number) if numeric => query.push_bind(*number),
        Literal::Number(number) => query.push_bind(number.to_string()),
        Literal::Text(text) => query.push_bind(text.clone()),
    };
}

fn syntax(detail: &str) -> Error {
    Error::BadRequest(format!("filtr noto'g'ri: {detail}"))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Quoted(String),
    Text(String),
    Number(f64),
    Operator(Operator),
    Open,
    Close,
    Comma,
}

fn tokenize(text: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut symbols = text.chars().peekable();
    while let Some(symbol) = symbols.next() {
        let token = match symbol {
            _ if symbol.is_whitespace() => continue,
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            '=' => Token::Operator(Operator::Equal),
            '!' if symbols.next_if_eq(&'=').is_some() => Token::Operator(Operator::NotEqual),
            '<' if symbols.next_if_eq(&'>').is_some() => Token::Operator(Operator::NotEqual),
            '<' if symbols.next_if_eq(&'=').is_some() => Token::Operator(Operator::LessOrEqual),
            '<' => Token::Operator(Operator::Less),
            '>' if symbols.next_if_eq(&'=').is_some() => Token::Operator(Operator::GreaterOrEqual),
            '>' => Token::Operator(Operator::Greater),
            '\'' => Token::Text(quoted(&mut symbols, '\'')?),
            '"' => Token::Quoted(quoted(&mut symbols, '"')?),
            '-' | '0'..='9' => {
                let mut number = String::from(symbol);
                while let Some(next) = symbols.next_if(|next| next.is_ascii_digit() || *next == '.') {
                    number.push(next);
                }
                Token::Number(number.parse().map_err(|_| syntax("son xato yozilgan"))?)
            }
            _ if symbol.is_alphabetic() || symbol == '_' => {
                let mut word = String::from(symbol);
                while let Some(next) = symbols.next_if(|next| next.is_alphanumeric() || *next == '_') {
                    word.push(next);
                }
                Token::Word(word)
            }
            other => return Err(syntax(&format!("kutilmagan belgi `{other}`"))),
        };
        tokens.push(token);
    }
    Ok(tokens)
}

/// Qo'shtirnoq ichini o'qiydi; ikkilangan belgi bitta belgi hisoblanadi.
fn quoted(symbols: &mut std::iter::Peekable<std::str::Chars<'_>>, quote: char) -> Result<String> {
    let mut text = String::new();
    while let Some(symbol) = symbols.next() {
        if symbol != quote {
            text.push(symbol);
        } else if symbols.next_if_eq(&quote).is_some() {
            text.push(quote);
        } else {
            return Ok(text);
        }
    }
    Err(syntax("qo'shtirnoq yopilmagan"))
}

struct Parser<'a> {
    tokens: Vec<Token>,
    position: usize,
    fields: &'a [Field],
    depth: usize,
}

impl Parser<'_> {
    fn any(&mut self) -> Result<Filter> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(syntax("qavslar juda ko'p"));
        }
        let mut parts = vec![self.all()?];
        while self.keyword("OR") {
            parts.push(self.all()?);
        }
        self.depth -= 1;
        Ok(single_or(parts, Filter::Any))
    }

    fn all(&mut self) -> Result<Filter> {
        let mut parts = vec![self.term()?];
        while self.keyword("AND") {
            parts.push(self.term()?);
        }
        Ok(single_or(parts, Filter::All))
    }

    fn term(&mut self) -> Result<Filter> {
        if self.keyword("NOT") {
            // `NOT NOT …` qavssiz ham chuqurlashadi, shuning uchun u ham hisobga olinadi.
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(syntax("NOT juda ko'p"));
            }
            let inner = self.term()?;
            self.depth -= 1;
            return Ok(Filter::Not(Box::new(inner)));
        }
        if self.eat(&Token::Open) {
            let inner = self.any()?;
            self.expect(&Token::Close, "`)` yetishmaydi")?;
            return Ok(inner);
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Filter> {
        let field = match self.next() {
            Some(Token::Word(name) | Token::Quoted(name)) => self.field(&name)?,
            Some(Token::Number(number)) => return self.constant(Literal::Number(number)),
            Some(Token::Text(text)) => return self.constant(Literal::Text(text)),
            _ => return Err(syntax("ustun nomi kutilgan edi")),
        };
        if self.keyword("IS") {
            let negated = self.keyword("NOT");
            return if self.keyword("NULL") {
                Ok(Filter::IsNull { field, negated })
            } else {
                Err(syntax("IS dan keyin NULL kutilgan edi"))
            };
        }
        let negated = self.keyword("NOT");
        if self.keyword("IN") {
            self.expect(&Token::Open, "IN dan keyin `(` kerak")?;
            let mut values = vec![self.literal()?];
            while self.eat(&Token::Comma) {
                values.push(self.literal()?);
            }
            self.expect(&Token::Close, "`)` yetishmaydi")?;
            return Ok(Filter::In { field, values, negated });
        }
        let operator = if self.keyword("LIKE") || self.keyword("ILIKE") {
            if negated { Operator::NotLike } else { Operator::Like }
        } else if negated {
            return Err(syntax("NOT dan keyin IN yoki LIKE kutilgan edi"));
        } else {
            self.operator()?
        };
        Ok(Filter::Compare { left: Operand::Field(field), operator, right: self.literal()? })
    }

    fn constant(&mut self, left: Literal) -> Result<Filter> {
        let operator = self.operator()?;
        Ok(Filter::Compare { left: Operand::Literal(left), operator, right: self.literal()? })
    }

    fn operator(&mut self) -> Result<Operator> {
        match self.next() {
            Some(Token::Operator(operator)) => Ok(operator),
            _ => Err(syntax("solishtirish belgisi kutilgan edi")),
        }
    }

    fn literal(&mut self) -> Result<Literal> {
        match self.next() {
            Some(Token::Number(number)) => Ok(Literal::Number(number)),
            Some(Token::Text(text)) => Ok(Literal::Text(text)),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("true") => Ok(Literal::Text("true".into())),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("false") => {
                Ok(Literal::Text("false".into()))
            }
            _ => Err(syntax("qiymat kutilgan edi (matnni '…' ichida yozing)")),
        }
    }

    fn field(&self, name: &str) -> Result<Field> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .or_else(|| self.fields.iter().find(|field| field.name.eq_ignore_ascii_case(name)))
            .cloned()
            .ok_or_else(|| syntax(&format!("`{name}` ustuni yo'q")))
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        self.position += 1;
        token
    }

    fn eat(&mut self, expected: &Token) -> bool {
        let found = self.tokens.get(self.position) == Some(expected);
        self.position += usize::from(found);
        found
    }

    fn expect(&mut self, expected: &Token, message: &str) -> Result<()> {
        if self.eat(expected) { Ok(()) } else { Err(syntax(message)) }
    }

    fn keyword(&mut self, keyword: &str) -> bool {
        let found = matches!(self.tokens.get(self.position), Some(Token::Word(word)) if word.eq_ignore_ascii_case(keyword));
        self.position += usize::from(found);
        found
    }
}

fn single_or(mut parts: Vec<Filter>, combine: fn(Vec<Filter>) -> Filter) -> Filter {
    if parts.len() == 1 { parts.remove(0) } else { combine(parts) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yergis_core::FieldType;

    fn sql(text: &str) -> Result<String> {
        let fields = [
            Field { name: "nomi".into(), kind: FieldType::Text },
            Field { name: "aholi".into(), kind: FieldType::Integer },
        ];
        let mut query = QueryBuilder::new("");
        Filter::parse(text, &fields)?.push_sql(&mut query);
        Ok(query.into_sql())
    }

    #[test]
    fn precedence_and_types() {
        assert_eq!(
            sql("aholi >= 1000 AND nomi LIKE 'A%' OR NOT nomi IS NULL").ok().as_deref(),
            Some(r#"((t."aholi"::float8 >= $1 AND t."nomi"::text ILIKE $2) OR NOT (t."nomi" IS NULL))"#)
        );
        assert_eq!(sql("AHOLI IN (1, 2)").ok().as_deref(), Some(r#"t."aholi"::float8 IN ($1, $2)"#));
        assert_eq!(sql("1=1").ok().as_deref(), Some("$1 = $2"));
    }

    #[test]
    fn values_never_reach_the_sql_text() {
        let query = sql("nomi = 'x''; DROP TABLE users; --'");
        assert_eq!(query.ok().as_deref(), Some(r#"t."nomi"::text = $1"#));
    }

    #[test]
    fn injections_and_unknown_fields_are_rejected() {
        for text in ["1=1; DROP TABLE x", "parol = 'x'", "nomi = 'x' --", "pg_sleep(10)", "nomi =", "", "'x"]
        {
            assert!(sql(text).is_err(), "{text}");
        }
        assert!(sql(&"(".repeat(3_000)).is_err());
        assert!(sql(&"NOT ".repeat(900)).is_err());
    }
}
