// MapLibre va Terra Draw bilan ishlaydigan yupqa qatlam. Mantiq Rust tomonda: src/bridge.rs.
import { mapStyle } from "./basemap.js";

/* global maplibregl, terraDraw, terraDrawMaplibreGlAdapter */

const ROUTE_COLOR = "#2f5fd0";
const HOME = { center: [64.5, 41.4], zoom: 5 };
const HIGHLIGHT = "yergis-highlight";
const HIGHLIGHT_COLOR = "#e9b44c";
const CLICK_TOLERANCE = 5;
const SNAP_PIXELS = 12;
const SNAP_MIN_ZOOM = 12;
const SNAP_LIMIT = 2000;
const EMPTY = { type: "FeatureCollection", features: [] };
const SHAPES = { point: "Point", line: "LineString", polygon: "Polygon" };

let map;
let draw;
let ready = false;
let layers = [];
let pendingLayers = null;
/** Tahrirlanayotgan poligonlarning teshiklari: Terra Draw ularni qo'llamaydi, saqlashda qaytarib qo'shiladi. */
const holes = new Map();
let isMultipart = false;
/** Yopishtirish uchun qo'shni nuqtalar va ular olinadigan qatlam. */
let snapVertices = [];
let snapSource = null;

export function init(container, basemap, emit) {
  map = new maplibregl.Map({
    container,
    style: mapStyle(JSON.parse(basemap)),
    ...HOME,
    maxZoom: 22,
    dragRotate: false,
    pitchWithRotate: false,
  });
  map.touchZoomRotate.disableRotation();
  // Panellar ochilib-yopilganda xarita o'lchamini o'zi moslaydi.
  new ResizeObserver(() => map.resize()).observe(map.getContainer());
  map.addControl(new maplibregl.ScaleControl(), "bottom-left");

  map.on("load", () => {
    addHighlight();
    addRoute();
    startDrawing(emit);
    ready = true;
    if (pendingLayers) setLayers(pendingLayers);
    map.on("moveend", loadSnapVertices);
  });
  map.on("mousemove", ({ lngLat }) => emit("move", JSON.stringify([lngLat.lng, lngLat.lat])));
  const reportView = () => {
    const { lng, lat } = map.getCenter();
    emit("view", JSON.stringify([lng, lat, map.getZoom()]));
  };
  map.on("move", reportView);
  map.on("load", reportView);
  map.on("moveend", rememberView);
  map.on("contextmenu", ({ lngLat, originalEvent }) => {
    originalEvent.preventDefault();
    if (!ready || draw.getMode() !== "static") return;
    emit("menu", JSON.stringify([originalEvent.clientX, originalEvent.clientY, lngLat.lng, lngLat.lat]));
  });
  map.on("click", ({ point, lngLat }) => {
    if (!ready || draw.getMode() !== "static") return;
    emit("press", JSON.stringify([lngLat.lng, lngLat.lat]));
    const hits = featuresAt(point).map(({ source, id }) => [Number(source.slice(6)), id]);
    emit("click", JSON.stringify(hits));
  });
}

/** Ko'rilgan joylar tarixi: "Oldingi" va "Keyingi" tugmalari uchun. */
let visited = [];
let current = -1;
let isTravelling = false;

function rememberView() {
  if (isTravelling) {
    isTravelling = false;
    return;
  }
  visited = [...visited.slice(0, current + 1), { center: map.getCenter(), zoom: map.getZoom() }].slice(-50);
  current = visited.length - 1;
}

export function travel(step) {
  const target = visited[current + step];
  if (!target) return;
  current += step;
  isTravelling = true;
  map.easeTo({ ...target, duration: 300 });
}

export function zoomBy(steps) {
  map.easeTo({ zoom: map.getZoom() + steps, duration: 250 });
}

export function home() {
  map.easeTo({ ...HOME, duration: 500 });
}

export function setBasemap(shown) {
  const apply = () => {
    for (const { id, source } of map.getStyle().layers) {
      if (source === "basemap") map.setLayoutProperty(id, "visibility", shown ? "visible" : "none");
    }
  };
  if (map.isStyleLoaded()) apply();
  else map.once("load", apply);
}

export function resize() {
  map?.resize();
}

/** Bosilgan joydagi obyektlar, eng tepadagisi birinchi. */
function featuresAt({ x, y }) {
  const box = [[x - CLICK_TOLERANCE, y - CLICK_TOLERANCE], [x + CLICK_TOLERANCE, y + CLICK_TOLERANCE]];
  const ids = layers.filter(({ geometry }) => geometry !== "raster").flatMap((layer) => styleLayersOf(layer).map(({ id }) => id));
  return map.queryRenderedFeatures(box, { layers: ids.filter((id) => map.getLayer(id)) })
    // Yozuv nuqtasida obyekt raqami yo'q; uning ostidagi poligon baribir topiladi.
    .filter(({ id }) => id !== undefined);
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

/** Marshrut: chiziq va bosilgan nuqtalar. */
function addRoute() {
  const id = `${HIGHLIGHT}-route`;
  map.addSource(id, { type: "geojson", data: EMPTY });
  const line = { type: "line", source: id, filter: ["==", ["geometry-type"], "LineString"], layout: { "line-cap": "round", "line-join": "round" } };
  const stops = { source: id, filter: ["==", ["geometry-type"], "Point"] };
  map.addLayer({ ...line, id: `${id}-edge`, paint: { "line-color": "#fff", "line-width": 9 } });
  map.addLayer({ ...line, id: `${id}-line`, paint: { "line-color": ROUTE_COLOR, "line-width": 5 } });
  map.addLayer({
    ...stops, id: `${id}-stop`, type: "circle",
    paint: { "circle-radius": 10, "circle-color": ROUTE_COLOR, "circle-stroke-color": "#fff", "circle-stroke-width": 2 },
  });
  map.addLayer({
    ...stops, id: `${id}-number`, type: "symbol", paint: { "text-color": "#fff" },
    layout: { "text-field": ["get", "number"], "text-font": ["Noto Sans Regular"], "text-size": 12, "text-allow-overlap": true },
  });
}

export function setRoute(line, stops) {
  if (!ready) return;
  const feature = (geometry, properties) => ({ type: "Feature", geometry, properties });
  const points = JSON.parse(stops).map((coordinates, index) => feature({ type: "Point", coordinates }, { number: `${index + 1}` }));
  const features = line ? [feature(JSON.parse(line), {}), ...points] : points;
  map.getSource(`${HIGHLIGHT}-route`).setData({ type: "FeatureCollection", features });
}

/** Toifalar bo'yicha rang ifodasi yoki bitta rang. */
function colorOf({ color, category }) {
  if (!category?.colors.length) return color;
  const pairs = category.colors.flatMap(({ value, color: own }) => [value, own]);
  return ["match", ["to-string", ["get", category.field]], ...pairs, color];
}

/** Poligon yozuvi uchun server alohida bitta nuqta beradi, aks holda u har bir tile'da takrorlanardi. */
function labelOf(layer) {
  const isPolygon = layer.geometry === "polygon";
  return {
    id: `layer-${layer.id}-label`, type: "symbol", source: `layer-${layer.id}`,
    "source-layer": isPolygon ? `${layer.name}__label` : layer.name,
    minzoom: layer.min_zoom, maxzoom: layer.max_zoom,
    layout: {
      "text-field": ["to-string", ["get", isPolygon ? "label" : layer.label_field]], "text-font": ["Noto Sans Regular"], "text-size": 12,
      "symbol-placement": layer.geometry === "line" ? "line-center" : "point",
      ...(layer.geometry === "point" && { "text-anchor": "top", "text-offset": [0, 0.6] }),
    },
    paint: { "text-color": "#16282f", "text-halo-color": "#fff", "text-halo-width": 1.5 },
  };
}

/** Qatlam ko'rinishi: `{id, name, version, geometry, color, opacity, size, min_zoom, max_zoom}`. */
function styleLayersOf(layer) {
  if (layer.geometry === "raster") {
    return [{
      id: `layer-${layer.id}-raster`, type: "raster", source: `layer-${layer.id}`,
      minzoom: layer.min_zoom, maxzoom: layer.max_zoom, paint: { "raster-opacity": layer.opacity },
    }];
  }
  const { opacity, size } = layer;
  const color = colorOf(layer);
  const shapes = layer.geometry === "mixed" ? ["polygon", "line", "point"] : [layer.geometry];
  const drawn = shapes.flatMap((shape) => {
    const base = {
      source: `layer-${layer.id}`, "source-layer": layer.name,
      minzoom: layer.min_zoom, maxzoom: layer.max_zoom, filter: ["==", ["geometry-type"], SHAPES[shape]],
    };
    const id = `layer-${layer.id}-${shape}`;
    switch (shape) {
      case "polygon": if (layer.height_field) return [{
        ...base, id, type: "fill-extrusion",
        paint: {
          "fill-extrusion-color": color, "fill-extrusion-opacity": Math.max(opacity, 0.4),
          "fill-extrusion-height": ["to-number", ["get", layer.height_field], 0],
        },
      }];
      return [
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
  return layer.label_field ? [...drawn, labelOf(layer)] : drawn;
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
    const isRaster = layer.geometry === "raster";
    const tiles = [`${location.origin}/tiles/${layer.name}/{z}/{x}/{y}?v=${layer.version}`];
    const known = previous.get(layer.id);
    if (!known) {
      map.addSource(source, isRaster ? { type: "raster", tiles, tileSize: 256, maxzoom: 22 } : { type: "vector", tiles, maxzoom: 22 });
      for (const spec of styleLayersOf(layer)) map.addLayer(spec);
    } else {
      if (known.version !== layer.version) map.getSource(source).setTiles(tiles);
      for (const { id } of styleLayersOf(layer)) map.moveLayer(id);
    }
  }
  layers = next;
  // Tepada: avval yozuvlar, ular ustida belgilash, eng ustida chizish qatlamlari.
  const ids = map.getStyle().layers.map(({ id }) => id);
  for (const isOnTop of [(id) => id.endsWith("-label"), (id) => id.startsWith(HIGHLIGHT), (id) => id.startsWith("td-")]) {
    ids.filter(isOnTop).forEach((id) => map.moveLayer(id));
  }
}

export function highlight(json) {
  if (ready) map.getSource(HIGHLIGHT).setData(json ? { type: "Feature", properties: {}, geometry: JSON.parse(json) } : EMPTY);
}

export function fitBounds([west, south, east, north]) {
  map.fitBounds([[west, south], [east, north]], { padding: 60, maxZoom: 16, duration: 600 });
}

function startDrawing(emit) {
  const snapping = { toCustom: nearestVertex };
  const coordinates = { midpoints: true, draggable: true, deletable: true, snappable: snapping };
  const editable = { feature: { draggable: true, coordinates } };
  draw = new terraDraw.TerraDraw({
    adapter: new terraDrawMaplibreGlAdapter.TerraDrawMapLibreGLAdapter({ map, coordinatePrecision: 9 }),
    modes: [
      new terraDraw.TerraDrawPointMode(),
      new terraDraw.TerraDrawLineStringMode({ snapping }),
      new terraDraw.TerraDrawPolygonMode({ snapping }),
      new terraDraw.TerraDrawSelectMode({
        allowManualDeselection: false,
        flags: { point: { feature: { draggable: true } }, linestring: editable, polygon: editable },
      }),
    ],
  });
  draw.start();
  let scheduled = false;
  draw.on("change", () => {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      scheduled = false;
      emit("change", "null");
    });
  });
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

/** Chizishni boshlaydi; `layerId` berilsa, shu qatlam nuqtalariga yopishadi. */
export function startDraw(mode, layerId) {
  stopDraw();
  draw.setMode(mode);
  snapTo(layerId);
}

export function stopDraw() {
  if (!ready) return;
  draw.setMode("static");
  draw.clear();
  holes.clear();
  isMultipart = false;
  snapTo(undefined);
}

function snapTo(layerId, featureId) {
  snapVertices = [];
  snapSource = layerId === undefined ? null : { layerId, featureId };
  loadSnapVertices();
}

async function loadSnapVertices() {
  const source = snapSource;
  if (!source || map.getZoom() < SNAP_MIN_ZOOM) {
    snapVertices = [];
    return;
  }
  const bbox = map.getBounds().toArray().flat().join(",");
  const response = await fetch(`/api/layers/${source.layerId}/features?limit=${SNAP_LIMIT}&bbox=${bbox}`);
  if (!response.ok || source !== snapSource) return;
  const { features } = await response.json();
  const vertices = [];
  const collect = (value) => {
    if (typeof value[0] === "number") vertices.push(value);
    else value.forEach(collect);
  };
  for (const { id, geometry } of features) {
    if (geometry && id !== source.featureId) collect(geometry.coordinates);
  }
  snapVertices = vertices;
}

function nearestVertex({ lng, lat, containerX, containerY }) {
  const corner = map.unproject([containerX + SNAP_PIXELS, containerY + SNAP_PIXELS]);
  const [reachX, reachY] = [Math.abs(corner.lng - lng), Math.abs(corner.lat - lat)];
  let nearest;
  let shortest = 1;
  for (const [x, y] of snapVertices) {
    const distance = Math.hypot((x - lng) / reachX, (y - lat) / reachY);
    if (distance < shortest) [nearest, shortest] = [[x, y], distance];
  }
  return nearest;
}

/** Mavjud shaklni tahrirga ochadi, ko'p qismli va teshikli bo'lsa ham. */
export function editGeometry(json, layerId, featureId) {
  stopDraw();
  const { type, coordinates } = JSON.parse(json);
  if (!coordinates) return false;
  const multi = type.startsWith("Multi");
  const single = multi ? type.slice(5) : type;
  const parts = multi ? coordinates : [coordinates];
  const results = draw.addFeatures(parts.map((part) => ({
    type: "Feature",
    geometry: { type: single, coordinates: single === "Polygon" ? [part[0]] : part },
    properties: { mode: single.toLowerCase() },
  })));
  if (!results.every(({ valid }) => valid)) {
    stopDraw();
    return false;
  }
  if (single === "Polygon") results.forEach(({ id }, index) => holes.set(id, parts[index].slice(1)));
  isMultipart = parts.length > 1;
  draw.setMode("select");
  draw.selectFeature(results[0].id);
  snapTo(layerId, featureId);
  return true;
}

/** Chizilgan yoki tahrirlangan shakl, GeoJSON matni. */
export function currentGeometry() {
  const shapes = draw.getSnapshot().filter(({ properties }) =>
    ["point", "linestring", "polygon"].includes(properties.mode)
    && !properties.midPoint && !properties.selectionPoint && !properties.snappingPoint);
  if (!shapes.length) return undefined;
  const parts = shapes.map(({ id, geometry }) =>
    geometry.type === "Polygon" ? [...geometry.coordinates, ...(holes.get(id) ?? [])] : geometry.coordinates);
  const { type } = shapes[0].geometry;
  return JSON.stringify(isMultipart ? { type: `Multi${type}`, coordinates: parts } : { type, coordinates: parts[0] });
}

/** 3D ko'rinish uchun xaritani qiyalatadi. */
export function setTilt(enabled) {
  map.easeTo({ pitch: enabled ? 55 : 0, bearing: enabled ? -20 : 0, duration: 600 });
  const action = enabled ? "enable" : "disable";
  map.dragRotate[action]();
  map.touchZoomRotate[`${action}Rotation`]();
}

/** Chop etish uchun rasm va uning yerdagi kengligi, metr. */
export function snapshot() {
  return new Promise((resolve) => {
    // Rasmni faqat chizilgan zahoti olish mumkin: brauzer keyin buferni tozalaydi.
    map.once("render", () => {
      const canvas = map.getCanvas();
      const middle = map.getContainer().clientHeight / 2;
      const [left, right] = [map.unproject([0, middle]), map.unproject([map.getContainer().clientWidth, middle])];
      resolve(JSON.stringify({ image: canvas.toDataURL("image/png"), width: left.distanceTo(right), aspect: canvas.width / canvas.height }));
    });
    map.triggerRepaint();
  });
}
