'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const hover = azul.HoverEventFilter;

const CLICK = azul.EventFilter.hover(hover.MouseUp);

const BODY_STYLE = 'display:flex;flex-direction:column;' +
  'height:100%;padding:20px;background:#16213e;' +
  'font-family:sans-serif;';
const TITLE_STYLE = 'color:white;font-size:22px;' +
  'margin-bottom:16px;';
const STAGE_STYLE = 'flex-grow:1;min-height:280px;' +
  'border-radius:10px;background:#222222;display:flex;' +
  'align-items:center;justify-content:center;' +
  'margin-bottom:16px;';
const QUAD_STYLE = 'width:160px;height:160px;' +
  'background:#39c0ed;border-radius:12px;' +
  'box-shadow:0px 0px 24px rgba(0,0,0,0.6);';
const CONTROLS_STYLE = 'display:flex;flex-direction:row;' +
  'align-items:center;';
const BUTTON_STYLE = 'padding:6px 14px;margin-right:8px;' +
  'background:#2d3f5e;color:white;border:1px solid #4a6a9e;' +
  'font-size:12px;cursor:pointer;';
const READOUT_STYLE = 'color:#9fb0c4;font-size:12px;';

const state = { rotationDeg: 0.0, stepDeg: 15.0 };

function textBox(css, text) {
  return azul.Dom.createDiv()
    .withCss(css)
    .addChild(azul.Dom.createPWithText(text));
}

function button(text, data, callback) {
  return textBox(BUTTON_STYLE, text)
    .withCallback(CLICK, data, callback);
}

function onRotate(data, _info) {
  const turned = data.rotationDeg + data.stepDeg;
  data.rotationDeg = turned % 360.0;
  return azul.Update.RefreshDom;
}

function onFaster(data, _info) {
  data.stepDeg = Math.min(90.0, data.stepDeg + 5.0);
  return azul.Update.RefreshDom;
}

function onSlower(data, _info) {
  data.stepDeg = Math.max(5.0, data.stepDeg - 5.0);
  return azul.Update.RefreshDom;
}

function layout(data, _info) {
  const angle = data.rotationDeg.toFixed(0);
  const step = data.stepDeg.toFixed(0);

  const title = textBox(TITLE_STYLE, 'OpenGL Integration Demo');

  const quad = azul.Dom.createDiv()
    .withCss(QUAD_STYLE + `transform:rotate(${angle}deg);`);

  const stage = azul.Dom.createDiv()
    .withCss(STAGE_STYLE)
    .addChild(quad);

  const readout = textBox(
    READOUT_STYLE,
    `${angle} deg   step ${step} deg`,
  );

  const controls = azul.Dom.createDiv()
    .withCss(CONTROLS_STYLE)
    .addChild(button('Rotate', data, onRotate))
    .addChild(button('Faster', data, onFaster))
    .addChild(button('Slower', data, onSlower))
    .addChild(readout);

  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(title)
    .addChild(stage)
    .addChild(controls);
}

const window = azul.WindowCreateOptions.create(layout);
const app = azul.App.create(state, azul.AppConfig.create());
app.run(window);
