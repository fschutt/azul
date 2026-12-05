/* The widgets page: the style toggle, the filter, and the code of every card.
   The language is the global one of the site (AzulLangPicker, localStorage "azul-lang"). */
(function () {
  'use strict';
  var root = document.getElementById('wg');
  if (!root) return;
  var base = root.getAttribute('data-snippets');
  var langs = [];
  try {
    langs = JSON.parse(document.getElementById('wg-langs').textContent);
  } catch (e) {}
  var byId = {};
  langs.forEach(function (l) { byId[l.id] = l; });

  /* ---- the style: Flora or flat ---- */
  var STYLE_KEY = 'azul-widget-style';
  var styleButtons = Array.prototype.slice.call(document.querySelectorAll('.wg-style button'));
  function setStyle(style, save) {
    root.setAttribute('data-style', style);
    styleButtons.forEach(function (b) {
      b.setAttribute('aria-pressed', b.getAttribute('data-style') === style ? 'true' : 'false');
    });
    if (save) {
      try { localStorage.setItem(STYLE_KEY, style); } catch (e) {}
    }
  }
  var stored = null;
  try { stored = localStorage.getItem(STYLE_KEY); } catch (e) {}
  /* a link can pick the style: widgets?style=flat */
  var linked = null;
  try { linked = new URLSearchParams(window.location.search).get('style'); } catch (e) {}
  var first = linked === 'flat' || linked === 'flora' ? linked : stored;
  setStyle(first === 'flat' || first === 'flora' ? first : 'flora', false);
  styleButtons.forEach(function (b) {
    b.addEventListener('click', function () { setStyle(b.getAttribute('data-style'), true); });
  });

  /* ---- the filter ---- */
  var cards = Array.prototype.slice.call(root.querySelectorAll('.wg-card'));
  var filter = document.getElementById('wg-filter');
  var count = document.getElementById('wg-count');
  function applyFilter() {
    var q = (filter.value || '').trim().toLowerCase();
    var shown = 0;
    cards.forEach(function (c) {
      var hit = !q || c.getAttribute('data-name').toLowerCase().indexOf(q) !== -1;
      c.hidden = !hit;
      if (hit) shown += 1;
    });
    count.textContent = shown + (shown === 1 ? ' widget' : ' widgets');
  }
  if (filter) filter.addEventListener('input', applyFilter);

  /* ---- the code ---- */
  function normalize(id) {
    if (!id) return 'rust';
    return id.indexOf('cpp') === 0 ? 'cpp' : id;
  }
  function chosen() {
    var id = 'rust';
    if (window.AzulLangPicker) id = normalize(window.AzulLangPicker.getLang());
    return byId[id] ? id : null;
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

  function copy(text, button) {
    var done = function () {
      var label = button.getAttribute('data-label') || 'Copy';
      button.textContent = 'Copied';
      setTimeout(function () { button.textContent = label; }, 1500);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done, function () {});
      return;
    }
    try {
      var area = document.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', '');
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      document.execCommand('copy');
      document.body.removeChild(area);
      done();
    } catch (e) {}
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
    var tabs = el('div', 'wg-tabs lang-grid');
    tabs.setAttribute('role', 'tablist');
    tabs.setAttribute('aria-label', 'Language of the ' + cls + ' code');
    var buttons = [];
    langs.forEach(function (l) {
      var b = el('button', '', l.name);
      b.type = 'button';
      b.setAttribute('role', 'tab');
      b.setAttribute('data-lang', l.id);
      b.setAttribute('aria-selected', 'false');
      b.tabIndex = -1;
      if (!l.dom) b.title = 'The ' + l.name + ' generator does not print DOM construction yet';
      b.addEventListener('click', function () {
        if (typeof window.selectLanguage === 'function') window.selectLanguage(l.id);
      });
      b.addEventListener('keydown', function (ev) {
        var i = buttons.indexOf(b);
        var next = -1;
        if (ev.key === 'ArrowRight') next = (i + 1) % buttons.length;
        else if (ev.key === 'ArrowLeft') next = (i + buttons.length - 1) % buttons.length;
        else if (ev.key === 'Home') next = 0;
        else if (ev.key === 'End') next = buttons.length - 1;
        if (next < 0) return;
        ev.preventDefault();
        buttons[next].focus();
        buttons[next].click();
      });
      buttons.push(b);
      tabs.appendChild(b);
    });
    var pane = el('div', 'wg-pane');
    pane.setAttribute('role', 'tabpanel');
    var note = el('p', 'wg-note');
    note.hidden = true;
    var pre = el('pre', 'wg-pre');
    pre.tabIndex = 0;
    var code = el('code');
    pre.appendChild(code);
    var button = el('button', 'wg-copy', 'Copy');
    button.type = 'button';
    button.setAttribute('data-label', 'Copy');
    button.setAttribute('aria-label', 'Copy the ' + cls + ' code');
    button.addEventListener('click', function () { copy(code.textContent, button); });
    pane.appendChild(note);
    pane.appendChild(pre);
    pane.appendChild(button);
    box.textContent = '';
    box.appendChild(tabs);
    box.appendChild(pane);
    card._ui = { buttons: buttons, pane: pane, note: note, pre: pre, code: code, copy: button };
    return card._ui;
  }

  function show(card) {
    var ui = card._ui || build(card);
    var id = chosen();
    var shown = id || 'rust';
    ui.buttons.forEach(function (b) {
      var on = b.getAttribute('data-lang') === shown;
      b.setAttribute('aria-selected', on ? 'true' : 'false');
      b.tabIndex = on ? 0 : -1;
      b.classList.toggle('active', on);
    });
    var lang = byId[shown];
    ui.pane.setAttribute('aria-label', lang.name + ' code');
    ui.note.hidden = true;
    ui.copy.hidden = false;
    if (!lang.dom) {
      ui.pre.hidden = true;
      ui.copy.hidden = true;
      ui.note.hidden = false;
      ui.note.textContent = 'The ' + lang.name + ' generator does not print DOM construction yet, ' +
        'so this widget has no ' + lang.name + ' code. Pick another language.';
      return;
    }
    ui.pre.hidden = false;
    if (!id) {
      ui.note.hidden = false;
      ui.note.textContent = 'There is no generator for your language yet. The code is Rust.';
    }
    if (!card._data) {
      ui.code.textContent = 'Loading the code';
      load(card.getAttribute('data-class')).then(function (data) {
        card._data = data;
        show(card);
      }, function () {
        ui.code.textContent = 'The code could not be loaded. Reload the page to try again.';
      });
      return;
    }
    var text = card._data[shown];
    if (text && typeof text === 'object' && text.limit) {
      ui.pre.hidden = true;
      ui.copy.hidden = true;
      ui.note.hidden = false;
      ui.note.textContent = 'The ' + lang.name + ' generator cannot print this widget yet: ' + text.limit;
      return;
    }
    ui.code.textContent = typeof text === 'string' ? text : 'No code for ' + lang.name + '.';
    ui.code.className = 'language-' + lang.highlight;
    if (window.Prism && typeof window.Prism.highlightElement === 'function') {
      try { window.Prism.highlightElement(ui.code); } catch (e) {}
    }
  }

  /* a Copy button on the XML of each card */
  cards.forEach(function (card) {
    var pane = card.querySelector('.wg-xml .wg-pane');
    if (!pane) return;
    var code = pane.querySelector('code');
    var button = el('button', 'wg-copy', 'Copy');
    button.type = 'button';
    button.setAttribute('data-label', 'Copy');
    button.setAttribute('aria-label', 'Copy the XML of ' + card.getAttribute('data-class'));
    button.addEventListener('click', function () { copy(code.textContent, button); });
    pane.appendChild(button);
  });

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
  if (window.AzulLangPicker) window.AzulLangPicker.onChange(refresh);
  window.addEventListener('load', function () {
    if (window.Prism) refresh();
  });
}());
