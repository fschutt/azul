'use strict';
/* The harness of copy_button_test.rs: it runs the real scripts of the site against a small fake page.

   The scripts are the footer script `copy-button.js` and its three callers: the example blocks
   (`example-blocks.js`), the widgets page (`docs-widgets.js`) and the printed commands (a button with
   `data-copy`, handled by the footer script). Every check calls the one shared function from the place
   of a caller, the way a click in the browser does.

   The files come in the environment: AZ_COPY_JS, AZ_BLOCKS_JS, AZ_WIDGETS_JS. A failed check ends
   the process with a message; a run that passes prints `ok <number of checks>`. */
const assert = require('assert');
const fs = require('fs');
const vm = require('vm');

const read = (name) => fs.readFileSync(process.env[name], 'utf8');
let checks = 0;
function check(name, fn) {
  return Promise.resolve().then(fn).then(
    () => { checks += 1; },
    (e) => { console.error('FAILED: ' + name + '\n' + (e && e.stack || e)); process.exit(1); }
  );
}
const tick = () => new Promise((resolve) => setImmediate(resolve));

/* ---- the fake page ---- */

class Timers {
  constructor() { this.now = 0; this.next = 1; this.pending = []; }
  setTimeout(fn, ms) { const id = this.next++; this.pending.push({ id, at: this.now + ms, fn }); return id; }
  clearTimeout(id) { this.pending = this.pending.filter((t) => t.id !== id); }
  advance(ms) {
    this.now += ms;
    const due = this.pending.filter((t) => t.at <= this.now).sort((a, b) => a.at - b.at);
    this.pending = this.pending.filter((t) => t.at > this.now);
    due.forEach((t) => t.fn());
  }
}

/* one compound selector: tag.class[attr], without combinators */
function matches(el, simple) {
  const m = /^([a-z0-9]*)((?:\.[\w-]+)*)((?:\[[\w-]+\])*)$/i.exec(simple);
  assert(m, 'the fake page cannot read the selector ' + simple);
  if (m[1] && el.tagName.toLowerCase() !== m[1].toLowerCase()) return false;
  const classes = el.className.split(/\s+/).filter(Boolean);
  for (const c of m[2].split('.').filter(Boolean)) if (!classes.includes(c)) return false;
  for (const a of (m[3].match(/\[([\w-]+)\]/g) || [])) if (!(a.slice(1, -1) in el.attrs)) return false;
  return true;
}

class El {
  constructor(tag, doc) {
    this.tagName = tag.toUpperCase();
    this.ownerDocument = doc;
    this.children = [];
    this.parentNode = null;
    this.attrs = {};
    this.listeners = {};
    this.style = {};
    this.className = '';
    this.textContent = '';
    this.innerText = '';
    this.hidden = false;
    this.selected = false;
  }
  setAttribute(name, value) { this.attrs[name] = String(value); }
  getAttribute(name) { return name in this.attrs ? this.attrs[name] : null; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(type, fn) { (this.listeners[type] = this.listeners[type] || []).push(fn); }
  appendChild(child) { return this.insertBefore(child, null); }
  insertBefore(child, ref) {
    if (child.parentNode) child.parentNode.removeChild(child);
    const at = ref ? this.children.indexOf(ref) : this.children.length;
    this.children.splice(at < 0 ? this.children.length : at, 0, child);
    child.parentNode = this;
    return child;
  }
  removeChild(child) {
    this.children.splice(this.children.indexOf(child), 1);
    child.parentNode = null;
    return child;
  }
  select() { this.selected = true; }
  descendants() { return this.children.flatMap((c) => [c, ...c.descendants()]); }
  /* `a b` and `a`: the last compound is the element, the others are ancestors in order */
  isMatch(selector) {
    const parts = selector.trim().split(/\s+/);
    if (!matches(this, parts[parts.length - 1])) return false;
    let node = this.parentNode;
    for (let i = parts.length - 2; i >= 0; i--) {
      while (node && !(node.tagName && matches(node, parts[i]))) node = node.parentNode;
      if (!node) return false;
      node = node.parentNode;
    }
    return true;
  }
  querySelectorAll(selector) { return this.descendants().filter((e) => e.isMatch(selector)); }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  closest(selector) {
    for (let e = this; e && e.tagName; e = e.parentNode) if (e.isMatch(selector)) return e;
    return null;
  }
  /* a click on this element: the listeners of it and of every parent, then those of the document */
  click() {
    const event = { type: 'click', target: this };
    for (let e = this; e; e = e.parentNode) (e.listeners.click || []).forEach((fn) => fn(event));
    (this.ownerDocument.listeners.click || []).forEach((fn) => fn(event));
  }
}

function page() {
  const timers = new Timers();
  const written = [];
  const doc = {
    listeners: {},
    execCommands: [],
    body: null,
    addEventListener(type, fn) { (this.listeners[type] = this.listeners[type] || []).push(fn); },
    createElement(tag) { return new El(tag, doc); },
    execCommand(name) {
      const areas = doc.body.children.filter((c) => c.tagName === 'TEXTAREA');
      doc.execCommands.push({ name, text: areas.map((c) => c.value) });
      return true;
    },
    querySelectorAll(selector) { return doc.body.querySelectorAll(selector); },
    querySelector(selector) { return doc.body.querySelector(selector); },
    getElementById() { return null; },
    fire(type) { (doc.listeners[type] || []).forEach((fn) => fn({ type })); }
  };
  doc.body = new El('body', doc);
  const clipboard = {
    mode: 'ok',
    writeText(text) {
      written.push(text);
      return clipboard.mode === 'ok' ? Promise.resolve() : Promise.reject(new Error('denied'));
    }
  };
  const store = {};
  const win = {
    document: doc,
    navigator: { clipboard, platform: 'Linux x86_64' },
    localStorage: { getItem: (k) => (k in store ? store[k] : null), setItem: (k, v) => { store[k] = String(v); }, removeItem: (k) => { delete store[k]; } },
    setTimeout: timers.setTimeout.bind(timers),
    clearTimeout: timers.clearTimeout.bind(timers),
    URLSearchParams
  };
  win.window = win;
  win.addEventListener = () => {};
  win.history = { replaceState() {} };
  win.location = { search: '', pathname: '/x', hash: '' };
  vm.createContext(win);
  return {
    win, doc, timers, written, clipboard,
    run(source, name) { vm.runInContext(source, win, { filename: name }); },
    button(text) { const b = doc.createElement('button'); b.textContent = text; doc.body.appendChild(b); return b; }
  };
}

/* the page as every page of the site has it: the footer script is loaded */
function pageWithFooter() {
  const p = page();
  p.run(read('AZ_COPY_JS'), 'copy-button.js');
  return p;
}

(async () => {
  /* ---- the shared function ---- */
  await check('a copy puts the text on the clipboard and the button says Copied! for 1.5 s', async () => {
    const p = pageWithFooter();
    const b = p.button('Copy');
    p.win.AzulCopy.copy('abc', b);
    assert.deepStrictEqual(p.written, ['abc']);
    assert.strictEqual(b.textContent, 'Copy', 'the label changes when the text is on the clipboard');
    await tick();
    assert.strictEqual(b.textContent, 'Copied!');
    p.timers.advance(1499);
    assert.strictEqual(b.textContent, 'Copied!');
    p.timers.advance(1);
    assert.strictEqual(b.textContent, 'Copy');
  });

  await check('a second click while it says Copied! brings back the first label, not Copied!', async () => {
    const p = pageWithFooter();
    const b = p.button('Copy');
    p.win.AzulCopy.copy('one', b);
    await tick();
    p.timers.advance(1000);
    p.win.AzulCopy.copy('two', b);
    await tick();
    assert.strictEqual(b.textContent, 'Copied!');
    p.timers.advance(1000);
    assert.strictEqual(b.textContent, 'Copied!', 'the moment starts again with the second click');
    p.timers.advance(500);
    assert.strictEqual(b.textContent, 'Copy');
    assert.deepStrictEqual(p.written, ['one', 'two']);
    p.win.AzulCopy.copy('three', b);
    await tick();
    p.timers.advance(1500);
    assert.strictEqual(b.textContent, 'Copy', 'and again after the label has come back');
  });

  await check('a refused write changes no label and throws nothing', async () => {
    const p = pageWithFooter();
    p.clipboard.mode = 'denied';
    const b = p.button('Copy');
    p.win.AzulCopy.copy('abc', b);
    await tick();
    assert.strictEqual(b.textContent, 'Copy');
    assert.strictEqual(p.timers.pending.length, 0);
  });

  await check('without a button the text is copied and nothing else happens', async () => {
    const p = pageWithFooter();
    p.win.AzulCopy.copy('abc', null);
    await tick();
    assert.deepStrictEqual(p.written, ['abc']);
    assert.strictEqual(p.timers.pending.length, 0);
  });

  await check('a page without the async clipboard copies through a hidden textarea', async () => {
    const p = pageWithFooter();
    delete p.win.navigator.clipboard;
    const b = p.button('Copy');
    p.win.AzulCopy.copy('abc', b);
    assert.deepStrictEqual(p.doc.execCommands, [{ name: 'copy', text: ['abc'] }]);
    assert.strictEqual(p.doc.body.children.filter((c) => c.tagName === 'TEXTAREA').length, 0, 'the textarea is gone again');
    assert.strictEqual(b.textContent, 'Copied!');
    p.timers.advance(1500);
    assert.strictEqual(b.textContent, 'Copy');
  });

  /* ---- the footer: the Copy button of a code block, and the buttons that carry data-copy ---- */
  await check('a docs page gets a Copy button around every code block', async () => {
    const p = pageWithFooter();
    const content = p.doc.createElement('div');
    content.className = 'docs-content';
    p.doc.body.appendChild(content);
    const withCode = p.doc.createElement('pre');
    const code = p.doc.createElement('code');
    code.innerText = 'let a = 1;';
    withCode.appendChild(code);
    const plain = p.doc.createElement('pre');
    plain.innerText = 'plain text';
    content.appendChild(withCode);
    content.appendChild(plain);
    const outside = p.doc.createElement('pre');
    p.doc.body.appendChild(outside);
    p.doc.fire('DOMContentLoaded');
    const wraps = content.querySelectorAll('div.docs-pre');
    assert.strictEqual(wraps.length, 2);
    assert.strictEqual(outside.parentNode, p.doc.body, 'a block outside .docs-content stays as it is');
    wraps.forEach((w) => {
      assert.strictEqual(w.children.length, 2);
      assert.strictEqual(w.children[0].tagName, 'PRE');
      const btn = w.children[1];
      assert.strictEqual(btn.tagName, 'BUTTON');
      assert.strictEqual(btn.className, 'docs-copy-btn');
      assert.strictEqual(btn.type, 'button');
      assert.strictEqual(btn.textContent, 'Copy');
    });
    const [first, second] = wraps.map((w) => w.children[1]);
    first.click();
    await tick();
    assert.deepStrictEqual(p.written, ['let a = 1;'], 'the text of the code element');
    assert.strictEqual(first.textContent, 'Copied!');
    second.click();
    await tick();
    assert.deepStrictEqual(p.written, ['let a = 1;', 'plain text'], 'the text of the block when it has no code element');
    p.timers.advance(1500);
    assert.strictEqual(first.textContent, 'Copy');
    assert.strictEqual(second.textContent, 'Copy');
  });

  await check('a button with data-copy copies its text, wherever in it the click lands', async () => {
    const p = pageWithFooter();
    const b = p.button('Copy');
    b.setAttribute('data-copy', 'azci run -- cargo test');
    const inner = p.doc.createElement('span');
    b.appendChild(inner);
    const other = p.button('Copy');
    inner.click();
    await tick();
    assert.deepStrictEqual(p.written, ['azci run -- cargo test']);
    assert.strictEqual(b.textContent, 'Copied!');
    other.click();
    await tick();
    assert.deepStrictEqual(p.written, ['azci run -- cargo test'], 'a button without data-copy copies nothing');
    assert.strictEqual(other.textContent, 'Copy');
    p.timers.advance(1500);
    assert.strictEqual(b.textContent, 'Copy');
  });

  /* ---- the example blocks: the inline onclick of a button calls copyText or copyExampleCode ---- */
  function blocksPage(extra) {
    const p = pageWithFooter();
    const prefix =
      'var examples = ' + JSON.stringify({ a: { code_rust: 'fn main() {}', code_cpp23: 'int main() {}' } }) + ';\n' +
      'var installationConfig = ' + JSON.stringify({ languages: { rust: { install: [] }, cpp17: { dialectOf: 'cpp', install: [] } }, dialects: {} }) + ';\n';
    if (extra) extra(p);
    p.run(prefix + read('AZ_BLOCKS_JS'), 'example-blocks.js');
    /* the inline onclick: `event` is the click being handled */
    p.onclick = (button, call) => {
      p.win.event = { target: button };
      try { call(); } finally { p.win.event = undefined; }
    };
    return p;
  }

  await check('example blocks: the Copy button of a command copies it and says Copied!', async () => {
    const p = blocksPage();
    const b = p.button('Copy');
    p.onclick(b, () => p.win.copyText("echo 'hi'"));
    await tick();
    assert.deepStrictEqual(p.written, ["echo 'hi'"]);
    assert.strictEqual(b.textContent, 'Copied!');
    p.timers.advance(1500);
    assert.strictEqual(b.textContent, 'Copy');
  });

  await check('example blocks: the Copy button of an example copies the program of the language', async () => {
    const p = blocksPage();
    const b = p.button('Copy');
    p.onclick(b, () => p.win.copyExampleCode('a'));
    await tick();
    assert.deepStrictEqual(p.written, ['fn main() {}']);
    assert.strictEqual(b.textContent, 'Copied!');
  });

  await check('example blocks: a dialect without a program of its own copies the one of C++23', async () => {
    const p = blocksPage((q) => {
      q.win.AzulLangPicker = { getLang: () => 'cpp17', getCppVersion: () => 'cpp17', onChange() {} };
    });
    const b = p.button('Copy');
    p.onclick(b, () => p.win.copyExampleCode('a'));
    await tick();
    assert.deepStrictEqual(p.written, ['int main() {}']);
  });

  await check('example blocks: an example that does not exist, or has no program, copies nothing', async () => {
    const p = blocksPage();
    const b = p.button('Copy');
    p.onclick(b, () => p.win.copyExampleCode('nope'));
    p.win.examples.empty = { code_python: 'print()' };
    p.onclick(b, () => p.win.copyExampleCode('empty'));
    await tick();
    assert.deepStrictEqual(p.written, []);
    assert.strictEqual(b.textContent, 'Copy');
  });

  await check('example blocks: a click that is not on a button copies the text and flashes nothing', async () => {
    const p = blocksPage();
    const span = p.doc.createElement('span');
    span.textContent = 'x';
    p.onclick(span, () => p.win.copyText('abc'));
    p.win.copyText('def');
    await tick();
    assert.deepStrictEqual(p.written, ['abc', 'def']);
    assert.strictEqual(span.textContent, 'x');
    assert.strictEqual(p.timers.pending.length, 0);
  });

  /* ---- the widgets page: the Copy button of a card ---- */
  await check('widgets page: the Copy button of a card copies the code that the card shows', async () => {
    const p = pageWithFooter();
    const root = p.doc.createElement('div');
    root.setAttribute('data-snippets', '/ui/widgets/snippets');
    root.setAttribute('data-style', 'flora');
    const card = p.doc.createElement('article');
    card.className = 'wg-card';
    card.setAttribute('data-class', 'Button');
    const box = p.doc.createElement('div');
    box.className = 'wg-code';
    card.appendChild(box);
    root.appendChild(card);
    p.doc.getElementById = (id) => {
      if (id === 'wg') return root;
      if (id === 'wg-langs') return { textContent: JSON.stringify([{ id: 'rust', name: 'Rust', highlight: 'rust', dom: true }]) };
      return null;
    };
    p.win.fetch = (url) => {
      assert.strictEqual(url, '/ui/widgets/snippets/Button.json');
      return Promise.resolve({ ok: true, json: () => Promise.resolve({ rust: 'Button::new("Ok")' }) });
    };
    p.run(read('AZ_WIDGETS_JS'), 'docs-widgets.js');
    await tick();
    await tick();
    const button = card.querySelector('button.wg-copy');
    assert(button, 'the card has its Copy button');
    assert.strictEqual(button.textContent, 'Copy');
    assert.strictEqual(card.querySelector('code').textContent, 'Button::new("Ok")');
    button.click();
    await tick();
    assert.deepStrictEqual(p.written, ['Button::new("Ok")']);
    assert.strictEqual(button.textContent, 'Copied!', 'the same words as every other Copy button of the site');
    p.timers.advance(1500);
    assert.strictEqual(button.textContent, 'Copy');
  });

  /* ---- one word, one place ---- */
  await check('no script of the site writes to the clipboard or says Copied! except the footer script', () => {
    const copied = (text) => text.split(/\r?\n/).filter((l) => !/^\s*(\/\/|\/\*|\*)/.test(l)).join('\n');
    assert(copied(read('AZ_COPY_JS')).includes("'Copied!'"));
    for (const name of ['AZ_BLOCKS_JS', 'AZ_WIDGETS_JS']) {
      const code = copied(read(name));
      assert(!code.includes('clipboard') && !/Copied/.test(code) && !code.includes('execCommand'), name + ' copies by itself');
      assert(code.includes('window.AzulCopy.copy('), name + ' does not call the shared function');
    }
  });

  console.log('ok ' + checks);
})();
