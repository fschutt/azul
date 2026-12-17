'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const DATA_PATH = path.join(
  __dirname,
  '..',
  'assets',
  'testdata.json',
);

const BODY_STYLE = 'background: ' +
  'linear-gradient(blue, black); padding: 10px;';
const IMAGE_STYLE = 'flex-grow: 1; border-radius: 50px; ' +
  'box-sizing: border-box; ' +
  'box-shadow: 0px 0px 10px black;';
const BUTTON_STYLE = 'margin-top: 50px; margin-left: 50px;';
const BUTTON_TEXT = 'Button drawn on top of OpenGL!';

const BACKGROUND = '#ffffffef';
const FILL_COLOR = '#cc00cc';
const STROKE_COLOR = '#158DE3';
const STROKE_WIDTH = 4.0;

const ORIGIN_X = 13.804483;
const ORIGIN_Y = 51.05274;
const SCALE = 50000.0;
const OFFSET = 700.0;

function project([x, y]) {
  return azul.SvgPoint.create(
    ((x - ORIGIN_X) * SCALE + OFFSET) * 2.0,
    ((y - ORIGIN_Y) * SCALE + OFFSET) * 2.0,
  );
}

function ringPath(ring) {
  const elements = [];
  let last = null;
  for (const point of ring) {
    const current = project(point);
    if (last !== null) {
      const line = azul.SvgLine.create(last, current);
      elements.push(azul.SvgPathElement.line(line));
    }
    last = current;
  }
  return azul.SvgPath.create(
    azul.SvgPathElementVec.fromList(elements),
  );
}

function multipolygon(dataset) {
  const rings = dataset.coordinates[0];
  return azul.SvgMultiPolygon.create(
    azul.SvgPathVec.fromList(rings.map(ringPath)),
  );
}

function readDatasets() {
  try {
    return JSON.parse(fs.readFileSync(DATA_PATH, 'utf8'));
  } catch (err) {
    console.error(`Error parsing JSON: ${err.message}`);
    return [];
  }
}

function fillStyle() {
  return azul.SvgFillStyle.createDefault();
}

function strokeStyle() {
  return azul.SvgStrokeStyle.createDefault()
    .with({ lineWidth: STROKE_WIDTH });
}

function tessellateFill(multipolygons) {
  const fill = (mp) => mp.tessellateFill(fillStyle());
  return azul.TessellatedSvgNode.fromNodes(
    multipolygons.map(fill),
  );
}

function tessellateStroke(multipolygons) {
  const stroke = (mp) => mp.tessellateStroke(strokeStyle());
  return azul.TessellatedSvgNode.fromNodes(
    multipolygons.map(stroke),
  );
}

function take(data, key) {
  const value = data[key];
  data[key] = null;
  return value;
}

function upload(data, info) {
  const fill = take(data, 'fillVerticesToUpload');
  const stroke = take(data, 'strokeVerticesToUpload');
  const gl = info.getGlContext();
  if (!fill || !stroke || !gl) {
    return false;
  }
  data.fillVertexBuffer =
    azul.TessellatedGPUSvgNode.create(fill, gl.clone());
  data.strokeVertexBuffer =
    azul.TessellatedGPUSvgNode.create(stroke, gl);
  return true;
}

function animate(data, _info) {
  data.rotationDeg += 1.0;
  return azul.TimerCallbackReturn.continueAndRefreshDom();
}

function startTimer(data, info) {
  const timer = azul.Timer.create(
    data,
    animate,
    info.getSystemTimeFn(),
  );
  info.addTimer(azul.TimerId.unique(), timer);
}

function startupWindow(data, info) {
  if (upload(data, info)) {
    startTimer(data, info);
  }
  return azul.Update.DoNothing;
}

function translation() {
  const half = azul.PixelValue.percent(50.0);
  return azul.StyleTransform.translate(
    azul.StyleTransformTranslate2D.create(half, half),
  );
}

function rotation(data) {
  return azul.StyleTransform.rotate(
    azul.AngleValue.deg(data.rotationDeg),
  );
}

function draw(texture, buffer, size, color, transforms) {
  texture.drawTesselatedSvgGpuNode(
    buffer.clone(),
    size,
    azul.ColorU.fromStr(color),
    azul.StyleTransformVec.fromList(transforms),
  );
}

function renderTexture(data, info, size) {
  const gl = info.getGlContext();
  const fill = data.fillVertexBuffer;
  const stroke = data.strokeVertexBuffer;
  if (!gl || !fill || !stroke) {
    return null;
  }
  const texture = azul.Texture.allocateRgba8(
    gl.clone(),
    size,
    azul.ColorU.fromStr(BACKGROUND),
  );
  texture.clear();
  draw(texture, fill, size, FILL_COLOR,
    [translation(), rotation(data)]);
  draw(texture, stroke, size, STROKE_COLOR,
    [rotation(data)]);
  texture.applyFxaa();
  return azul.ImageRef.glTexture(texture);
}

function nullImage(size) {
  return azul.ImageRef.nullImage(
    size.width,
    size.height,
    azul.RawImageFormat.R8,
    [],
  );
}

function renderImage(data, info) {
  const size = info.getBounds().getPhysicalSize();
  return renderTexture(data, info, size) || nullImage(size);
}

function layout(data, _info) {
  const callback = azul.RenderImageCallback.create(renderImage);
  const button = azul.Button.create(BUTTON_TEXT)
    .dom()
    .withCss(BUTTON_STYLE);
  const image = azul.Dom.createImage(
    azul.ImageRef.callback(callback.toCore(), data),
  )
    .withCss(IMAGE_STYLE)
    .addChild(button);
  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(image);
}

const multipolygons = readDatasets().map(multipolygon);
console.log(`parsed ${multipolygons.length} multipolygons!`);

const state = {
  rotationDeg: 0.0,
  fillVerticesToUpload: tessellateFill(multipolygons),
  strokeVerticesToUpload: tessellateStroke(multipolygons),
  fillVertexBuffer: null,
  strokeVertexBuffer: null,
};

const window = azul.WindowCreateOptions.create(layout).with({
  windowState: {
    flags: { frame: azul.WindowFrame.Maximized },
  },
  createCallback: azul.OptionCallback.some(
    azul.Callback.create(startupWindow),
  ),
});
const app = azul.App.create(state, azul.AppConfig.create());
app.run(window);
