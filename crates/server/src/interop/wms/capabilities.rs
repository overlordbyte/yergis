//! WMS XML hujjatlari.

use crate::layers::LayerRecord;

use super::MAX_SIDE;

const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

fn escape(text: &str) -> String {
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

pub fn exception(message: &str, legacy: bool) -> String {
    let message = escape(message);
    let root = if legacy {
        "<ServiceExceptionReport version=\"1.1.1\">"
    } else {
        "<ServiceExceptionReport version=\"1.3.0\" xmlns=\"http://www.opengis.net/ogc\">"
    };
    format!("{HEADER}{root}<ServiceException>{message}</ServiceException></ServiceExceptionReport>")
}

pub fn document(url: &str, layers: &[LayerRecord], legacy: bool) -> String {
    let url = escape(url);
    let resource =
        format!("xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{url}\"");
    let operation = |name: &str, formats: &[&str]| {
        let formats: String = formats.iter().map(|format| format!("<Format>{format}</Format>")).collect();
        format!(
            "<{name}>{formats}<DCPType><HTTP><Get><OnlineResource {resource}/></Get></HTTP></DCPType></{name}>"
        )
    };
    let requests = [
        operation("GetCapabilities", &[if legacy { "application/vnd.ogc.wms_xml" } else { "text/xml" }]),
        operation("GetMap", &["image/png"]),
        operation("GetFeatureInfo", &["text/plain", "application/json"]),
    ]
    .concat();
    let layers: String = layers
        .iter()
        // Mijozlar ro'yxatni tepadan pastga chizilish tartibi deb ko'rsatadi, bizda ham birinchi – eng tepada.
        .map(|layer| {
            format!(
                "<Layer queryable=\"1\"><Name>{}</Name><Title>{}</Title><Abstract>{}</Abstract></Layer>",
                escape(&layer.name),
                escape(&layer.title),
                escape(&layer.description),
            )
        })
        .collect();
    // Qamrov umumiy beriladi: har bir jadvalnikini hisoblash ro'yxatni juda sekinlashtirardi.
    if legacy {
        return format!(
            "{HEADER}<!DOCTYPE WMT_MS_Capabilities SYSTEM \"http://schemas.opengis.net/wms/1.1.1/WMS_MS_Capabilities.dtd\">\
             <WMT_MS_Capabilities version=\"1.1.1\"><Service><Name>OGC:WMS</Name><Title>YerGIS</Title>\
             <OnlineResource {resource}/></Service><Capability><Request>{requests}</Request>\
             <Exception><Format>application/vnd.ogc.se_xml</Format></Exception><Layer><Title>YerGIS</Title>\
             <SRS>EPSG:3857</SRS><SRS>EPSG:4326</SRS>\
             <LatLonBoundingBox minx=\"-180\" miny=\"-85\" maxx=\"180\" maxy=\"85\"/>\
             {layers}</Layer></Capability></WMT_MS_Capabilities>"
        );
    }
    format!(
        "{HEADER}<WMS_Capabilities version=\"1.3.0\" xmlns=\"http://www.opengis.net/wms\"><Service><Name>WMS</Name>\
         <Title>YerGIS</Title><OnlineResource {resource}/><MaxWidth>{MAX_SIDE}</MaxWidth><MaxHeight>{MAX_SIDE}</MaxHeight>\
         </Service><Capability><Request>{requests}</Request><Exception><Format>XML</Format></Exception>\
         <Layer><Title>YerGIS</Title><CRS>EPSG:3857</CRS><CRS>EPSG:4326</CRS><CRS>CRS:84</CRS>\
         <EX_GeographicBoundingBox><westBoundLongitude>-180</westBoundLongitude><eastBoundLongitude>180</eastBoundLongitude>\
         <southBoundLatitude>-85</southBoundLatitude><northBoundLatitude>85</northBoundLatitude></EX_GeographicBoundingBox>\
         <BoundingBox CRS=\"CRS:84\" minx=\"-180\" miny=\"-85\" maxx=\"180\" maxy=\"85\"/>\
         {layers}</Layer></Capability></WMS_Capabilities>"
    )
}

#[cfg(test)]
mod tests {
    use super::exception;

    #[test]
    fn messages_cannot_inject_xml() {
        let xml = exception("<a href=\"x\">\u{1}&", false);
        assert!(xml.contains("<ServiceException>&lt;a href=&quot;x&quot;&gt;&amp;</ServiceException>"));
    }
}
