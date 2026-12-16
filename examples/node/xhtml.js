'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const DOC_PATH = path.join(
  __dirname,
  '..',
  'assets',
  'spreadsheet.xhtml',
);

const HEADING_STYLE = 'font-size:20px;font-weight:bold;' +
  'color:#a61b1b;margin-bottom:8px;';
const DETAIL_STYLE = 'font-size:13px;color:#5f2120;';
const BODY_STYLE = 'display:flex;flex-direction:column;' +
  'padding:24px;background:#fdf2f2;';

function textBox(css, text) {
  return azul.Dom.createDiv()
    .withCss(css)
    .addChild(azul.Dom.createPWithText(text));
}

function errorDom(message) {
  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(textBox(HEADING_STYLE, 'XHTML load failed'))
    .addChild(textBox(DETAIL_STYLE, message));
}

function layout(_data, _info) {
  try {
    const src = fs.readFileSync(DOC_PATH, 'utf8');
    return azul.Dom.createFromParsedXml(azul.Xml.fromStr(src));
  } catch (err) {
    return errorDom(err.message);
  }
}

const app = azul.App.create(null, azul.AppConfig.create());
const window = azul.WindowCreateOptions.create(layout);
app.run(window);
