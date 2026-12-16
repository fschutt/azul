'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const Arrow = azul.RibbonArrow;

const GAP = 'margin-bottom:10px;';
const BODY_STYLE = 'display:flex;flex-direction:column;' +
  'height:100%;margin:0;padding:0;font-family:sans-serif;';
const CONTENT_STYLE = 'flex-grow:1;overflow:auto;' +
  'padding:20px;background:white;';

const model = {
  activeTab: 0,
  progressValue: 25.0,
  checkboxChecked: false,
};

function onButtonClick(data, _info) {
  data.progressValue += 10.0;
  if (data.progressValue > 100.0) {
    data.progressValue = 0.0;
  }
  return azul.Update.RefreshDom;
}

function onCheckboxToggle(data, _info, state) {
  data.checkboxChecked = state.checked;
  return azul.Update.RefreshDom;
}

function small(icon, label = '') {
  return azul.RibbonItem.smallButton(
    azul.RibbonButton.create(icon, label),
  );
}

function menu(icon, label = '') {
  return azul.RibbonItem.smallButton(
    azul.RibbonButton.create(icon, label)
      .withArrow(Arrow.Menu),
  );
}

function large(icon, label, arrow) {
  return azul.RibbonItem.largeButton(
    azul.RibbonButton.create(icon, label).withArrow(arrow),
  );
}

function stack(items, container) {
  for (const item of items) {
    container.addItem(item);
  }
  return container;
}

function column(items) {
  return azul.RibbonItem.column(
    stack(items, azul.RibbonColumn.create()),
  );
}

function row(items) {
  return azul.RibbonItem.row(
    stack(items, azul.RibbonRow.create()),
  );
}

function clipboardGroup() {
  const paste = large('content_paste', 'Paste', Arrow.Split);
  const edits = column([
    small('content_cut', 'Cut'),
    small('content_copy', 'Copy'),
    small('format_paint', 'Format Painter'),
  ]);
  return azul.RibbonGroup.create('Clipboard')
    .withItem(paste)
    .withItem(edits);
}

function fontGroup() {
  const top = row([
    small('text_increase'),
    small('text_decrease'),
    menu('text_fields'),
    small('format_clear'),
  ]);
  const bottom = row([
    small('format_bold'),
    small('format_italic'),
    small('format_underlined'),
    small('strikethrough_s'),
    azul.RibbonItem.separator(),
    menu('format_color_text'),
  ]);
  return azul.RibbonGroup.create('Font')
    .withItem(column([top, bottom]));
}

function paragraphGroup() {
  const top = row([
    menu('format_list_bulleted'),
    menu('format_list_numbered'),
    azul.RibbonItem.separator(),
    small('format_indent_decrease'),
    small('format_indent_increase'),
  ]);
  const bottom = row([
    small('format_align_left'),
    small('format_align_center'),
    small('format_align_right'),
    azul.RibbonItem.separator(),
    menu('format_line_spacing'),
  ]);
  return azul.RibbonGroup.create('Paragraph')
    .withItem(column([top, bottom]));
}

function editingGroup() {
  return azul.RibbonGroup.create('Editing')
    .withItem(column([
      menu('search', 'Find'),
      small('find_replace', 'Replace'),
      menu('highlight_alt', 'Select'),
    ]));
}

function homeTab() {
  return azul.RibbonTab.create('HOME')
    .withGroup(clipboardGroup())
    .withGroup(fontGroup())
    .withGroup(paragraphGroup())
    .withGroup(editingGroup());
}

function ribbon(data) {
  const tabs = azul.RibbonTabVec.fromList([homeTab()]);
  return azul.Ribbon.create(tabs)
    .withAppButton(azul.RibbonAppButton.create('FILE'))
    .withActiveTab(data.activeTab)
    .dom();
}

function layout(data, _info) {
  const theme = data.checkboxChecked
    ? azul.UiTheme.Flora
    : azul.UiTheme.Flat;

  const button = azul.Button.create('Click me!')
    .withTheme(theme)
    .withOnClick(data, onButtonClick)
    .dom()
    .withCss(GAP);

  const checkbox = azul.CheckBox.create(data.checkboxChecked)
    .withTheme(theme)
    .withOnToggle(data, onCheckboxToggle)
    .dom()
    .withCss(GAP);

  const progress = azul.ProgressBar.create(data.progressValue)
    .withTheme(theme)
    .dom()
    .withCss(GAP);

  const textInput = azul.TextInput.create()
    .withPlaceholder('Enter text here...')
    .withTheme(theme)
    .dom()
    .withCss(GAP);

  const color = azul.ColorU.create(100, 150, 200, 255);
  const colorInput = azul.ColorInput.create(color)
    .dom()
    .withCss(GAP);

  const numberInput = azul.NumberInput.create(42.0)
    .dom()
    .withCss(GAP);

  const content = azul.Dom.createDiv()
    .withCss(CONTENT_STYLE)
    .addChild(button)
    .addChild(checkbox)
    .addChild(progress)
    .addChild(textInput)
    .addChild(colorInput)
    .addChild(numberInput);

  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(ribbon(data))
    .addChild(content);
}

const window = azul.WindowCreateOptions.create(layout);
const app = azul.App.create(model, azul.AppConfig.create());
app.run(window);
