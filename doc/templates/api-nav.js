/* api-nav.js: deep links into the API reference.

   Two jobs, one file for every API page.

   1. A link with a fragment has to land on its target, also when the target sits inside a closed <details>. This
      opens every <details> on the path to the target and scrolls to it. Printing opens everything, because a
      closed section prints as its summary.

   2. The reference used to be one page, and its links look like /ui/api/<version>#st.Dom. The page is split by
      module now, so such a link arrives on a page that has no element with that id. The page names the map of
      classes to pages in <meta name="azul-api-pages">; this loads the map and moves the reader to the page that
      holds the target. The fragment is kept. */
(function () {
  'use strict';

  function target() {
    var id = decodeURIComponent((location.hash || '').slice(1));
    return id ? { id: id, el: document.getElementById(id) } : null;
  }

  function reveal() {
    var t = target();
    if (!t || !t.el) return;
    for (var n = t.el; n; n = n.parentElement) {
      if (n.tagName === 'DETAILS') n.open = true;
    }
    t.el.scrollIntoView({ behavior: 'auto', block: 'start' });
  }

  // The class an anchor belongs to: `st.<Class>`, `f.<Class>.<field>`, `v.<Class>.<Variant>` and
  // `<Class>.<member>`. A module anchor is `m.<module>`.
  function parse(id) {
    var parts = id.split('.');
    if (parts[0] === 'm') return { module: parts[1] };
    if (parts[0] === 'st' || parts[0] === 'f' || parts[0] === 'v') return { cls: parts[1] };
    return { cls: parts[0] };
  }

  function moveToTheRightPage() {
    var t = target();
    if (!t || t.el) return false;
    var meta = document.querySelector('meta[name="azul-api-pages"]');
    if (!meta) return false;
    var base = meta.getAttribute('data-base');
    var what = parse(t.id);
    var go = function (page) {
      if (!page || location.pathname.replace(/\/?$/, '/') === base + page) return;
      location.replace(base + page + location.hash);
    };
    if (what.module) {
      go(what.module + '/');
      return true;
    }
    fetch(meta.getAttribute('content'), { credentials: 'omit' })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (pages) {
        if (pages && what.cls && pages.c[what.cls] !== undefined) go(pages.p[pages.c[what.cls]]);
      })
      .catch(function () { /* the page stays where it is */ });
    return true;
  }

  function start() {
    if (!moveToTheRightPage()) reveal();
  }

  window.addEventListener('hashchange', function () {
    if (!moveToTheRightPage()) reveal();
  });
  if (document.readyState !== 'loading') start();
  else document.addEventListener('DOMContentLoaded', start);

  var reopened = [];
  window.addEventListener('beforeprint', function () {
    reopened = [];
    document.querySelectorAll('#api details:not([open])').forEach(function (d) {
      reopened.push(d);
      d.open = true;
    });
  });
  window.addEventListener('afterprint', function () {
    reopened.forEach(function (d) { d.open = false; });
    reopened = [];
  });
})();
