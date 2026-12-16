'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const hover = azul.HoverEventFilter;

const CLICK = azul.EventFilter.hover(hover.MouseUp);

const ZOOM_BUTTON = 'width: 30px; height: 30px; ' +
  'line-height: 30px; text-align: center; ' +
  'background: white; color: #333333; ' +
  'border: 1px solid #b0b0b0; border-radius: 6px; ' +
  'margin-right: 6px; font-size: 18px; cursor: pointer;';
const HEADER_STYLE = 'display: flex; flex-direction: row; ' +
  'align-items: center; padding: 10px 14px; ' +
  'background: #2f3b4f; color: white;';
const TITLE_STYLE = 'font-size: 17px; font-weight: bold; ' +
  'margin-right: 14px;';
const SUBTITLE_STYLE = 'font-size: 12px; color: #c7d0dc;';
const CONTROLS_STYLE = 'position: absolute; left: 12px; ' +
  'top: 12px; display: flex; flex-direction: row;';
const FRAME_STYLE = 'flex-grow: 1; margin: 12px; ' +
  'border-radius: 14px; overflow: hidden; ' +
  'border: 1px solid #c3cad4; background: #dfe5ec; ' +
  'position: relative;';
const FOOTER_STYLE = 'padding: 6px 14px; ' +
  'background: #f7f9fb; border-top: 1px solid #d3d9e2; ' +
  'color: #55606e; font-size: 11px;';
const BODY_STYLE = 'display: flex; flex-direction: column; ' +
  'height: 100%; margin: 0; padding: 0; ' +
  'background: #eef1f5; font-family: sans-serif;';
const MAP_STYLE = 'width: 100%; height: 100%;';

function newState() {
  const viewport = azul.MapViewport.createDefault()
    .with({
      centreLatDeg: 48.2082,
      centreLonDeg: 16.3738,
      zoom: 6.0,
      bearingDeg: 0.0,
      pitchDeg: 0.0,
    });
  const config = azul.HttpClientConfig.create();
  return {
    viewport,
    tiles: azul.HttpClient.create(config),
    workers: azul.ThreadPool.create(4),
  };
}

function label(text, css) {
  return azul.Dom.createSpanWithText(text).withCss(css);
}

function zoomButton(glyph, name, data, callback) {
  const role = azul.AccessibilityRole.PushButton;
  const info = azul.AccessibilityInfo.named(name, role);
  return label(glyph, ZOOM_BUTTON)
    .withCallback(CLICK, data, callback)
    .withAccessibilityInfo(info);
}

function changeZoom(data, delta) {
  const zoom = data.viewport.zoom + delta;
  data.viewport.zoom = Math.max(1.0, Math.min(14.0, zoom));
  return azul.Update.RefreshDom;
}

function onZoomIn(data, _info) {
  return changeZoom(data, 1.0);
}

function onZoomOut(data, _info) {
  return changeZoom(data, -1.0);
}

function onMapMount(data, _info, setup) {
  return setup
    .withHttpClient(data.tiles.clone())
    .withThreadPool(data.workers.clone())
    .withMaxInFlight(8);
}

function headerBar(data) {
  const zoom = data.viewport.zoom.toFixed(0);
  const title = label('Azul Maps', TITLE_STYLE);
  const subtitle = label(
    `vector tiles over HTTPS   -   zoom ${zoom}`,
    SUBTITLE_STYLE,
  );
  return azul.Dom.createDiv()
    .withCss(HEADER_STYLE)
    .addChild(title)
    .addChild(subtitle);
}

function zoomControls(data) {
  const plus = zoomButton('+', 'Zoom in', data, onZoomIn);
  const minus = zoomButton('-', 'Zoom out', data, onZoomOut);
  return azul.Dom.createDiv()
    .withCss(CONTROLS_STYLE)
    .addChild(plus)
    .addChild(minus);
}

function layout(data, _info) {
  const layer = azul.MapTileLayer.createDefault();
  const credit = layer.attribution;

  const map = azul.MapWidget.create(layer)
    .withTheme(azul.MapTheme.System)
    .withViewport(data.viewport)
    .withOnMount(data, onMapMount)
    .dom()
    .withCss(MAP_STYLE);

  const frame = azul.Dom.createDiv()
    .withCss(FRAME_STYLE)
    .addChild(map)
    .addChild(zoomControls(data));

  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(headerBar(data))
    .addChild(frame)
    .addChild(label(credit, FOOTER_STYLE));
}

const window = azul.WindowCreateOptions.create(layout)
  .with({
    windowState: {
      title: 'Azul Maps',
      size: { dimensions: { width: 900.0, height: 620.0 } },
    },
  });
const model = newState();
const app = azul.App.create(model, azul.AppConfig.create());
app.run(window);
