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
const BROWSER_STYLE = 'display:flex;flex-direction:row;' +
  'height:150px;margin-bottom:10px;';
const TREE_STYLE = 'width:200px;margin-right:10px;';
const LIST_STYLE = 'flex-grow:1;overflow-y:auto;';

const COLUMNS = ['Name', 'Size', 'Type'];
const ROWS = [
  ['report.pdf', '120 KB', 'PDF'],
  ['photo.png', '2.4 MB', 'Image'],
  ['notes.txt', '4 KB', 'Text'],
  ['archive.zip', '88 MB', 'Archive'],
  ['slides.key', '12 MB', 'Slides'],
  ['budget.numbers', '340 KB', 'Sheet'],
  ['logo.svg', '18 KB', 'Vector'],
  ['readme.md', '2 KB', 'Text'],
];
const TREE_LABELS = [
  'Home',
  'Documents',
  'report.pdf',
  'photo.png',
  'notes.txt',
  'Downloads',
  'azul-0.2.0.tar.gz',
];

const model = {
  activeTab: 0,
  progressValue: 25.0,
  checkboxChecked: false,
  selectedRow: 0,
  expandedNodes: (1 << 0) | (1 << 1),
  selectedNode: 2,
  sortColumn: 0,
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

function onTabClick(data, _info, index) {
  data.activeTab = index;
  return azul.Update.RefreshDom;
}

function onListRowClick(data, _info, _state, rowIndex) {
  data.selectedRow = rowIndex;
  return azul.Update.RefreshDom;
}

function onListColumnClick(data, _info, _state, columnIndex) {
  data.sortColumn = columnIndex;
  return azul.Update.RefreshDom;
}

function onTreeNodeClick(data, _info, nodeIndex) {
  data.selectedNode = nodeIndex;
  data.expandedNodes ^= 1 << nodeIndex;
  return azul.Update.RefreshDom;
}

function onTreeNodeToggle(data, _info, nodeIndex, expand) {
  if (nodeIndex >= 32) {
    return azul.Update.DoNothing;
  }
  if (expand) {
    data.expandedNodes |= 1 << nodeIndex;
  } else {
    data.expandedNodes &= ~(1 << nodeIndex);
  }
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

function big(icon, label) {
  return large(icon, label, Arrow.None);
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

function insertTab() {
  const tables = azul.RibbonGroup.create('Tables')
    .withItem(large('grid_on', 'Table', Arrow.Menu));
  const illustrations = azul.RibbonGroup.create('Illustrations')
    .withItem(big('image', 'Pictures'))
    .withItem(big('insert_chart', 'Chart'))
    .withItem(large('category', 'Shapes', Arrow.Menu));
  return azul.RibbonTab.create('INSERT')
    .withGroup(tables)
    .withGroup(illustrations);
}

function viewTab() {
  const views = azul.RibbonGroup.create('Views')
    .withItem(big('article', 'Read Mode'))
    .withItem(big('description', 'Print Layout'))
    .withItem(big('public', 'Web Layout'));
  const zoom = azul.RibbonGroup.create('Zoom')
    .withItem(big('zoom_in', 'Zoom'))
    .withItem(big('fit_screen', 'One Page'));
  return azul.RibbonTab.create('VIEW')
    .withGroup(views)
    .withGroup(zoom);
}

function ribbon(data) {
  const tabs = azul.RibbonTabVec.fromList([
    homeTab(),
    insertTab(),
    viewTab(),
  ]);
  return azul.Ribbon.create(tabs)
    .withAppButton(azul.RibbonAppButton.create('FILE'))
    .withActiveTab(data.activeTab)
    .withOnTabClick(data, onTabClick)
    .dom();
}

function compareText(a, b) {
  if (a === b) {
    return 0;
  }
  return a < b ? -1 : 1;
}

function sortedOrder(column) {
  return Array.from(ROWS.keys()).sort((a, b) =>
    compareText(ROWS[a][column], ROWS[b][column]),
  );
}

function fileRow(index) {
  const cells = ROWS[index].map((text) =>
    azul.Dom.createSpanWithText(text),
  );
  return azul.ListViewRow.create(
    azul.DomVec.fromList(cells),
    null,
  );
}

function fileList(data, sortColumn) {
  const rows = sortedOrder(sortColumn).map(fileRow);
  return azul.ListView.create(azul.StringVec.fromList(COLUMNS))
    .withRows(azul.ListViewRowVec.fromList(rows))
    .withSortedBy(sortColumn)
    .withOnRowClick(data, onListRowClick)
    .withOnColumnClick(data, onListColumnClick)
    .dom()
    .withCss(LIST_STYLE);
}

function isOpen(mask, index) {
  return (mask & (1 << index)) !== 0;
}

function treeNode(index, expanded, selected) {
  return azul.TreeViewNode.create(TREE_LABELS[index])
    .withExpanded(isOpen(expanded, index))
    .withSelected(index === selected);
}

function fileTree(data, expanded, selected) {
  const node = (index) => treeNode(index, expanded, selected);
  const documents = node(1)
    .withChild(node(2))
    .withChild(node(3))
    .withChild(node(4));
  const downloads = node(5).withChild(node(6));
  const root = node(0)
    .withChild(documents)
    .withChild(downloads);
  return azul.TreeView.create(root)
    .withOnNodeClick(data, onTreeNodeClick)
    .withOnNodeToggle(data, onTreeNodeToggle)
    .dom()
    .withCss(TREE_STYLE);
}

function browser(data) {
  const tree = fileTree(
    data,
    data.expandedNodes,
    data.selectedNode,
  );
  return azul.Dom.createDiv()
    .withCss(BROWSER_STYLE)
    .addChild(tree)
    .addChild(fileList(data, data.sortColumn));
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
    .addChild(numberInput)
    .addChild(browser(data));

  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(ribbon(data))
    .addChild(content);
}

const window = azul.WindowCreateOptions.create(layout).with({
  windowState: {
    title: 'Azul Widgets',
    size: { dimensions: { width: 900, height: 620 } },
  },
});
const app = azul.App.create(model, azul.AppConfig.create());
app.run(window);
