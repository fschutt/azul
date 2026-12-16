'use strict';

const fs = require('fs');
const path = require('path');

const local = path.join(__dirname, 'azul.js');
const azul = fs.existsSync(local)
  ? require('./azul.js')
  : require('azul');

const hover = azul.HoverEventFilter;

const TOTAL_ROWS = 1000000;
const ROW_HEIGHT = 22;
const VISIBLE_ROWS = 60;
const PAGE = 25;

const COL_LABELS = [
  'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L',
];
const COL_TITLES = [
  'Order', 'Product', 'Region', 'Qty', 'Unit', 'Net',
  'Tax', 'Total', 'Q1', 'Q2', 'Q3', 'Q4',
];
const PRODUCTS = [
  'Widget', 'Gasket', 'Flange', 'Bearing',
  'Bracket', 'Spindle', 'Coupler', 'Sleeve',
];
const REGIONS = ['North', 'South', 'East', 'West', 'Central'];

const COL_WIDTH = 92;
const ROW_HEAD_WIDTH = 52;

const SCROLL = azul.EventFilter.hover(hover.Scroll);
const CLICK = azul.EventFilter.hover(hover.MouseUp);

const BODY_STYLE = 'display:flex;flex-direction:column;' +
  'height:100%;margin:0;padding:0;font-family:sans-serif;' +
  'background:#ffffff;';
const TITLE_STYLE = 'padding:8px 12px;background:#217346;' +
  'color:white;font-size:13px;font-weight:bold;';
const HEADER_STYLE = 'display:flex;flex-direction:row;' +
  'background:#dfe3ea;border-bottom:1px solid #9aa2ae;';
const VIEWPORT_STYLE = 'flex-grow:1;overflow-y:auto;' +
  'overflow-x:hidden;background:#ffffff;';
const STATUS_STYLE = 'display:flex;flex-direction:row;' +
  'align-items:center;padding:4px 12px;background:#f1f3f6;' +
  'border-top:1px solid #c9ced6;color:#55606e;' +
  'font-size:11px;';
const PAGER_STYLE = 'padding:2px 10px;margin-right:6px;' +
  'background:#ffffff;color:#33404f;' +
  'border:1px solid #b6bcc6;font-size:11px;cursor:pointer;';

const state = { totalRows: TOTAL_ROWS, firstRow: 0 };

function cornerStyle(width) {
  return `width:${width}px;min-width:${width}px;height:24px;` +
    'line-height:24px;border-right:1px solid #9aa2ae;' +
    'background:#d3d8e0;';
}

function headStyle(width) {
  return `width:${width}px;min-width:${width}px;height:24px;` +
    'line-height:24px;padding-left:6px;font-size:11px;' +
    'font-weight:bold;color:#33404f;overflow:hidden;' +
    'border-right:1px solid #9aa2ae;';
}

function rowStyle(height, background) {
  return `display:flex;flex-direction:row;height:${height}px;` +
    `background:${background};`;
}

function rowHeadStyle(width, height) {
  return `width:${width}px;min-width:${width}px;` +
    `height:${height}px;line-height:${height}px;` +
    'text-align:center;font-size:11px;' +
    'color:#444444;background:#eceff4;' +
    'border-right:1px solid #b6bcc6;' +
    'border-bottom:1px solid #d7dbe2;';
}

function cellStyle(width, height, align) {
  return `width:${width}px;min-width:${width}px;` +
    `height:${height}px;line-height:${height}px;` +
    'padding-left:6px;padding-right:6px;' +
    `font-size:12px;color:#1f2933;text-align:${align};` +
    'overflow:hidden;border-right:1px solid #d7dbe2;' +
    'border-bottom:1px solid #d7dbe2;';
}

function hash2(row, col) {
  let h = (Math.imul(row, 2654435761) ^ (col * 40503)) >>> 0;
  h = (h ^ (h >>> 13)) >>> 0;
  h = Math.imul(h, 1274126177) >>> 0;
  return (h ^ (h >>> 16)) >>> 0;
}

function cellText(row, col) {
  const h = hash2(row, col);
  if (col === 0) {
    return `SO-${String(100000 + row).padStart(6, '0')}`;
  }
  if (col === 1) {
    return PRODUCTS[h % PRODUCTS.length];
  }
  if (col === 2) {
    return REGIONS[h % REGIONS.length];
  }
  if (col === 3) {
    return String(h % 90 + 10);
  }
  const cents = String(h % 100).padStart(2, '0');
  return `${h % 900 + 10}.${cents}`;
}

function cell(text, css) {
  return azul.Dom.createDiv()
    .withCss(css)
    .addChild(azul.Dom.createPWithText(text));
}

function cornerCell() {
  return cell('', cornerStyle(ROW_HEAD_WIDTH));
}

function titleCell(label, title) {
  return cell(`${label}   ${title}`, headStyle(COL_WIDTH));
}

function columnHeader() {
  const header = azul.Dom.createDiv()
    .withCss(HEADER_STYLE)
    .addChild(cornerCell());
  COL_LABELS.forEach((label, i) => {
    header.addChild(titleCell(label, COL_TITLES[i]));
  });
  return header;
}

function numberCell(rowIdx) {
  const css = rowHeadStyle(ROW_HEAD_WIDTH, ROW_HEIGHT);
  return cell(String(rowIdx + 1), css);
}

function dataCell(rowIdx, col) {
  const align = col >= 3 ? 'right' : 'left';
  const css = cellStyle(COL_WIDTH, ROW_HEIGHT, align);
  return cell(cellText(rowIdx, col), css);
}

function sheetRow(rowIdx) {
  const band = rowIdx % 2 === 0 ? '#ffffff' : '#f6f8fb';
  const row = azul.Dom.createDiv()
    .withCss(rowStyle(ROW_HEIGHT, band))
    .addChild(numberCell(rowIdx));
  for (let col = 0; col < COL_LABELS.length; col += 1) {
    row.addChild(dataCell(rowIdx, col));
  }
  return row;
}

function sheetRows(data) {
  const grid = azul.Dom.createDiv();
  const first = data.firstRow;
  const last = Math.min(first + VISIBLE_ROWS, data.totalRows);
  for (let rowIdx = first; rowIdx < last; rowIdx += 1) {
    grid.addChild(sheetRow(rowIdx));
  }
  return grid;
}

function scrollBy(data, rows) {
  const lowest = data.totalRows - VISIBLE_ROWS;
  const target = Math.min(lowest, data.firstRow + rows);
  const first = Math.max(0, target);
  if (first === data.firstRow) {
    return azul.Update.DoNothing;
  }
  data.firstRow = first;
  return azul.Update.RefreshDom;
}

function onScroll(data, info) {
  const delta = info.getScrollDelta(
    azul.DomId.createDefault(),
    azul.NodeId.create(0),
  );
  if (delta === null) {
    return azul.Update.DoNothing;
  }
  return scrollBy(data, delta.y > 0 ? -PAGE : PAGE);
}

function onPageDown(data, _info) {
  return scrollBy(data, PAGE);
}

function onPageUp(data, _info) {
  return scrollBy(data, -PAGE);
}

function pagerButton(text, data, callback) {
  return cell(text, PAGER_STYLE)
    .withCallback(CLICK, data, callback);
}

function layout(data, _info) {
  const total = data.totalRows;
  const columns = COL_LABELS.length;
  const title = cell(
    `Sheet1  -  ${total} rows x ${columns} columns`,
    TITLE_STYLE,
  );

  const viewport = azul.Dom.createDiv()
    .withCss(VIEWPORT_STYLE)
    .withCallback(SCROLL, data, onScroll)
    .addChild(sheetRows(data));

  const firstShown = data.firstRow + 1;
  const lastShown = data.firstRow + VISIBLE_ROWS;
  const range = `rows ${firstShown} - ${lastShown} of ${total}`;
  const status = azul.Dom.createDiv()
    .withCss(STATUS_STYLE)
    .addChild(pagerButton('Prev', data, onPageUp))
    .addChild(pagerButton('Next', data, onPageDown))
    .addChild(azul.Dom.createPWithText(range));

  return azul.Dom.createBody()
    .withCss(BODY_STYLE)
    .addChild(title)
    .addChild(columnHeader())
    .addChild(viewport)
    .addChild(status);
}

const window = azul.WindowCreateOptions.create(layout);
const app = azul.App.create(state, azul.AppConfig.create());
app.run(window);
