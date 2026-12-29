//! WFS 2.0.0, faqat o'qish: GML 3.2 va `GeoJSON`.

mod filter;

use std::{collections::HashMap, fmt::Write};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};
use sqlx::{QueryBuilder, types::Json};
use yergis_core::{FieldType, GeometryKind};

use super::{
    base_url,
    xml::{HEADER, element_name, escape},
};
use crate::{
    auth::Principal,
    error::{Error, Result},
    features::store::{self, BoundingBox, MAX_PAGE, Selection},
    layers::{
        LayerRecord, VectorSource,
        publish::{WEB_MERCATOR, WGS84},
        record,
    },
    state::AppState,
};

const NAMESPACE: &str = "https://yergis.uz/wfs";
const GML_MIME: &str = "application/gml+xml; version=3.2";
const XML_MIME: &str = "text/xml; charset=utf-8";
const DEFAULT_COUNT: i64 = 1_000;

struct Parameters(HashMap<String, String>);

impl Parameters {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(|value| value.trim()).filter(|value| !value.is_empty())
    }

    /// WFS 2.0 nomi, bo'lmasa 1.x dagi nomi.
    fn either(&self, name: &str, legacy: &str) -> Option<&str> {
        self.get(name).or_else(|| self.get(legacy))
    }
}

pub async fn handle(
    State(state): State<AppState>,
    principal: Principal,
    Query(raw): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let parameters = Parameters(raw.into_iter().map(|(name, value)| (name.to_lowercase(), value)).collect());
    let url = format!("{}/wfs", base_url(&headers));
    let request = parameters.get("request").unwrap_or_default().to_lowercase();
    let outcome = match request.as_str() {
        "getcapabilities" => capabilities(&state, &principal, &url).await,
        "describefeaturetype" => describe(&state, &principal, &parameters).await,
        "getfeature" => features(&state, &principal, &parameters, &url).await,
        _ => Err(Error::bad_request("REQUEST: GetCapabilities, DescribeFeatureType yoki GetFeature")),
    };
    outcome.unwrap_or_else(|error| {
        let (status, message) = error.status_and_message();
        let body = format!(
            "{HEADER}<ows:ExceptionReport xmlns:ows=\"http://www.opengis.net/ows/1.1\" version=\"2.0.0\">\
             <ows:Exception exceptionCode=\"OperationProcessingFailed\"><ows:ExceptionText>{}</ows:ExceptionText>\
             </ows:Exception></ows:ExceptionReport>",
            escape(&message)
        );
        (status, [(header::CONTENT_TYPE, XML_MIME)], body).into_response()
    })
}

fn xml(body: String) -> Response {
    ([(header::CONTENT_TYPE, XML_MIME)], body).into_response()
}

async fn capabilities(state: &AppState, principal: &Principal, url: &str) -> Result<Response> {
    let mut types = String::new();
    for layer in record::list(&state.pool, principal).await?.iter().filter(|layer| layer.is_vector()) {
        let _ = write!(
            types,
            "<FeatureType><Name>yergis:{}</Name><Title>{}</Title><Abstract>{}</Abstract>\
             <DefaultCRS>urn:ogc:def:crs:EPSG::4326</DefaultCRS><OtherCRS>urn:ogc:def:crs:EPSG::3857</OtherCRS>\
             <ows:WGS84BoundingBox><ows:LowerCorner>-180 -90</ows:LowerCorner>\
             <ows:UpperCorner>180 90</ows:UpperCorner></ows:WGS84BoundingBox></FeatureType>",
            escape(&layer.name),
            escape(&layer.title),
            escape(&layer.description),
        );
    }
    let url = escape(url);
    let operation = |name: &str, parameters: &str| {
        format!(
            "<ows:Operation name=\"{name}\"><ows:DCP><ows:HTTP><ows:Get xlink:href=\"{url}?\"/></ows:HTTP></ows:DCP>\
             {parameters}</ows:Operation>"
        )
    };
    let formats = "<ows:Parameter name=\"outputFormat\"><ows:AllowedValues>\
        <ows:Value>application/gml+xml; version=3.2</ows:Value><ows:Value>application/json</ows:Value>\
        </ows:AllowedValues></ows:Parameter>";
    let operations = [
        operation("GetCapabilities", ""),
        operation("DescribeFeatureType", ""),
        operation("GetFeature", formats),
    ]
    .concat();
    let constraint = |name: &str, value: &str| {
        format!(
            "<ows:Constraint name=\"{name}\"><ows:NoValues/><ows:DefaultValue>{value}</ows:DefaultValue></ows:Constraint>"
        )
    };
    let constraints = [
        constraint("ImplementsBasicWFS", "FALSE"),
        constraint("KVPEncoding", "TRUE"),
        constraint("ImplementsResultPaging", "TRUE"),
        constraint("CountDefault", &DEFAULT_COUNT.to_string()),
    ]
    .concat();
    Ok(xml(format!(
        "{HEADER}<WFS_Capabilities version=\"2.0.0\" xmlns=\"http://www.opengis.net/wfs/2.0\" \
         xmlns:ows=\"http://www.opengis.net/ows/1.1\" xmlns:fes=\"http://www.opengis.net/fes/2.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:yergis=\"{NAMESPACE}\">\
         <ows:ServiceIdentification><ows:Title>YerGIS</ows:Title><ows:ServiceType>WFS</ows:ServiceType>\
         <ows:ServiceTypeVersion>2.0.0</ows:ServiceTypeVersion></ows:ServiceIdentification>\
         <ows:OperationsMetadata>{operations}{constraints}</ows:OperationsMetadata>\
         <FeatureTypeList>{types}</FeatureTypeList><fes:Filter_Capabilities><fes:Conformance>\
         <fes:Constraint name=\"ImplementsQuery\"><ows:NoValues/><ows:DefaultValue>TRUE</ows:DefaultValue></fes:Constraint>\
         </fes:Conformance></fes:Filter_Capabilities></WFS_Capabilities>"
    )))
}

async fn find(state: &AppState, principal: &Principal, name: &str) -> Result<LayerRecord> {
    let name = name.rsplit(':').next().unwrap_or(name);
    let layer = record::find_by_name(&state.pool, principal, name).await?;
    if layer.is_vector() { Ok(layer) } else { Err(Error::NotFound) }
}

async fn describe(state: &AppState, principal: &Principal, parameters: &Parameters) -> Result<Response> {
    let layers = match parameters.either("typenames", "typename") {
        Some(names) => {
            let mut layers = Vec::new();
            for name in names.split(',') {
                layers.push(find(state, principal, name).await?);
            }
            layers
        }
        None => {
            record::list(&state.pool, principal).await?.into_iter().filter(LayerRecord::is_vector).collect()
        }
    };
    let mut body = format!(
        "{HEADER}<xsd:schema xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:gml=\"http://www.opengis.net/gml/3.2\" \
         xmlns:yergis=\"{NAMESPACE}\" targetNamespace=\"{NAMESPACE}\" elementFormDefault=\"qualified\">\
         <xsd:import namespace=\"http://www.opengis.net/gml/3.2\" schemaLocation=\"http://schemas.opengis.net/gml/3.2.1/gml.xsd\"/>"
    );
    for layer in layers {
        let source = layer.source(&state.pool).await?;
        let name = &source.layer_name;
        let geometry = match source.kind() {
            GeometryKind::Point => "gml:PointPropertyType",
            GeometryKind::Line => "gml:MultiCurvePropertyType",
            GeometryKind::Polygon => "gml:MultiSurfacePropertyType",
            GeometryKind::Mixed => "gml:GeometryPropertyType",
        };
        let _ = write!(
            body,
            "<xsd:element name=\"{name}\" type=\"yergis:{name}Type\" substitutionGroup=\"gml:AbstractFeature\"/>\
             <xsd:complexType name=\"{name}Type\"><xsd:complexContent><xsd:extension base=\"gml:AbstractFeatureType\">\
             <xsd:sequence><xsd:element name=\"geometriya\" type=\"{geometry}\" minOccurs=\"0\"/>"
        );
        for field in &source.fields {
            let kind = match field.kind {
                FieldType::Integer => "xsd:long",
                FieldType::Real => "xsd:double",
                FieldType::Boolean => "xsd:boolean",
                FieldType::Date => "xsd:date",
                FieldType::Text | FieldType::Other => "xsd:string",
            };
            let _ = write!(
                body,
                "<xsd:element name=\"{}\" type=\"{kind}\" minOccurs=\"0\" nillable=\"true\"/>",
                element_name(&field.name)
            );
        }
        body.push_str("</xsd:sequence></xsd:extension></xsd:complexContent></xsd:complexType>");
    }
    body.push_str("</xsd:schema>");
    Ok(([(header::CONTENT_TYPE, GML_MIME)], body).into_response())
}

/// `qatlam.15` ko'rinishidagi identifikator.
fn resource_id(text: &str) -> Option<i64> {
    text.rsplit('.').next()?.parse().ok()
}

/// Koordinata tizimi va o'qlar tartibi. `urn:` ko'rinishidagi 4326 da avval kenglik keladi.
fn parse_crs(text: &str) -> Result<(i32, bool)> {
    let is_formal = text.starts_with("urn:") || text.starts_with("http");
    match text.rsplit([':', '/', '#']).next() {
        Some("4326") => Ok((WGS84, is_formal)),
        Some("CRS84" | "84") => Ok((WGS84, false)),
        Some("3857" | "900913") => Ok((WEB_MERCATOR, false)),
        _ => Err(Error::BadRequest(format!("{text} qo'llanmaydi: EPSG:4326 yoki EPSG:3857 kerak"))),
    }
}

/// `a,b,c,d` yoki `a,b,c,d,crs`; tizim ko'rsatilmasa, xizmatning asosiy tizimi (kenglik birinchi).
fn parse_bbox(text: &str) -> Result<BoundingBox> {
    let parts: Vec<&str> = text.splitn(5, ',').collect();
    let (srid, is_flipped) = parts.get(4).map_or(Ok((WGS84, true)), |crs| parse_crs(crs))?;
    let mut bbox = BoundingBox::parse(&parts[..parts.len().min(4)].join(","), srid)?;
    if is_flipped {
        let [south, west, north, east] = bbox.corners;
        bbox.corners = [west, south, east, north];
    }
    Ok(bbox)
}

async fn features(
    state: &AppState,
    principal: &Principal,
    parameters: &Parameters,
    url: &str,
) -> Result<Response> {
    let names = parameters.either("typenames", "typename");
    let name = names.ok_or_else(|| Error::bad_request("TYPENAMES parametri kerak"))?;
    let source = find(state, principal, name).await?.source(&state.pool).await?;
    let number = |name: &str, legacy: &str| -> Result<Option<i64>> {
        let text = parameters.either(name, legacy);
        text.map(|text| text.parse().map_err(|_| Error::BadRequest(format!("{name} butun son bo'lsin"))))
            .transpose()
    };
    let limit = number("count", "maxfeatures")?.unwrap_or(DEFAULT_COUNT).clamp(0, MAX_PAGE);
    let offset = number("startindex", "startindex")?.unwrap_or(0).max(0);
    let (output_srid, _) = parameters.get("srsname").map_or(Ok((WGS84, true)), parse_crs)?;
    let ids = parameters
        .either("resourceid", "featureid")
        .map(|text| text.split(',').filter_map(resource_id).collect::<Vec<i64>>());
    let conditions = match parameters.get("filter") {
        Some(text) => filter::parse(text, &source)?,
        None => filter::Conditions::default(),
    };
    let selection = Selection {
        bbox: parameters.get("bbox").map(parse_bbox).transpose()?.or(conditions.bbox),
        ids: ids.or(conditions.ids),
        filter: conditions.filter,
        limit,
        offset,
        output_srid,
        ..Selection::default()
    };
    let matched = store::count(&state.pool, &source, &selection).await?;
    let format = parameters.get("outputformat").unwrap_or_default().to_lowercase();
    if format.contains("json") {
        let selection = Selection { output_srid: WGS84, ..selection };
        let features = store::select(&state.pool, &source, &selection).await?;
        let body = json!({
            "type": "FeatureCollection",
            "numberMatched": matched,
            "numberReturned": features.len(),
            "features": features,
        });
        return Ok(([(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response());
    }

    let hits_only = parameters.get("resulttype").is_some_and(|kind| kind.eq_ignore_ascii_case("hits"));
    let rows = if hits_only { Vec::new() } else { select_gml(state, &source, &selection).await? };
    let time: String =
        sqlx::query_scalar("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
            .fetch_one(&state.pool)
            .await?;
    let returned = rows.len();
    let has_next = offset + i64::try_from(returned).unwrap_or(0) < matched && returned > 0;
    let next = has_next.then(|| {
        let mut query = parameters.0.clone();
        query.insert("startindex".into(), (offset + limit).to_string());
        query.insert("count".into(), limit.to_string());
        let query = serde_urlencoded::to_string(&query).unwrap_or_default();
        format!(" next=\"{}\"", escape(&format!("{url}?{query}")))
    });
    let mut body = format!(
        "{HEADER}<wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
         xmlns:gml=\"http://www.opengis.net/gml/3.2\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns:yergis=\"{NAMESPACE}\" timeStamp=\"{time}\" numberMatched=\"{matched}\" numberReturned=\"{returned}\"{}>",
        next.unwrap_or_default()
    );
    for (id, geometry, properties) in rows {
        push_member(&mut body, &source, id, geometry.as_deref(), &properties);
    }
    body.push_str("</wfs:FeatureCollection>");
    Ok(([(header::CONTENT_TYPE, GML_MIME)], body).into_response())
}

type GmlRow = (i64, Option<String>, Json<Map<String, Value>>);

async fn select_gml(state: &AppState, source: &VectorSource, selection: &Selection) -> Result<Vec<GmlRow>> {
    // 1 – uzun (urn) CRS nomi, 16 – kenglik birinchi.
    let options = if selection.output_srid == WGS84 { 17 } else { 1 };
    let mut query = QueryBuilder::new(format!(
        "SELECT {id}::bigint,
                ST_AsGML(3, ST_Transform({geom}, {srid}), 9, {options}, 'gml', 'g' || {id}::text), {properties}
         FROM {table} t",
        id = source.id_sql(),
        geom = source.geom_sql(),
        srid = selection.output_srid,
        properties = store::properties_sql(source),
        table = source.table_sql(),
    ));
    selection.push_where(&mut query, source);
    query.push(format!(" ORDER BY {} LIMIT ", source.id_sql()));
    query.push_bind(selection.limit).push(" OFFSET ").push_bind(selection.offset);
    Ok(query.build_query_as().fetch_all(&state.pool).await?)
}

fn push_member(
    body: &mut String,
    source: &VectorSource,
    id: i64,
    geometry: Option<&str>,
    properties: &Map<String, Value>,
) {
    let name = &source.layer_name;
    let _ = write!(body, "<wfs:member><yergis:{name} gml:id=\"{name}.{id}\">");
    if let Some(geometry) = geometry {
        let _ = write!(body, "<yergis:geometriya>{geometry}</yergis:geometriya>");
    }
    for field in &source.fields {
        let element = element_name(&field.name);
        let text = match properties.get(&field.name) {
            None | Some(Value::Null) => {
                let _ = write!(body, "<yergis:{element} xsi:nil=\"true\"/>");
                continue;
            }
            Some(Value::String(text)) => escape(text),
            Some(other) => escape(&other.to_string()),
        };
        let _ = write!(body, "<yergis:{element}>{text}</yergis:{element}>");
    }
    let _ = write!(body, "</yergis:{name}></wfs:member>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_order_follows_the_crs_form() {
        let corners = |text: &str| parse_bbox(text).ok().map(|bbox| (bbox.corners, bbox.srid));
        let expected = Some(([60.0, 37.0, 70.0, 42.0], WGS84));
        assert_eq!(corners("37,60,42,70"), expected);
        assert_eq!(corners("37,60,42,70,urn:ogc:def:crs:EPSG::4326"), expected);
        assert_eq!(corners("60,37,70,42,EPSG:4326"), expected);
        assert_eq!(corners("1,2,3,4,urn:ogc:def:crs:EPSG::3857"), Some(([1.0, 2.0, 3.0, 4.0], WEB_MERCATOR)));
        assert_eq!(corners("1,2"), None);
    }
}
