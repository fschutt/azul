'use strict';
/* The tests of templates/i18n.js, run by node against a small fake page.
 * Environment: AZ_I18N_JS (the script), AZ_I18N_CASES (doc/l10n/tests/cases.json), AZ_I18N_BOOT (the boot snippet of the
 * head, with __CODES__). It prints `ok <number of checks>`. */
const fs = require('fs');

let checks = 0;
function fail(message) {
  console.error('FAIL: ' + message);
  process.exit(1);
}
function check(condition, message) {
  checks++;
  if (!condition) fail(message);
}
function same(got, want, message) {
  checks++;
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    fail(message + '\n  got  ' + JSON.stringify(got) + '\n  want ' + JSON.stringify(want));
  }
}

// ---- a fake page ----
class Text {
  constructor(value) {
    this.nodeType = 3;
    this.nodeValue = value;
    this.parentNode = null;
  }
  cloneNode() {
    return new Text(this.nodeValue);
  }
}
class Fragment {
  constructor() {
    this.nodeType = 11;
    this.childNodes = [];
  }
  appendChild(child) {
    if (child.parentNode) child.parentNode.removeChild(child);
    child.parentNode = this;
    this.childNodes.push(child);
    return child;
  }
  removeChild(child) {
    const i = this.childNodes.indexOf(child);
    if (i >= 0) this.childNodes.splice(i, 1);
    child.parentNode = null;
    return child;
  }
}
class El {
  constructor(tag) {
    this.nodeType = 1;
    this.tagName = tag;
    this.attrs = new Map();
    this.childNodes = [];
    this.parentNode = null;
    this.listeners = {};
  }
  get firstChild() {
    return this.childNodes[0] || null;
  }
  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null;
  }
  setAttribute(name, value) {
    this.attrs.set(name, String(value));
  }
  removeAttribute(name) {
    this.attrs.delete(name);
  }
  hasAttribute(name) {
    return this.attrs.has(name);
  }
  appendChild(child) {
    if (child.nodeType === 11) {
      for (const kid of child.childNodes.slice()) this.appendChild(kid);
      return child;
    }
    if (child.parentNode) child.parentNode.removeChild(child);
    child.parentNode = this;
    this.childNodes.push(child);
    return child;
  }
  removeChild(child) {
    const i = this.childNodes.indexOf(child);
    if (i >= 0) this.childNodes.splice(i, 1);
    child.parentNode = null;
    return child;
  }
  insertBefore(child, reference) {
    if (child.parentNode) child.parentNode.removeChild(child);
    const i = this.childNodes.indexOf(reference);
    child.parentNode = this;
    this.childNodes.splice(i < 0 ? this.childNodes.length : i, 0, child);
    return child;
  }
  cloneNode(deep) {
    const copy = new El(this.tagName);
    for (const [k, v] of this.attrs) copy.attrs.set(k, v);
    if (deep) for (const kid of this.childNodes) copy.appendChild(kid.cloneNode(true));
    return copy;
  }
  addEventListener(type, fn) {
    (this.listeners[type] = this.listeners[type] || []).push(fn);
  }
  click() {
    for (const fn of this.listeners.click || []) fn();
  }
  matches(selector) {
    return selector.split(',').some((one) => {
      one = one.trim();
      if (one.startsWith('[')) return this.attrs.has(one.slice(1, -1));
      if (one.startsWith('.')) return (this.getAttribute('class') || '').split(/\s+/).includes(one.slice(1));
      return this.tagName === one;
    });
  }
  querySelectorAll(selector) {
    const out = [];
    const walk = (node) => {
      for (const kid of node.childNodes) {
        if (kid.nodeType === 1) {
          if (kid.matches(selector)) out.push(kid);
          walk(kid);
        }
      }
    };
    walk(this);
    return out;
  }
}
function html(el) {
  const attrs = [...el.attrs]
    .filter(([k]) => k !== 'dir')
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([k, v]) => ` ${k}="${v}"`)
    .join('');
  const kids = el.childNodes.map((k) => (k.nodeType === 3 ? k.nodeValue : html(k))).join('');
  return `<${el.tagName}${attrs}>${kids}</${el.tagName}>`;
}
function h(tag, attrs, ...kids) {
  const el = new El(tag);
  for (const [k, v] of Object.entries(attrs || {})) el.setAttribute(k, v);
  for (const kid of kids) el.appendChild(typeof kid === 'string' ? new Text(kid) : kid);
  return el;
}
function fakeDocument(root) {
  const events = [];
  const doc = {
    documentElement: root,
    events,
    createElement: (tag) => new El(tag),
    createTextNode: (value) => new Text(value),
    createDocumentFragment: () => new Fragment(),
    querySelectorAll: (selector) => root.querySelectorAll(selector),
    dispatchEvent: (event) => events.push(event.type + ':' + event.detail.lang),
  };
  return doc;
}

const api = require(process.env.AZ_I18N_JS);

// ---- the language choice, and the boot snippet that must choose the same ----
const released = ['de', 'fr', 'pt-BR'];
const picks = [
  [[], '', null, ['de'], 'en'],
  [released, '', null, ['en-US'], 'en'],
  [released, '', null, ['de-AT', 'en'], 'de'],
  [released, '', null, ['fr-CA'], 'fr'],
  [released, '', null, ['pt'], 'pt-BR'],
  [released, '', null, ['pt-PT', 'en'], 'pt-BR'],
  [released, '', null, ['ja', 'de'], 'de'],
  [released, '', null, ['en', 'de'], 'en'],
  [released, '', null, [], 'en'],
  [released, '?lang=fr', 'de', ['en'], 'fr'],
  [released, '?lang=xx', null, ['de'], 'en'],
  [released, '?x=1&lang=pt', null, ['de'], 'pt-BR'],
  [released, '', 'de', ['fr'], 'de'],
  [released, '', 'en', ['de'], 'en'],
  [released, '', 'xx', ['de'], 'en'],
];
for (const [codes, search, stored, browser, want] of picks) {
  const got = api.pick(codes, search, stored, browser);
  same(got, want, `pick ${JSON.stringify([codes, search, stored, browser])}`);
  const boot = process.env.AZ_I18N_BOOT.replace('__CODES__', JSON.stringify(codes));
  const marks = [];
  const documentElement = {
    setAttribute: (k) => marks.push('set ' + k),
    removeAttribute: (k) => marks.push('remove ' + k),
  };
  const run = new Function('document', 'location', 'localStorage', 'navigator', 'setTimeout', boot);
  run(
    { documentElement },
    { search },
    { getItem: () => stored },
    { languages: browser },
    (fn) => marks.push('timer')
  );
  const hides = marks.includes('set data-i18n-wait');
  check(hides === (want !== 'en'), `the boot snippet hides the page exactly when pick leaves English: ${JSON.stringify([codes, search, stored, browser])} -> ${marks}`);
}

// ---- messages, shared with the Rust side ----
for (const c of JSON.parse(fs.readFileSync(process.env.AZ_I18N_CASES, 'utf8'))) {
  same(api.toHtml(api.build(c.json, c.vars, c.lang)), c.text, 'case: ' + c.name);
}

// ---- the page ----
function page() {
  const intro = h('p', { class: 'has-dropcap dc-R', 'data-accent': 'green', 'data-i18n-dc': 'intro' }, h('span', { class: 'dropcap' }, 'R'), 'eader text');
  return h(
    'html',
    { lang: 'en', 'data-i18n-areas': 'shell' },
    h('head', {}, h('title', { 'data-i18n': 'title' }, 'Home')),
    h(
      'body',
      {},
      h('a', { href: '#main', class: 'skip', 'data-i18n': 'skip' }, 'Skip to main content'),
      h('p', { 'data-i18n': 'credit' }, h('a', { 'data-n': 'amdg', href: 'https://x.example/', target: '_blank' }, 'A.M.D.G.'), ' - Project 2026'),
      h('button', { 'aria-label': 'Light / dark', title: 'Light / dark', 'data-i18n-attr': 'aria-label:lamp,title:lamp' }, h('svg', {}), ''),
      h('li', { 'data-i18n-t': 'item' }, h('svg', {}), ' Item '),
      intro,
      h('div', { 'data-i18n-en': '' }, 'English only'),
      h('span', { 'data-i18n': 'count', 'data-i18n-args': '{"":{"n":"3"}}' }, '3 things'),
      h('span', { 'data-i18n': 'missing' }, 'Not translated')
    )
  );
}
const de = {
  title: 'Startseite',
  skip: 'Zum Hauptinhalt springen',
  credit: [{ e: 'a', n: 'amdg', c: ['A.M.D.G.'] }, ' - Projekt 2026'],
  lamp: 'Hell / dunkel',
  item: 'Eintrag',
  intro: 'Dies ist der Anfang.',
  count: [{ s: 'n', k: { one: [{ v: 'n' }, ' Sache'], other: [{ v: 'n' }, ' Sachen'] }, d: 'other' }],
};

const root = page();
const doc = fakeDocument(root);
const before = html(root);
api.apply(doc, de, 'de');
const after = html(root);
check(after.includes('<title data-i18n="title">Startseite</title>'), 'a text is replaced');
check(after.includes('>Zum Hauptinhalt springen</a>'), 'a link keeps its address and gets the text');
check(after.includes('<a data-n="amdg" href="https://x.example/" target="_blank">A.M.D.G.</a> - Projekt 2026'), 'a rich text clones the anchor of the English page, with its address');
check(after.includes('aria-label="Hell / dunkel"') && after.includes('title="Hell / dunkel"'), 'attributes are set');
check(after.includes('<li data-i18n-t="item"><svg></svg> Eintrag </li>'), 'only the first text changes, the whitespace stays');
check(after.includes('class="has-dropcap dc-D"') && after.includes('<span class="dropcap">D</span>ies ist der Anfang.'), 'the drop cap follows the new first letter');
check(after.includes('<div data-i18n-en="" lang="en">English only</div>'), 'a text that stays English says so');
check(after.includes('>3 Sachen</span>'), 'a plural is chosen by the number');
check(after.includes('<span data-i18n="missing" lang="en">Not translated</span>'), 'a key that is missing leaves the English and says so');
check(after.includes('<html data-i18n-areas="shell" lang="de">'), 'the page says its language');

// an accented capital has no initial
const accented = { ...de, intro: 'Ärgerlich ist das.' };
api.apply(doc, accented, 'de');
const again = html(root);
check(again.includes('<p data-accent="green" data-i18n-dc="intro">Ärgerlich ist das.</p>') || again.includes('data-i18n-dc="intro">Ärgerlich ist das.</p>'), 'a capital that is no letter A to Z has no initial: ' + again);
check(!again.includes('has-dropcap'), 'and the paragraph loses the class');

// back to English: the page is as it was, byte for byte
api.apply(doc, {}, 'en');
same(html(root), before, 'English restores the page');

// a link to a page that is written in the language leads there, and back in English to the English page
{
  const imprint = h('a', { href: '/legal/imprint', 'data-lang-href': 'de,fr' }, 'Imprint');
  const plain = h('a', { href: '/ui' }, 'UI');
  const links = fakeDocument(h('html', { 'data-i18n-areas': 'shell' }, imprint, plain));
  api.apply(links, {}, 'de');
  api.apply(links, {}, 'fr');
  same(imprint.getAttribute('href'), '/fr/legal/imprint', 'a link follows the language');
  same(plain.getAttribute('href'), '/ui', 'any other link stays');
  api.apply(links, {}, 'it');
  same(imprint.getAttribute('href'), '/legal/imprint', 'a language with no page of its own gets the English page');
  api.apply(links, {}, 'de');
  api.apply(links, {}, 'en');
  same(imprint.getAttribute('href'), '/legal/imprint', 'English has its address back');
}

// a picture with a file in the language is shown in it, every other one in English
{
  const shot = h('img', { src: '/apps/docs/desktop-1.webp', 'data-src-de': '/apps/docs/desktop-1.de.webp' });
  const plain = h('img', { src: '/apps/docs/desktop-2.webp' });
  const pictures = fakeDocument(h('html', { 'data-i18n-areas': 'shell' }, shot, plain));
  api.apply(pictures, {}, 'de');
  same(shot.getAttribute('src'), '/apps/docs/desktop-1.de.webp', 'a picture follows the language');
  same(plain.getAttribute('src'), '/apps/docs/desktop-2.webp', 'a picture with no German file stays');
  api.apply(pictures, {}, 'fr');
  same(shot.getAttribute('src'), '/apps/docs/desktop-1.webp', 'a language with no file of its own shows the English picture');
  api.apply(pictures, {}, 'de');
  api.apply(pictures, {}, 'en');
  same(shot.getAttribute('src'), '/apps/docs/desktop-1.webp', 'English has its picture back');
}

// ---- a whole start: the switcher, the dictionaries, the choice of the reader ----
async function whole() {
  const root2 = page();
  const body = root2.childNodes[1];
  // the footer line: de / [en], as the build writes it
  const linkDe = h('a', { href: '?lang=de', 'data-site-lang': 'de', title: 'Deutsch' }, 'de');
  const linkEn = h('a', { href: '?lang=en', 'data-site-lang': 'en', title: 'English', 'aria-current': 'true' }, '[en]');
  const nav = h('p', { class: 'site-lang', hidden: '' }, linkDe, ' / ', linkEn);
  body.appendChild(nav);
  root2.setAttribute('data-i18n-wait', '');
  const doc2 = fakeDocument(root2);
  doc2.defaultView = null;
  const fetched = [];
  const store = {};
  const win = {
    document: doc2,
    location: { search: '' },
    navigator: { languages: ['de-DE', 'en'] },
    localStorage: { getItem: (k) => (k in store ? store[k] : null), setItem: (k, v) => (store[k] = v) },
    CustomEvent: function (type, init) {
      this.type = type;
      this.detail = init.detail;
    },
    fetch: (url) => {
      fetched.push(url);
      return Promise.resolve({ ok: url === '/i18n/de/shell.json', json: () => Promise.resolve({ _: { lang: 'de' }, ...de }) });
    },
  };
  win.fetch.bind = () => win.fetch;
  doc2.defaultView = win;
  await api.start(win);
  same(fetched, ['/i18n/de/shell.json'], 'the dictionary of the area is fetched once');
  check(html(root2).includes('>Zum Hauptinhalt springen</a>'), 'start shows German for a German browser');
  check(!root2.hasAttribute('data-i18n-wait'), 'the page is shown again');
  check(!nav.hasAttribute('hidden'), 'the switcher is shown');
  same(nav.childNodes.map((b) => (b.nodeType === 3 ? b.nodeValue : b.firstChild.nodeValue)), ['[de]', ' / ', 'en'], 'the brackets are round the language of the page');
  same([linkDe, linkEn].map((b) => b.getAttribute('aria-current')), ['true', null], 'and the current mark is on it');
  same(doc2.events, ['azlin:i18n:de'], 'an event tells the scripts');
  same(api.t('lamp', 'Light'), 'Hell / dunkel', 'a script asks for a key');
  same(api.t('nothing', 'Fallback'), 'Fallback', 'and gets its own words for a key that is missing');
  let followed = true;
  for (const fn of linkDe.listeners.click) fn({ preventDefault: () => (followed = false), ctrlKey: true });
  for (const fn of linkDe.listeners.click) fn({ preventDefault: () => (followed = false), metaKey: true });
  check(followed, 'a click with Ctrl or Cmd held is left to the browser, which opens the address in a new tab');
  for (const fn of linkDe.listeners.click) fn({ preventDefault: () => (followed = false), button: 1 });
  for (const fn of linkDe.listeners.click) fn({ preventDefault: () => (followed = false), shiftKey: true });
  check(followed, 'so is a click of another button or with Shift held');
  let prevented = false;
  for (const fn of linkEn.listeners.click) fn({ preventDefault: () => (prevented = true) });
  await new Promise((resolve) => setImmediate(resolve));
  check(prevented, 'a click on a code does not follow the address');
  same(nav.childNodes.map((b) => (b.nodeType === 3 ? b.nodeValue : b.firstChild.nodeValue)), ['de', ' / ', '[en]'], 'English is in brackets again');
  check(html(root2).includes('>Skip to main content</a>'), 'English is back');
  same(store['azlin-site-lang'], 'en', 'the choice is kept');
  same(api.lang(), 'en', 'the script says the language');
}
// ---- a language whose catalog is empty, or whose file is missing: every text stays English, no slot is empty ----
function allText(el) {
  return el.childNodes.map((k) => (k.nodeType === 3 ? k.nodeValue : allText(k))).join('');
}
async function noTranslation(code, answer) {
  const root3 = page();
  root3.childNodes[1].appendChild(h('p', { class: 'site-lang', hidden: '' }, h('a', { 'data-site-lang': code, title: code }, code)));
  const doc3 = fakeDocument(root3);
  const english = allText(root3);
  const win = {
    document: doc3,
    location: { search: '?lang=' + code },
    navigator: { languages: ['en'] },
    localStorage: { getItem: () => null, setItem: () => {} },
    CustomEvent: function (type, init) {
      this.type = type;
      this.detail = init.detail;
    },
    fetch: () => Promise.resolve(answer),
  };
  win.fetch.bind = () => win.fetch;
  doc3.defaultView = win;
  await api.start(win);
  same(api.lang(), code, 'the language is chosen: ' + code);
  same(allText(root3).replace('[' + code + ']', code), english, 'a language with no words shows the English page: ' + code);
  check(allText(root3).includes('Skip to main content') && allText(root3).includes('Reader text') && allText(root3).includes('Not translated'), 'no slot is empty: ' + code);
  same(root3.querySelectorAll('[data-i18n]').filter((e) => e.getAttribute('lang') !== 'en').length, 0, 'an element with no word of the language says it is English: ' + code);
}
async function emptyCatalog() {
  // the file of the language is there and holds no key
  await noTranslation('fr', { ok: true, json: () => Promise.resolve({ _: { lang: 'fr' } }) });
  // the file of the language is not there at all
  await noTranslation('es', { ok: false, json: () => Promise.reject(new Error('no file')) });
}
whole()
  .then(emptyCatalog)
  .then(
    () => console.log('ok ' + checks),
    (e) => fail(String(e && e.stack || e))
  );
