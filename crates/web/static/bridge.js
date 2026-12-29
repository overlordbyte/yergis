// MapLibre va Terra Draw bilan ishlaydigan yupqa qatlam. Mantiq Rust tomonda: src/bridge.rs.
/* global maplibregl, terraDraw, terraDrawMaplibreGlAdapter */

const HIGHLIGHT = "yergis-highlight";
const HIGHLIGHT_COLOR = "#e9b44c";
const CLICK_TOLERANCE = 5;
const EMPTY = { type: "FeatureCollection", features: [] };
const SHAPES = { point: "Point", line: "LineString", polygon: "Polygon" };

let map;
let draw;
let ready = false;
let layers = [];
let pendingLayers = null;

export function init(container, basemapUrl, attribution, emit) {
  const sources = {};
  const styleLayers = [{ id: "background", type: "background", paint: { "background-color": "#e6ebea" } }];
  if (basemapUrl) {
    sources.basemap = { type: "raster", tiles: [basemapUrl], tileSize: 256, maxzoom: 19, attribution };
    styleLayers.push({ id: "basemap", type: "raster", source: "basemap" });
  }
  map = new maplibregl.Map({
    container,
    style: { version: 8, sources, layers: styleLayers },
    center: [64.5, 41.4],
    zoom: 5,
    maxZoom: 22,
    dragRotate: false,
    pitchWithRotate: false,
  });
  map.touchZoomRotate.disableRotation();
  map.addControl(new maplibregl.NavigationControl({ showCompass: false }), "top-right");
  map.addControl(new maplibregl.ScaleControl(), "bottom-right");

  map.on("load", () => {
    addHighlight();
    startDrawing(emit);
    ready = true;
    if (pendingLayers) setLayers(pendingLayers);
  });
  map.on("mousemove", ({ lngLat }) => emit("move", JSON.stringify([lngLat.lng, lngLat.lat, map.getZoom()])));
  map.on("click", ({ point }) => {
    if (!ready || draw.getMode() !== "static") return;
    const hit = featureAt(point);
    emit("click", hit ? JSON.stringify([Number(hit.source.slice(6)), hit.id]) : "null");
  });
}

export function resize() {
  map?.resize();
}

function featureAt({ x, y }) {
  const box = [[x - CLICK_TOLERANCE, y - CLICK_TOLERANCE], [x + CLICK_TOLERANCE, y + CLICK_TOLERANCE]];
  const ids = layers.flatMap((layer) => styleLayersOf(layer).map(({ id }) => id));
  return map.queryRenderedFeatures(box, { layers: ids.filter((id) => map.getLayer(id)) })[0];
}

function addHighlight() {
  map.addSource(HIGHLIGHT, { type: "geojson", data: EMPTY });
  map.addLayer({
    id: `${HIGHLIGHT}-line`, type: "line", source: HIGHLIGHT, filter: ["!=", ["geometry-type"], "Point"],
    paint: { "line-color": HIGHLIGHT_COLOR, "line-width": 4 },
  });
  map.addLayer({
    id: `${HIGHLIGHT}-point`, type: "circle", source: HIGHLIGHT, filter: ["==", ["geometry-type"], "Point"],
    paint: {
      "circle-radius": 9, "circle-color": "transparent",
      "circle-stroke-color": HIGHLIGHT_COLOR, "circle-stroke-width": 4,
    },
  });
}

/** Qatlam ko'rinishi: `{id, name, version, geometry, color, opacity, size, min_zoom, max_zoom}`. */
function styleLayersOf(layer) {
  const { color, opacity, size } = layer;
  const shapes = layer.geometry === "mixed" ? ["polygon", "line", "point"] : [layer.geometry];
  return shapes.flatMap((shape) => {
    const base = {
      source: `layer-${layer.id}`, "source-layer": layer.name,
      minzoom: layer.min_zoom, maxzoom: layer.max_zoom, filter: ["==", ["geometry-type"], SHAPES[shape]],
    };
    const id = `layer-${layer.id}-${shape}`;
    switch (shape) {
      case "polygon": return [
        { ...base, id, type: "fill", paint: { "fill-color": color, "fill-opacity": opacity } },
        { ...base, id: `${id}-edge`, type: "line", paint: { "line-color": color, "line-width": Math.min(size, 3) } },
      ];
      case "line": return [{
        ...base, id, type: "line", layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": color, "line-opacity": opacity, "line-width": size },
      }];
      default: return [{
        ...base, id, type: "circle",
        paint: {
          "circle-color": color, "circle-opacity": opacity, "circle-radius": size + 2,
          "circle-stroke-color": "#fff", "circle-stroke-width": 1.5,
        },
      }];
    }
  });
}

/** Xaritani berilgan ro'yxatga moslaydi; ro'yxatdagi birinchi qatlam eng tepada chiziladi. */
export function setLayers(json) {
  if (!ready) {
    pendingLayers = json;
    return;
  }
  const next = JSON.parse(json);
  const drawingKey = ({ version, ...layer }) => JSON.stringify(layer);
  const kept = new Map(next.map((layer) => [layer.id, layer]));
  const previous = new Map();
  for (const layer of layers) {
    const replacement = kept.get(layer.id);
    if (replacement && drawingKey(replacement) === drawingKey(layer)) {
      previous.set(layer.id, layer);
      continue;
    }
    for (const { id } of styleLayersOf(layer)) if (map.getLayer(id)) map.removeLayer(id);
    map.removeSource(`layer-${layer.id}`);
  }
  for (const layer of [...next].reverse()) {
    const source = `layer-${layer.id}`;
    const tiles = [`${location.origin}/tiles/${layer.name}/{z}/{x}/{y}.pbf?v=${layer.version}`];
    const known = previous.get(layer.id);
    if (!known) {
      map.addSource(source, { type: "vector", tiles, maxzoom: 22 });
      for (const spec of styleLayersOf(layer)) map.addLayer(spec);
    } else {
      if (known.version !== layer.version) map.getSource(source).setTiles(tiles);
      for (const { id } of styleLayersOf(layer)) map.moveLayer(id);
    }
  }
  layers = next;
  // Belgilash va chizish qatlamlari doim tepada tursin.
  for (const { id } of map.getStyle().layers) {
    if (id.startsWith(HIGHLIGHT) || id.startsWith("td-")) map.moveLayer(id);
  }
}

export function highlight(json) {
  if (ready) map.getSource(HIGHLIGHT).setData(json ? { type: "Feature", properties: {}, geometry: JSON.parse(json) } : EMPTY);
}

export function fitBounds([west, south, east, north]) {
  map.fitBounds([[west, south], [east, north]], { padding: 60, maxZoom: 16, duration: 600 });
}

function startDrawing(emit) {
  const editable = { feature: { draggable: true, coordinates: { midpoints: true, draggable: true, deletable: true } } };
  draw = new terraDraw.TerraDraw({
    adapter: new terraDrawMaplibreGlAdapter.TerraDrawMapLibreGLAdapter({ map }),
    modes: [
      new terraDraw.TerraDrawPointMode(),
      new terraDraw.TerraDrawLineStringMode(),
      new terraDraw.TerraDrawPolygonMode(),
      new terraDraw.TerraDrawSelectMode({
        allowManualDeselection: false,
        flags: { point: { feature: { draggable: true } }, linestring: editable, polygon: editable },
      }),
    ],
  });
  draw.start();
  draw.on("finish", (id, { action }) => {
    if (action !== "draw") return;
    // Hodisa ichida rejim almashtirilmaydi: Terra Draw avval o'z ishini tugatsin.
    setTimeout(() => {
      draw.setMode("select");
      draw.selectFeature(id);
      emit("drawn", "null");
    });
  });
}

export function startDraw(mode) {
  stopDraw();
  draw.setMode(mode);
}

export function stopDraw() {
  if (!ready) return;
  draw.setMode("static");
  draw.clear();
}

/** Mavjud shaklni tahrirga ochadi. Ko'p qismli yoki teshikli shakl uchun `false` qaytaradi. */
export function editGeometry(json) {
  stopDraw();
  let { type, coordinates } = JSON.parse(json);
  if (type.startsWith("Multi")) {
    if (coordinates.length !== 1) return false;
    type = type.slice(5);
    [coordinates] = coordinates;
  }
  if (type === "Polygon" && coordinates.length !== 1) return false;
  const mode = type.toLowerCase();
  const [result] = draw.addFeatures([{ type: "Feature", geometry: { type, coordinates }, properties: { mode } }]);
  if (!result?.valid) return false;
  draw.setMode("select");
  draw.selectFeature(result.id);
  return true;
}

/** Chizilgan yoki tahrirlangan shakl, GeoJSON matni. */
export function currentGeometry() {
  const shape = draw.getSnapshot().find(({ properties }) =>
    ["point", "linestring", "polygon"].includes(properties.mode) && !properties.midPoint && !properties.selectionPoint);
  return shape ? JSON.stringify(shape.geometry) : undefined;
}
