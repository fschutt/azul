/* The languages of the site.
 *
 * English is in the HTML. This script reads the markers the build put on the elements, loads the dictionary of the
 * language the reader wants (/i18n/<code>/<area>.json) and replaces the words by DOM calls. It never writes markup:
 * a dictionary cannot add an element or an address, only text and the elements the English page has (the anchor named by
 * `data-n`, cloned, and the inline elements code, em, strong, br).
 *
 * Markers: data-i18n="key"        the key's text is all the element holds
 *          data-i18n-t="key"      the first text of the element (the element holds other elements too)
 *          data-i18n-dc="key"     the first paragraph of a page: the same, and the drop cap follows the new first letter
 *          data-i18n-attr="aria-label:key,title:key2"
 *          data-i18n-args='{"":{"n":"3"},"aria-label":{"n":"3"}}'   values of { $n }, by slot ("" is the text)
 *          data-i18n-en           the text stays English (the element gets lang="en" in another language)
 *          data-lang-href="de"    the page of this link is also at /de/...
 *          data-src-de="..."      the picture in German: the address of its file
 * Page:    <html data-i18n-areas="shell,front"> names the dictionaries the page needs.
 * Switcher: the links with data-site-lang, one line of codes in the footer; the code of the page's language is in square
 *          brackets. The choice is kept in localStorage 'azlin-site-lang'.
 *
 * The boot snippet in the head (l10n/tree.rs, BOOT) hides the page while a dictionary is on its way. It decides as `pick`.
 */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) {
    module.exports = api;
  } else {
    root.AzulI18n = api;
    api.start(root);
  }
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var STORE = 'azlin-site-lang';
  var saved = typeof WeakMap === 'function' ? new WeakMap() : null;
  var state = { lang: 'en', dict: {}, cache: {}, areas: [], doc: null };

  function primary(code) {
    return String(code).toLowerCase().split('-')[0];
  }

  function own(object, key) {
    return Object.prototype.hasOwnProperty.call(object, key);
  }

  /* The language to show: the address (?lang=), the reader's choice, the first language of the browser that is English or
     released. `released` are the codes with a dictionary. Gives a released code or 'en'. */
  function pick(released, search, stored, browser) {
    function find(code) {
      var p = primary(code);
      for (var i = 0; i < released.length; i++) {
        if (primary(released[i]) === p) return released[i];
      }
      return null;
    }
    var wanted = new URLSearchParams(search || '').get('lang') || stored;
    if (wanted) return find(wanted) || 'en';
    var list = browser || [];
    for (var j = 0; j < list.length; j++) {
      if (primary(list[j]) === 'en') return 'en';
      var found = find(list[j]);
      if (found) return found;
    }
    return 'en';
  }

  function category(lang, number) {
    try {
      return new Intl.PluralRules(lang).select(Number(number));
    } catch (e) {
      return Number(number) === 1 ? 'one' : 'other';
    }
  }

  /* A message as a list of nodes: a string, {e:'br'}, or {e:'a'|'code'|'em'|'strong', n, c:[nodes]}. */
  function build(message, vars, lang) {
    if (typeof message === 'string') return [message];
    var out = [];
    for (var i = 0; i < message.length; i++) {
      var part = message[i];
      if (typeof part === 'string') {
        out.push(part);
      } else if (own(part, 'v')) {
        out.push(vars && own(vars, part.v) ? String(vars[part.v]) : '');
      } else if (own(part, 's')) {
        var value = vars && own(vars, part.s) ? String(vars[part.s]) : '';
        var cases = part.k;
        var chosen = own(cases, value) ? cases[value] : own(cases, category(lang, value)) ? cases[category(lang, value)] : cases[part.d] || [];
        out = out.concat(build(chosen, vars, lang));
      } else if (part.e === 'br') {
        out.push({ e: 'br' });
      } else {
        out.push({ e: part.e, n: part.n, c: build(part.c || [], vars, lang) });
      }
    }
    return out;
  }

  function escapeText(text) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  /* The nodes as text with tags, for tests and for a plain reading. */
  function toHtml(nodes) {
    var out = '';
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      if (typeof node === 'string') out += escapeText(node);
      else if (node.e === 'br') out += '<br>';
      else out += '<' + node.e + (node.n ? ' data-n="' + node.n + '"' : '') + '>' + toHtml(node.c) + '</' + node.e + '>';
    }
    return out;
  }

  /* The nodes as text with no tags: for an attribute. */
  function toText(nodes) {
    var out = '';
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      if (typeof node === 'string') out += node;
      else if (node.e === 'br') out += ' ';
      else out += toText(node.c);
    }
    return out;
  }

  function anchorsOf(nodes, found) {
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      if (node.nodeType === 1) {
        var name = node.getAttribute('data-n');
        if (name && !own(found, name)) found[name] = node;
        anchorsOf(Array.prototype.slice.call(node.childNodes), found);
      }
    }
    return found;
  }

  function make(doc, nodes, anchors) {
    var fragment = doc.createDocumentFragment();
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      if (typeof node === 'string') {
        fragment.appendChild(doc.createTextNode(node));
      } else if (node.e === 'br') {
        fragment.appendChild(doc.createElement('br'));
      } else {
        var element = node.e === 'a' && node.n && own(anchors, node.n) ? anchors[node.n].cloneNode(false) : doc.createElement(node.e);
        element.appendChild(make(doc, node.c, anchors));
        fragment.appendChild(element);
      }
    }
    return fragment;
  }

  function memory(el) {
    var found = saved.get(el);
    if (!found) {
      found = {};
      saved.set(el, found);
    }
    return found;
  }

  function clear(el) {
    while (el.firstChild) el.removeChild(el.firstChild);
  }

  function setClass(el, value) {
    if (value === null || value === '') el.removeAttribute('class');
    else el.setAttribute('class', value);
  }

  /* The drop cap follows the first letter of the new text: a capital A to Z has the initial, any other letter none. */
  function dropcap(doc, el, memo) {
    var first = el.firstChild;
    var text = first && first.nodeType === 3 ? first.nodeValue : '';
    var letter = text.charAt(0);
    var classes = (memo.cls || '').split(/\s+/).filter(function (c) {
      return c && c !== 'has-dropcap' && !/^dc-[A-Z]$/.test(c);
    });
    if (/^[A-Z]$/.test(letter)) {
      var span = doc.createElement('span');
      span.setAttribute('class', 'dropcap');
      span.appendChild(doc.createTextNode(letter));
      first.nodeValue = text.slice(1);
      el.insertBefore(span, first);
      setClass(el, classes.concat(['has-dropcap', 'dc-' + letter]).join(' '));
    } else {
      setClass(el, classes.join(' '));
    }
  }

  function restore(el) {
    var memo = saved.get(el);
    if (!memo) return;
    if (memo.kids) {
      clear(el);
      for (var i = 0; i < memo.kids.length; i++) el.appendChild(memo.kids[i]);
    }
    if (memo.text) memo.text.node.nodeValue = memo.text.value;
    if ('cls' in memo) setClass(el, memo.cls);
    if (memo.attrs) {
      for (var name in memo.attrs) {
        if (own(memo.attrs, name)) {
          if (memo.attrs[name] === null) el.removeAttribute(name);
          else el.setAttribute(name, memo.attrs[name]);
        }
      }
    }
    if (memo.marked) {
      el.removeAttribute('lang');
      memo.marked = false;
    }
  }

  function argsOf(el) {
    var raw = el.getAttribute('data-i18n-args');
    if (!raw) return {};
    try {
      return JSON.parse(raw);
    } catch (e) {
      return {};
    }
  }

  function firstText(el) {
    var kids = el.childNodes;
    for (var i = 0; i < kids.length; i++) {
      if (kids[i].nodeType === 3 && /\S/.test(kids[i].nodeValue)) return kids[i];
    }
    return null;
  }

  function applyElement(doc, el, dict, lang) {
    var args = argsOf(el);
    var memo = memory(el);
    var key = el.getAttribute('data-i18n');
    var kind = 'full';
    if (key === null) {
      key = el.getAttribute('data-i18n-t');
      kind = 'first';
    }
    if (key === null) {
      key = el.getAttribute('data-i18n-dc');
      kind = 'dropcap';
    }
    if (key !== null) {
      restore(el);
      if (!own(dict, key)) {
        memo.marked = true;
        el.setAttribute('lang', 'en');
      } else {
        var nodes = build(dict[key], args[''] || {}, lang);
        if (kind === 'first') {
          var node = firstText(el);
          if (node) {
            memo.text = { node: node, value: node.nodeValue };
            var lead = /^\s*/.exec(node.nodeValue)[0];
            var trail = /\s*$/.exec(node.nodeValue)[0];
            node.nodeValue = lead + toText(nodes) + trail;
          }
        } else {
          if (!memo.kids) memo.kids = Array.prototype.slice.call(el.childNodes);
          var anchors = anchorsOf(memo.kids, {});
          for (var i = 0; i < memo.kids.length; i++) {
            if (memo.kids[i].parentNode === el) el.removeChild(memo.kids[i]);
          }
          clear(el);
          el.appendChild(make(doc, nodes, anchors));
          if (kind === 'dropcap') {
            if (!('cls' in memo)) memo.cls = el.getAttribute('class');
            dropcap(doc, el, memo);
          }
        }
      }
    }
    var list = el.getAttribute('data-i18n-attr');
    if (list) {
      if (!memo.attrs) memo.attrs = {};
      var pairs = list.split(',');
      for (var p = 0; p < pairs.length; p++) {
        var at = pairs[p].indexOf(':');
        var attribute = pairs[p].slice(0, at);
        var attrKey = pairs[p].slice(at + 1);
        if (!own(memo.attrs, attribute)) memo.attrs[attribute] = el.getAttribute(attribute);
        if (own(dict, attrKey)) {
          el.setAttribute(attribute, toText(build(dict[attrKey], args[attribute] || {}, lang)));
        } else {
          if (memo.attrs[attribute] === null) el.removeAttribute(attribute);
          else el.setAttribute(attribute, memo.attrs[attribute]);
        }
      }
    }
    if (el.hasAttribute('data-i18n-en') && lang !== 'en') {
      el.setAttribute('lang', 'en');
    }
  }

  /* Leads the links to the pages that are written in `lang` (data-lang-href). */
  function relink(doc, lang) {
    var links = doc.querySelectorAll('[data-lang-href]');
    for (var i = 0; i < links.length; i++) {
      var memo = memory(links[i]);
      memo.href = memo.href || links[i].getAttribute('href');
      var has = links[i].getAttribute('data-lang-href').split(',').indexOf(lang) >= 0;
      links[i].setAttribute('href', (has ? '/' + lang : '') + memo.href);
    }
  }

  /* Shows the pictures that have a file in `lang` (data-src-<code>), every other one in English. */
  function repicture(doc, lang) {
    var pictures = doc.querySelectorAll('img');
    for (var i = 0; i < pictures.length; i++) {
      var own_file = lang === 'en' ? null : pictures[i].getAttribute('data-src-' + lang.toLowerCase());
      var memo = memory(pictures[i]);
      if (own_file && !memo.src) memo.src = pictures[i].getAttribute('src');
      if (memo.src) pictures[i].setAttribute('src', own_file || memo.src);
    }
  }

  var SELECTOR = '[data-i18n],[data-i18n-t],[data-i18n-dc],[data-i18n-attr],[data-i18n-en]';

  /* Sets the words of the page to `dict` (key to message) in `lang`. English restores the page. */
  function apply(doc, dict, lang) {
    var elements = doc.querySelectorAll(SELECTOR);
    for (var i = 0; i < elements.length; i++) {
      if (lang === 'en') {
        restore(elements[i]);
        if (elements[i].hasAttribute('data-i18n-en')) elements[i].removeAttribute('lang');
      } else {
        applyElement(doc, elements[i], dict, lang);
      }
    }
    relink(doc, lang);
    repicture(doc, lang);
    var html = doc.documentElement;
    html.setAttribute('lang', lang);
    html.setAttribute('dir', 'ltr');
  }

  function loadArea(fetchFn, lang, area) {
    var id = lang + '/' + area;
    if (!state.cache[id]) {
      state.cache[id] = fetchFn('/i18n/' + lang + '/' + area + '.json').then(function (response) {
        return response.ok ? response.json() : {};
      });
    }
    return state.cache[id];
  }

  function load(fetchFn, lang, areas) {
    return Promise.all(
      areas.map(function (area) {
        return loadArea(fetchFn, lang, area);
      })
    ).then(function (parts) {
      var merged = {};
      parts.forEach(function (part) {
        for (var key in part) {
          if (own(part, key) && key !== '_') merged[key] = part[key];
        }
      });
      return merged;
    });
  }

  function released(doc) {
    var buttons = doc.querySelectorAll('[data-site-lang]');
    var codes = [];
    for (var i = 0; i < buttons.length; i++) {
      var code = buttons[i].getAttribute('data-site-lang');
      if (primary(code) !== 'en') codes.push(code);
    }
    return codes;
  }

  /* The code of the language of the page is in square brackets and marked as the current one. */
  function mark(doc, lang) {
    var links = doc.querySelectorAll('[data-site-lang]');
    for (var i = 0; i < links.length; i++) {
      var code = links[i].getAttribute('data-site-lang');
      var on = code === lang;
      if (on) links[i].setAttribute('aria-current', 'true');
      else links[i].removeAttribute('aria-current');
      if (links[i].firstChild) links[i].firstChild.nodeValue = on ? '[' + code + ']' : code;
    }
  }

  function done(win, lang) {
    var doc = win.document;
    state.lang = lang;
    doc.documentElement.removeAttribute('data-i18n-wait');
    mark(doc, lang);
    if (typeof win.CustomEvent === 'function') {
      doc.dispatchEvent(new win.CustomEvent('azlin:i18n', { detail: { lang: lang } }));
    }
  }

  /* Shows the page in `lang`. `keep` stores the choice. Gives a promise. */
  function show(win, lang, keep) {
    var doc = win.document;
    if (keep) {
      try {
        win.localStorage.setItem(STORE, lang);
      } catch (e) {
        /* storage is blocked: the choice lasts until the page closes */
      }
    }
    if (lang === 'en') {
      apply(doc, {}, 'en');
      state.dict = {};
      done(win, 'en');
      return Promise.resolve();
    }
    return load(win.fetch.bind(win), lang, state.areas)
      .then(function (dict) {
        state.dict = dict;
        apply(doc, dict, lang);
        done(win, lang);
      })
      .catch(function () {
        apply(doc, {}, 'en');
        done(win, 'en');
      });
  }

  /* A choice made on the page wins over a `?lang=` in the address, also after a reload: the address loses it. */
  function forget(win) {
    try {
      var loc = win.location;
      if (win.history && win.history.replaceState && /[?&]lang=/.test(loc.search || '')) {
        var rest = loc.search.replace(/^\?/, '').split('&').filter(function (part) {
          return part.indexOf('lang=') !== 0;
        });
        win.history.replaceState(null, '', loc.pathname + (rest.length ? '?' + rest.join('&') : '') + (loc.hash || ''));
      }
    } catch (e) {
      /* the address stays as it is */
    }
  }

  function start(win) {
    var doc = win.document;
    if (!doc || !doc.documentElement || !doc.documentElement.hasAttribute('data-i18n-areas') || !saved) return Promise.resolve();
    state.doc = doc;
    state.areas = (doc.documentElement.getAttribute('data-i18n-areas') || '').split(',').filter(Boolean);
    var codes = released(doc);
    var switcher = doc.querySelectorAll('.site-lang');
    for (var i = 0; i < switcher.length; i++) {
      switcher[i].removeAttribute('hidden');
    }
    var links = doc.querySelectorAll('[data-site-lang]');
    Array.prototype.forEach.call(links, function (link) {
      link.addEventListener('click', function (event) {
        /* a click with Ctrl, Cmd, Shift or Alt held, or with a button other than the first, belongs to the browser: it opens the
           address of the link in a new tab or window */
        if (event && (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || (event.button && event.button !== 0))) return;
        if (event && event.preventDefault) event.preventDefault();
        show(win, link.getAttribute('data-site-lang'), true);
        forget(win);
      });
    });
    var stored = null;
    try {
      stored = win.localStorage.getItem(STORE);
    } catch (e) {
      stored = null;
    }
    var lang = pick(codes, win.location.search, stored, win.navigator.languages || []);
    return show(win, lang, false);
  }

  /* The text of a key for a script that builds its own words: the fallback until the dictionary is here. */
  function t(key, fallback, vars) {
    if (state.lang === 'en' || !own(state.dict, key)) return fallback;
    return toText(build(state.dict[key], vars || {}, state.lang));
  }

  return {
    pick: pick,
    build: build,
    toHtml: toHtml,
    toText: toText,
    apply: apply,
    start: start,
    t: t,
    lang: function () {
      return state.lang;
    },
    set: function (code) {
      return state.doc ? show(state.doc.defaultView, code, true) : Promise.resolve();
    }
  };
});
