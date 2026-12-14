/* The widgets page: the theme dropdown, the language picker of the sidebar and the code of every
   card. The picker is the shared one of the site, and the language is the global one
   (AzulLangPicker, localStorage "azul-lang").

   A link can pick the language and the theme: widgets/?proglang=rust&theme=flora. A value that the
   page does not offer is ignored. The lists of what the page offers are the page's own: the
   language list of the page (`wg-langs`) and the options of the theme dropdown. Switching either
   one writes it to the query string, so every state of the page is a link.

   A card is a link target too: widgets/#w-<Class>. The Copy link button of a card copies that
   address, built from the page's own location at the click. */
(function () {
  'use strict';

  /* ---- the link: pure functions, no document, no window ---- */
  var Link = (function () {
    /* `value` if it is one of `allowed`, otherwise null */
    function pick(value, allowed) {
      return typeof value === 'string' && allowed.indexOf(value) >= 0 ? value : null;
    }
    /* What a query string asks for. `allowed` is {proglang: [ids], theme: [ids]}. `style` is the
       old name of `theme` and still works. */
    function read(search, allowed) {
      var p = new URLSearchParams(search);
      return {
        proglang: pick(p.get('proglang'), allowed.proglang),
        theme: pick(p.get('theme'), allowed.theme) || pick(p.get('style'), allowed.theme)
      };
    }
    /* The query string with `name` set to `value`; every other parameter stays, and `style` goes
       when the theme is set. */
    function write(search, name, value) {
      var p = new URLSearchParams(search);
      if (name === 'theme') p.delete('style');
      p.set(name, value);
      var text = p.toString();
      return text ? '?' + text : '';
    }
    /* The address of a card: the page without its query and its hash, then the id. The twin of the
       page that old bookmarks use (widgets.html) gives the clean address. */
    function address(origin, pathname, id) {
      return origin + pathname.replace(/index\.html$/, '').replace(/\.html$/, '/') + '#' + id;
    }
    return { pick: pick, read: read, write: write, address: address };
  }());
  if (typeof module === 'object' && module && module.exports) {
    module.exports = Link;
    return;
  }

  var root = document.getElementById('wg');
  if (!root) return;
  var base = root.getAttribute('data-snippets');
  var langs = [];
  try {
    langs = JSON.parse(document.getElementById('wg-langs').textContent);
  } catch (e) {}
  var byId = {};
  langs.forEach(function (l) { byId[l.id] = l; });
  var themeSelect = document.getElementById('wg-theme');
  var allowed = {
    proglang: langs.map(function (l) { return l.id; }),
    theme: themeSelect
      ? Array.prototype.map.call(themeSelect.options, function (o) { return o.value; })
      : []
  };
  var asked = {};
  try { asked = Link.read(window.location.search, allowed); } catch (e) {}
  /* the state of the page goes into the address; nothing is written before the reader switches */
  function remember(name, value) {
    try {
      var url = window.location.pathname + Link.write(window.location.search, name, value) +
        window.location.hash;
      window.history.replaceState(null, '', url);
    } catch (e) {}
  }

  /* ---- the theme: Flora or flat ---- */
  var STYLE_KEY = 'azul-widget-style';
  function setStyle(style, save) {
    root.setAttribute('data-style', style);
    if (themeSelect) themeSelect.value = style;
    if (save) {
      try { localStorage.setItem(STYLE_KEY, style); } catch (e) {}
    }
  }
  var stored = null;
  try { stored = localStorage.getItem(STYLE_KEY); } catch (e) {}
  /* the link, then the last choice of the reader, then the theme the page opens with */
  setStyle(asked.theme || Link.pick(stored, allowed.theme) || root.getAttribute('data-style'), false);
  if (themeSelect) {
    themeSelect.addEventListener('change', function () {
      setStyle(themeSelect.value, true);
      remember('theme', themeSelect.value);
    });
  }

  var cards = Array.prototype.slice.call(root.querySelectorAll('.wg-card'));

  /* ---- the link of a card ---- */
  /* the Copy link button copies the address of its card, through the one copy function of the
     site: copy-button.js, in the footer of the page */
  cards.forEach(function (card) {
    var button = card.querySelector('button.wg-link');
    if (!button) return;
    button.addEventListener('click', function () {
      window.AzulCopy.copy(
        Link.address(window.location.origin, window.location.pathname, card.getAttribute('id')),
        button
      );
    });
  });
  /* A link that names a card: the browser jumps to it, then the cards above it fill in with code
     and the page reflows around it. Until the reader moves the page, every fill-in puts the card
     back at the top. A touch, the wheel, a key or another link ends it, and so does the time. */
  var SETTLE_MS = 4000;
  var wanted = null;
  try {
    var hash = decodeURIComponent(window.location.hash.slice(1));
    wanted = cards.filter(function (c) { return c.getAttribute('id') === hash; })[0] || null;
  } catch (e) {}
  function release() { wanted = null; }
  if (wanted) {
    ['wheel', 'pointerdown', 'keydown', 'hashchange'].forEach(function (type) {
      window.addEventListener(type, release, { once: true, passive: true });
    });
    window.setTimeout(release, SETTLE_MS);
  }
  function keep() {
    if (wanted) wanted.scrollIntoView({ behavior: 'auto', block: 'start' });
  }

  /* ---- the code ---- */
  /* XML and JSON are formats of this page, not languages of the site: the language of the
     site stays as it is while one of them shows. The page lists them as languages with `format`. */
  var FORMAT_KEY = 'azul-widget-format';
  function isFormat(id) { return !!(byId[id] && byId[id].format); }
  var format = null;
  try { format = localStorage.getItem(FORMAT_KEY); } catch (e) {}
  if (!isFormat(format)) format = null;
  function setFormat(id, save) {
    format = id;
    if (save === false) return;
    try {
      if (id) localStorage.setItem(FORMAT_KEY, id);
      else localStorage.removeItem(FORMAT_KEY);
    } catch (e) {}
  }
  /* The picker of the sidebar. Its language buttons are the shared ones (the inline onclick of
     the site picks the language). XML and JSON have no data-lang: they are formats of this page. */
  var picker = document.querySelector('.wg-lang');
  var languageButtons = picker ? picker.querySelectorAll('button[data-lang]') : [];
  var formatButtons = picker ? picker.querySelectorAll('button[data-format]') : [];
  function syncPicker() {
    Array.prototype.forEach.call(formatButtons, function (b) {
      b.classList.toggle('active', b.getAttribute('data-format') === format);
    });
    if (format) {
      Array.prototype.forEach.call(languageButtons, function (b) { b.classList.remove('active'); });
    }
  }
  if (picker) {
    /* capture phase: the format is cleared before the inline onclick of a language runs */
    picker.addEventListener('click', function (ev) {
      var b = ev.target.closest ? ev.target.closest('button') : null;
      if (!b) return;
      var chosenFormat = b.getAttribute('data-format');
      if (chosenFormat) {
        setFormat(chosenFormat);
        syncPicker();
        refresh();
        rememberLanguage();
      } else if (format) {
        setFormat(null);
      }
    }, true);
  }
  function normalize(id) {
    if (!id) return 'rust';
    return id.indexOf('cpp') === 0 ? 'cpp' : id;
  }
  function chosen() {
    if (format) return format;
    var id = 'rust';
    if (window.AzulLangPicker) id = normalize(window.AzulLangPicker.getLang());
    return byId[id] ? id : null;
  }
  /* A link picks the language. A format is a state of this page only; a language goes to the
     picker of the site, which keeps it like a click on its button. */
  if (asked.proglang) {
    if (isFormat(asked.proglang)) {
      setFormat(asked.proglang, false);
    } else {
      setFormat(null, false);
      if (typeof window.selectLanguage === 'function') window.selectLanguage(asked.proglang);
    }
  }
  /* The address follows the language only when it changes: the first notice of the picker, at the
     load of the page, is no switch. */
  var shownLanguage = chosen();
  function rememberLanguage() {
    var now = chosen();
    if (!now || now === shownLanguage) return;
    shownLanguage = now;
    remember('proglang', now);
  }

  var cache = {};
  function load(cls) {
    if (!cache[cls]) {
      cache[cls] = fetch(base + '/' + cls + '.json').then(function (r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
    }
    return cache[cls];
  }

  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text) n.textContent = text;
    return n;
  }

  function build(card) {
    var box = card.querySelector('.wg-code');
    var cls = card.getAttribute('data-class');
    var pane = el('div', 'wg-pane');
    var note = el('p', 'wg-note');
    note.hidden = true;
    var pre = el('pre', 'wg-pre');
    pre.tabIndex = 0;
    var code = el('code');
    pre.appendChild(code);
    var button = el('button', 'wg-copy', 'Copy');
    button.type = 'button';
    button.setAttribute('aria-label', 'Copy the ' + cls + ' code');
    /* the one copy function of the site: copy-button.js, in the footer of the page */
    button.addEventListener('click', function () { window.AzulCopy.copy(code.textContent, button); });
    pane.appendChild(note);
    pane.appendChild(pre);
    pane.appendChild(button);
    box.textContent = '';
    box.appendChild(pane);
    card._ui = { pane: pane, note: note, pre: pre, code: code, copy: button };
    return card._ui;
  }

  function show(card) {
    render(card);
    keep();
  }

  function render(card) {
    var ui = card._ui || build(card);
    var id = chosen();
    var shown = id || 'rust';
    var lang = byId[shown];
    ui.pane.setAttribute('aria-label', lang.name + ' code');
    ui.note.hidden = true;
    ui.copy.hidden = false;
    if (!lang.dom) {
      ui.pre.hidden = true;
      ui.copy.hidden = true;
      ui.note.hidden = false;
      ui.note.textContent = lang.name + ' code generation is not available for this widget yet. ' +
        'Pick another language.';
      return;
    }
    ui.pre.hidden = false;
    if (!id) {
      ui.note.hidden = false;
      ui.note.textContent = 'No generator for your language yet; showing Rust.';
    }
    if (!card._data) {
      ui.code.textContent = 'Loading code...';
      load(card.getAttribute('data-class')).then(function (data) {
        card._data = data;
        show(card);
      }, function () {
        ui.code.textContent = 'Could not load code. Reload the page to try again.';
      });
      return;
    }
    var text = card._data[shown];
    if (text && typeof text === 'object' && text.limit) {
      ui.pre.hidden = true;
      ui.copy.hidden = true;
      ui.note.hidden = false;
      ui.note.textContent = lang.name + ' code generation cannot render this widget yet: ' + text.limit;
      return;
    }
    ui.code.textContent = typeof text === 'string' ? text : 'No code for ' + lang.name + '.';
    ui.code.className = 'language-' + lang.highlight;
    if (window.Prism && typeof window.Prism.highlightElement === 'function') {
      try { window.Prism.highlightElement(ui.code); } catch (e) {}
    }
  }

  var visible = [];
  function refresh() {
    visible.forEach(show);
  }
  if ('IntersectionObserver' in window) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (!e.isIntersecting) return;
        io.unobserve(e.target);
        visible.push(e.target);
        show(e.target);
      });
    }, { rootMargin: '800px 0px' });
    cards.forEach(function (c) { io.observe(c); });
  } else {
    cards.forEach(function (c) { visible.push(c); show(c); });
  }
  syncPicker();
  if (window.AzulLangPicker) {
    window.AzulLangPicker.onChange(function () {
      syncPicker();
      refresh();
      rememberLanguage();
    });
  }
  window.addEventListener('load', function () {
    if (window.Prism) refresh();
    keep();
  });
}());
