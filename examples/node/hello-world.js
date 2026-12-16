'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const model = { counter: 5 };

function onClick(data, _info) {
  data.counter += 1;
  return azul.Update.RefreshDom;
}

function layout(data, _info) {
  const label = azul.Dom.createPWithText(String(data.counter))
    .withCss('font-size: 32px; margin: 0;');

  const button = azul.Button.create('Increase counter')
    .withOnClick(data, onClick)
    .dom()
    .withCss('flex-grow: 1;');

  return azul.Dom.createBody()
    .addChild(label)
    .addChild(button);
}

const window = azul.WindowCreateOptions.create(layout);
const app = azul.App.create(model, azul.AppConfig.create());
app.run(window);
