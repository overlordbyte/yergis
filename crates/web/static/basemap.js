// O'z asos xaritangiz uchun sokin ko'rinish: ma'lumot qatlamlari undan ajralib turadi.
// Tile'lar OpenMapTiles sxemasida bo'lishi kerak (Planetiler shunday yaratadi).

const FONT = ["Noto Sans Regular"];
const ROADS = [
  ["minor", ["minor", "service", "track", "path"], "#fff", 0.6, 13],
  ["street", ["secondary", "tertiary"], "#fff", 1.4, 9],
  ["highway", ["motorway", "trunk", "primary"], "#f6e3b4", 2.2, 5],
];
const PLACES = [["village", 11, 12], ["town", 13, 8], ["city", 16, 4]];

const width = (base) => ["interpolate", ["exponential", 1.5], ["zoom"], 6, base * 0.5, 12, base * 1.6, 18, base * 11];
const name = ["coalesce", ["get", "name:uz"], ["get", "name:latin"], ["get", "name"]];

function label(id, sourceLayer, extra) {
  return {
    id, type: "symbol", source: "basemap", "source-layer": sourceLayer, ...extra,
    layout: { "text-field": name, "text-font": FONT, "text-size": 12, ...extra.layout },
    paint: { "text-color": "#43565c", "text-halo-color": "#fff", "text-halo-width": 1.4 },
  };
}

function vectorLayers() {
  const area = (id, sourceLayer, color, extra = {}) => ({
    id, type: "fill", source: "basemap", "source-layer": sourceLayer, paint: { "fill-color": color }, ...extra,
  });
  const roads = ROADS.map(([id, classes, color, size, minzoom]) => ({
    id: `road-${id}`, type: "line", source: "basemap", "source-layer": "transportation", minzoom,
    filter: ["in", ["get", "class"], ["literal", classes]],
    layout: { "line-cap": "round", "line-join": "round" },
    paint: { "line-color": color, "line-width": width(size) },
  }));
  const places = PLACES.map(([kind, size, minzoom]) => label(`place-${kind}`, "place", {
    minzoom, filter: ["==", ["get", "class"], kind], layout: { "text-size": size },
  }));
  return [
    area("landcover", "landcover", "#dbe6d6"),
    area("landuse", "landuse", "#e3e5df"),
    area("park", "park", "#d3e3cd"),
    area("water", "water", "#b7d3dc"),
    {
      id: "waterway", type: "line", source: "basemap", "source-layer": "waterway",
      paint: { "line-color": "#b7d3dc", "line-width": width(0.8) },
    },
    area("building", "building", "#d6d6cf", { minzoom: 14 }),
    ...roads,
    {
      id: "boundary", type: "line", source: "basemap", "source-layer": "boundary",
      filter: ["<=", ["get", "admin_level"], 4],
      paint: { "line-color": "#93a3a6", "line-width": 1, "line-dasharray": [4, 3] },
    },
    label("road-name", "transportation_name", { minzoom: 14, layout: { "symbol-placement": "line", "text-size": 11 } }),
    ...places,
  ];
}

/** `{kind, url, attribution, max_zoom}` yoki `null` uchun MapLibre uslubi. */
export function mapStyle(basemap) {
  const style = {
    version: 8, sources: {},
    layers: [{ id: "background", type: "background", paint: { "background-color": "#e9ecea" } }],
  };
  if (!basemap) return style;
  const { kind, url, attribution, max_zoom: maxzoom } = basemap;
  const tiles = [url.startsWith("/") ? location.origin + url : url];
  if (kind === "vector") {
    style.sources.basemap = { type: "vector", tiles, maxzoom, attribution };
    style.layers.push(...vectorLayers());
  } else {
    style.sources.basemap = { type: "raster", tiles, tileSize: 256, maxzoom, attribution };
    style.layers.push({ id: "basemap", type: "raster", source: "basemap" });
  }
  return style;
}
