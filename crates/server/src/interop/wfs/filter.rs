//! OGC Filter Encoding 2.0 (XML): `BBOX`, `ResourceId`, solishtirish va mantiqiy amallar.

use roxmltree::{Document, Node};
use yergis_core::Field;

use super::{parse_crs, resource_id};
use crate::{
    error::{Error, Result},
    features::{
        filter::{Filter, Literal, Operand, Operator},
        store::BoundingBox,
    },
    interop::xml::element_name,
    layers::{VectorSource, publish::WGS84},
};

const MAX_DEPTH: usize = 32;
const MAX_LENGTH: usize = 64 * 1024;

/// Filtrdan ajratib olingan shartlar; hammasi bir vaqtda bajarilishi kerak.
#[derive(Debug, Default, PartialEq)]
pub struct Conditions {
    pub bbox: Option<BoundingBox>,
    pub ids: Option<Vec<i64>>,
    pub filter: Option<Filter>,
}

pub fn parse(text: &str, source: &VectorSource) -> Result<Conditions> {
    if text.len() > MAX_LENGTH {
        return Err(unsupported("juda uzun"));
    }
    let document =
        Document::parse(text).map_err(|error| Error::BadRequest(format!("FILTER o'qilmadi: {error}")))?;
    let mut conditions = Conditions::default();
    let mut filters = Vec::new();
    for node in elements(document.root_element()) {
        collect(node, source, &mut conditions, &mut filters)?;
    }
    conditions.filter = match filters.len() {
        0 => None,
        1 => filters.pop(),
        _ => Some(Filter::All(filters)),
    };
    Ok(conditions)
}

fn unsupported(what: &str) -> Error {
    Error::BadRequest(format!("FILTER qo'llanmaydi: {what}"))
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

/// Eng yuqori daraja: `BBOX` va `ResourceId` faqat shu yerda yoki tashqi `And` ichida bo'lishi mumkin.
fn collect(
    node: Node<'_, '_>,
    source: &VectorSource,
    conditions: &mut Conditions,
    filters: &mut Vec<Filter>,
) -> Result<()> {
    match node.tag_name().name() {
        "BBOX" if conditions.bbox.is_none() => conditions.bbox = Some(bbox(node)?),
        "ResourceId" | "FeatureId" => {
            let id = node.attribute("rid").or_else(|| node.attribute("fid"));
            conditions.ids.get_or_insert_default().extend(id.and_then(resource_id));
        }
        "And" => {
            for child in elements(node) {
                collect(child, source, conditions, filters)?;
            }
        }
        _ => filters.push(expression(node, source, 0)?),
    }
    Ok(())
}

fn bbox(node: Node<'_, '_>) -> Result<BoundingBox> {
    let envelope = elements(node).find(|child| child.tag_name().name() == "Envelope");
    let envelope = envelope.ok_or_else(|| unsupported("BBOX ichida Envelope yo'q"))?;
    let corner = |name: &str| {
        let node = elements(envelope).find(|child| child.tag_name().name() == name)?;
        Some(node.text()?.split_whitespace().collect::<Vec<_>>().join(","))
    };
    let (lower, upper) =
        corner("lowerCorner").zip(corner("upperCorner")).ok_or_else(|| unsupported("Envelope"))?;
    let (srid, is_flipped) = envelope.attribute("srsName").map_or(Ok((WGS84, true)), parse_crs)?;
    let mut bbox = BoundingBox::parse(&format!("{lower},{upper}"), srid)?;
    if is_flipped {
        let [south, west, north, east] = bbox.corners;
        bbox.corners = [west, south, east, north];
    }
    Ok(bbox)
}

fn expression(node: Node<'_, '_>, source: &VectorSource, depth: usize) -> Result<Filter> {
    if depth > MAX_DEPTH {
        return Err(unsupported("juda chuqur"));
    }
    let children =
        || elements(node).map(|child| expression(child, source, depth + 1)).collect::<Result<Vec<_>>>();
    let operator = match node.tag_name().name() {
        "And" => return Ok(Filter::All(children()?)),
        "Or" => return Ok(Filter::Any(children()?)),
        "Not" => {
            let inner = children()?.pop().ok_or_else(|| unsupported("bo'sh Not"))?;
            return Ok(Filter::Not(Box::new(inner)));
        }
        "PropertyIsNull" | "PropertyIsNil" => {
            return Ok(Filter::IsNull { field: field(node, source)?, negated: false });
        }
        "PropertyIsEqualTo" => Operator::Equal,
        "PropertyIsNotEqualTo" => Operator::NotEqual,
        "PropertyIsLessThan" => Operator::Less,
        "PropertyIsLessThanOrEqualTo" => Operator::LessOrEqual,
        "PropertyIsGreaterThan" => Operator::Greater,
        "PropertyIsGreaterThanOrEqualTo" => Operator::GreaterOrEqual,
        "PropertyIsLike" => Operator::Like,
        other => return Err(unsupported(other)),
    };
    let field = field(node, source)?;
    let text =
        elements(node).find(|child| child.tag_name().name() == "Literal").and_then(|child| child.text());
    let text = text.unwrap_or_default();
    let right = if operator == Operator::Like {
        Literal::Text(like_pattern(node, text))
    } else {
        match text.trim().parse::<f64>() {
            Ok(number) if field.kind.is_numeric() && number.is_finite() => Literal::Number(number),
            _ => Literal::Text(text.to_owned()),
        }
    };
    Ok(Filter::Compare { left: Operand::Field(field), operator, right })
}

fn field(node: Node<'_, '_>, source: &VectorSource) -> Result<Field> {
    let reference = elements(node)
        .find(|child| ["ValueReference", "PropertyName"].contains(&child.tag_name().name()))
        .and_then(|child| child.text())
        .unwrap_or_default();
    let name = reference.rsplit(['/', ':']).next().unwrap_or_default();
    let found = source.fields.iter().find(|field| element_name(&field.name) == name);
    found.cloned().ok_or_else(|| Error::BadRequest(format!("`{name}` ustuni yo'q")))
}

/// Mijoz o'zi tanlagan belgilarni (`*`, `?`) SQL `LIKE` belgilariga almashtiradi.
fn like_pattern(node: Node<'_, '_>, text: &str) -> String {
    let symbol = |name: &str, default: char| {
        node.attribute(name).and_then(|text| text.chars().next()).unwrap_or(default)
    };
    let (any, single, escape) =
        (symbol("wildCard", '*'), symbol("singleChar", '?'), symbol("escapeChar", '\\'));
    let mut pattern = String::new();
    let mut symbols = text.chars();
    while let Some(next) = symbols.next() {
        let (next, is_escaped) =
            if next == escape { (symbols.next().unwrap_or(next), true) } else { (next, false) };
        match next {
            next if !is_escaped && next == any => pattern.push('%'),
            next if !is_escaped && next == single => pattern.push('_'),
            '%' | '_' | '\\' => pattern.extend(['\\', next]),
            next => pattern.push(next),
        }
    }
    pattern
}
