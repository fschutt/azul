// azul-search.js — quick search panel for the Azul docs.
//
// The module has two layers:
//
//   AzulSearch.search(index, query)      // pure, returns ranked Result[]
//   AzulSearch.mount({source, ...})      // renders a panel into the DOM
//   AzulSearch.attach({source, ...})     // mount() into a container we create
//
// `source` is one of:
//   { type: 'api-index', url: '/api/<v>.search.json' }
//   { type: 'pagefind',  url: '/pagefind/' }   // adapter stub, not active yet
//
// The headless `search()` function takes an already-loaded index object and
// is decoupled from any DOM. Tests/embedders can use it directly.
//
// Anchor convention matches what `apidocs.rs` emits: `#m.<module>`,
// `#st.<Class>`, `#<Class>.<member>`. The reference has one page per module
// (a long module has several), so a result links to
// `<apiPageUrl>/<page>#<anchor>`. The page comes from the pages map that the
// index names in `pg` (`/api/<v>.pages.json`: class -> page).

(function () {
  'use strict';

  // Doc-site base path (e.g. '/ui'); set via window.AZS_DOC_BASE by
  // get_search_init. Empty string when served from the domain root.
  var AZS_BASE = (typeof window !== 'undefined' && window.AZS_DOC_BASE) ? window.AZS_DOC_BASE : '';

  // ---------- kind metadata ---------------------------------------------

  // Short kind code -> { label, badgeClass, weight }. Weight tweaks ranking
  // when otherwise tied: we'd rather surface a struct than one of its
  // 30 enum variants when the query also matches the parent type.
  var KIND = {
    m:  { label: 'mod',     cls: 'k-m',  weight: 1.0 },
    s:  { label: 'struct',  cls: 'k-s',  weight: 1.0 },
    e:  { label: 'enum',    cls: 'k-e',  weight: 1.0 },
    fp: { label: 'fnptr',   cls: 'k-fp', weight: 0.95 },
    fn: { label: 'fn',      cls: 'k-fn', weight: 0.9 },
    cn: { label: 'new',     cls: 'k-cn', weight: 0.9 },
    ev: { label: 'variant', cls: 'k-ev', weight: 0.7 },
    f:  { label: 'field',   cls: 'k-f',  weight: 0.7 },
    g:  { label: 'guide',   cls: 'k-g',  weight: 1.0 },
  };

  // ---------- pure search ------------------------------------------------

  // Tokenise: lowercase, split on whitespace, drop empty tokens. We keep
  // dotted/underscored words intact so e.g. "fn_args" stays one token.
  function tokenise(q) {
    return (q || '').toLowerCase().split(/\s+/).filter(Boolean);
  }

  // CamelCase initials match: query "wcr" hits "WindowCreateRequest".
  function initialsMatch(name, q) {
    var parts = name.split(/(?=[A-Z])|_/).filter(Boolean);
    if (parts.length < 2) return false;
    var initials = parts.map(function (p) { return p[0].toLowerCase(); }).join('');
    return initials.indexOf(q) === 0;
  }

  function scoreEntry(entry, tokens, fullQuery) {
    var name = entry.n.toLowerCase();
    // A guide entry's `p` is its section ("Getting Started"), which every
    // chapter in that half of the book shares. Scoring it made a query of
    // "te" match "Started" and rank all forty chapters equally. For an API
    // entry `p` is the owning type, which IS worth matching.
    var isGuide = entry.k === 'g';
    var parent = (entry.p && !isGuide) ? entry.p.toLowerCase() : '';
    var module = entry.m ? entry.m.toLowerCase() : '';
    var doc = entry.d ? entry.d.toLowerCase() : '';
    var sig = entry.s ? entry.s.toLowerCase() : '';

    var score = 0;
    var allInName = true;
    var anyInBody = false;

    for (var i = 0; i < tokens.length; i++) {
      var t = tokens[i];
      var inName = false;

      if (name === t) { score += 1000; inName = true; }
      else if (name.indexOf(t) === 0) { score += 400; inName = true; }
      else if (name.indexOf(t) >= 0) { score += 200; inName = true; }
      else if (initialsMatch(entry.n, t)) { score += 350; inName = true; }

      if (parent.indexOf(t) >= 0) score += 80;
      if (module.indexOf(t) >= 0) score += 60;
      if (sig.indexOf(t) >= 0) score += 40;

      if (doc.indexOf(t) >= 0) {
        // Cap occurrence bonuses so a 4 KB doc doesn't dominate.
        var occ = 0, idx = -1;
        while ((idx = doc.indexOf(t, idx + 1)) !== -1 && occ < 6) occ++;
        score += 20 + occ * 4;
        anyInBody = true;
      } else if (!inName && parent.indexOf(t) < 0 && module.indexOf(t) < 0
                 && sig.indexOf(t) < 0) {
        // Token didn't match anywhere — disqualify (AND semantics).
        return -1;
      }

      if (!inName) allInName = false;
    }

    // Prefer hits where the whole query is consecutive in the name.
    if (fullQuery && name.indexOf(fullQuery) >= 0) score += 150;
    if (allInName) score += 100;
    // Slight nudge by kind weight.
    var kw = (KIND[entry.k] && KIND[entry.k].weight) || 1;
    return Math.round(score * kw);
  }

  function search(index, query, opts) {
    opts = opts || {};
    var limit = opts.limit || 50;
    var tokens = tokenise(query);
    if (tokens.length === 0) return [];
    var full = tokens.join(' ');
    var entries = (index && index.e) || [];
    var hits = [];
    for (var i = 0; i < entries.length; i++) {
      var s = scoreEntry(entries[i], tokens, full);
      if (s > 0) hits.push({ entry: entries[i], score: s });
    }
    hits.sort(function (a, b) {
      if (b.score !== a.score) return b.score - a.score;
      return a.entry.n.length - b.entry.n.length;
    });
    return hits.slice(0, limit);
  }

  // ---------- HTML helpers ----------------------------------------------

  function escapeHtml(s) {
    return String(s)
      .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
  }

  // Highlight every occurrence of any token in `text`. Case-insensitive.
  function highlight(text, tokens) {
    if (!text) return '';
    if (!tokens || tokens.length === 0) return escapeHtml(text);
    var pattern = tokens.map(function (t) {
      return t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }).join('|');
    var re = new RegExp('(' + pattern + ')', 'gi');
    var parts = text.split(re);
    var out = '';
    for (var i = 0; i < parts.length; i++) {
      if (i % 2 === 1) out += '<mark>' + escapeHtml(parts[i]) + '</mark>';
      else out += escapeHtml(parts[i]);
    }
    return out;
  }

  // Pick the most relevant ~160-char snippet of `doc` to show.
  function snippet(doc, tokens, max) {
    max = max || 220;
    if (!doc) return '';
    if (doc.length <= max) return doc;
    var lower = doc.toLowerCase();
    var bestIdx = -1;
    for (var i = 0; i < tokens.length; i++) {
      var pos = lower.indexOf(tokens[i]);
      if (pos >= 0 && (bestIdx < 0 || pos < bestIdx)) bestIdx = pos;
    }
    if (bestIdx < 0) return doc.slice(0, max).trim() + '…';
    var start = Math.max(0, bestIdx - 40);
    var end = Math.min(doc.length, start + max);
    var prefix = start > 0 ? '…' : '';
    var suffix = end < doc.length ? '…' : '';
    return prefix + doc.slice(start, end).trim() + suffix;
  }

  // ---------- source adapters -------------------------------------------

  // Adapter: { load() -> Promise<{search(query) -> Promise<Result[]>}> }
  function apiIndexAdapter(url) {
    return {
      load: function () {
        return fetch(url, { credentials: 'omit' })
          .then(function (r) {
            if (!r.ok) throw new Error('HTTP ' + r.status + ' loading ' + url);
            return r.json();
          })
          .then(function (index) {
            // The api index names the map of classes to pages; the guide
            // and site indexes carry absolute links and name none.
            var pagesLoaded = index.pg
              ? fetch(index.pg, { credentials: 'omit' })
                  .then(function (r) { return r.ok ? r.json() : null; })
                  .catch(function () { return null; })
              : Promise.resolve(null);
            return pagesLoaded.then(function (pages) {
              return {
                type: 'api-index',
                version: index.v,
                apiPageUrl: AZS_BASE + '/api/' + index.v,
                pages: pages,
                // Expose the raw index so default-key resolution can do
                // direct name lookups without re-running the search ranker.
                _index: index,
                search: function (q, opts) {
                  return Promise.resolve(search(index, q, opts));
                },
                count: (index.e || []).length,
              };
            });
          });
      }
    };
  }

  // Auto-discover: read /api/index.json (manifest produced by docgen) to
  // pick the latest version, then load that version's search.json.
  function apiDefaultAdapter() {
    var manifestUrl = AZS_BASE + '/api/index.json';
    return {
      load: function () {
        return fetch(manifestUrl, { credentials: 'omit' })
          .then(function (r) {
            if (!r.ok) throw new Error('HTTP ' + r.status + ' loading ' + manifestUrl);
            return r.json();
          })
          .then(function (manifest) {
            var v = manifest.latest;
            if (!v) throw new Error('Manifest has no "latest" field');
            return apiIndexAdapter(AZS_BASE + '/api/' + v + '.search.json').load();
          });
      }
    };
  }

  // Pagefind adapter. Dynamic-imports `<url>pagefind.js` (the runtime
  // emitted by the pagefind CLI). Falls back to api-default if the
  // pagefind bundle isn't reachable, so a guide page still has working
  // search even when pagefind wasn't installed at deploy time.
  function pagefindAdapter(url) {
    url = url || '/pagefind/';
    if (url.charAt(url.length - 1) !== '/') url += '/';
    return {
      load: function () {
        return import(/* webpackIgnore: true */ url + 'pagefind.js')
          .then(function (pf) {
            // Initialise once. Older pagefind builds expose `init`; newer
            // ones initialise lazily inside `search`.
            var ready = pf.init ? Promise.resolve(pf.init()) : Promise.resolve();
            return ready.then(function () { return pf; });
          })
          .then(function (pf) {
            return {
              type: 'pagefind',
              // Each pagefind result expands into one entry per sub-result
              // (heading anchor) when available, falling back to the page
              // itself. Pagefind's excerpt is pre-marked HTML; we forward
              // it via `_html` so renderResults skips re-highlighting.
              search: function (q) {
                if (!q) return Promise.resolve([]);
                return pf.search(q).then(function (res) {
                  var results = res.results.slice(0, 30);
                  return Promise.all(results.map(function (r) {
                    return r.data();
                  })).then(function (datas) {
                    var out = [];
                    for (var i = 0; i < datas.length; i++) {
                      var d = datas[i];
                      var pageTitle = (d.meta && d.meta.title) || d.url;
                      var subs = d.sub_results || [];
                      // Score descending by pagefind's order; we cap at 50.
                      var baseScore = 1000 - i;
                      if (subs.length === 0) {
                        out.push(makePagefindEntry(pageTitle, null,
                          d.url, d.excerpt, baseScore));
                      } else {
                        for (var j = 0; j < subs.length; j++) {
                          var s = subs[j];
                          out.push(makePagefindEntry(s.title || pageTitle,
                            pageTitle, s.url || d.url, s.excerpt, baseScore - j * 0.01));
                        }
                      }
                    }
                    return out.slice(0, 50);
                  });
                });
              },
              count: 0,
            };
          })
          .catch(function (err) {
            if (window.console) {
              console.warn('AzulSearch: pagefind unavailable', err);
            }
            // Surface as an empty source — when used inside the
            // composite adapter, the api side keeps working.
            return {
              type: 'pagefind-unavailable',
              search: function () { return Promise.resolve([]); },
              count: 0,
            };
          });
      }
    };
  }

  function makePagefindEntry(name, parent, url, excerptHtml, score) {
    return {
      score: score,
      entry: {
        k: 'g',
        n: name,
        p: parent || null,
        a: url, // already starts with `/` — resolveHref passes through
        d: excerptHtml ? stripTags(excerptHtml) : '',
        _html: excerptHtml || null, // pre-marked snippet from pagefind
      },
    };
  }

  function stripTags(html) {
    return String(html).replace(/<[^>]+>/g, '');
  }

  function makeAdapter(source) {
    if (Array.isArray(source)) return compositeAdapter(source);
    if (!source || !source.type) throw new Error('AzulSearch: source.type required');
    if (source.type === 'api-default') return apiDefaultAdapter();
    if (source.type === 'api-index') return apiIndexAdapter(source.url);
    if (source.type === 'pagefind') return pagefindAdapter(source.url);
    throw new Error('AzulSearch: unknown source.type ' + source.type);
  }

  // Composite adapter: load each inner source in parallel, fan search()
  // out to all of them, then merge by descending score. Used on guide
  // pages where the panel should surface BOTH api symbols and guide-
  // content matches. The first inner adapter that exposes `_index` (the
  // api index) wins for default-key resolution.
  function compositeAdapter(sources) {
    var inners = sources.map(makeAdapter);
    return {
      load: function () {
        // Don't let one bad source kill the others — wrap each in a
        // .catch so a missing pagefind bundle (404) just produces an
        // empty no-op adapter rather than blocking api search.
        return Promise.all(inners.map(function (a) {
          return a.load().catch(function (err) {
            if (window.console) console.warn('AzulSearch: source failed', err);
            return {
              type: 'noop',
              search: function () { return Promise.resolve([]); },
              count: 0,
            };
          });
        })).then(function (loaded) {
          var index = null;
          var apiPageUrl = null;
          var pages = null;
          var totalCount = 0;
          for (var i = 0; i < loaded.length; i++) {
            if (!index && loaded[i]._index) index = loaded[i]._index;
            if (!apiPageUrl && loaded[i].apiPageUrl) apiPageUrl = loaded[i].apiPageUrl;
            if (!pages && loaded[i].pages) pages = loaded[i].pages;
            totalCount += (loaded[i].count || 0);
          }
          return {
            type: 'composite',
            _index: index,
            apiPageUrl: apiPageUrl,
            pages: pages,
            count: totalCount,
            search: function (q, opts) {
              if (!q) return Promise.resolve([]);
              return Promise.all(loaded.map(function (l) {
                return Promise.resolve(l.search(q, opts));
              })).then(function (lists) {
                var all = [];
                for (var i = 0; i < lists.length; i++) {
                  for (var j = 0; j < (lists[i] || []).length; j++) {
                    all.push(lists[i][j]);
                  }
                }
                all.sort(function (a, b) {
                  return (b.score || 0) - (a.score || 0);
                });
                var limit = (opts && opts.limit) || 50;
                return all.slice(0, limit);
              });
            },
          };
        });
      }
    };
  }

  // ---------- DOM mount --------------------------------------------------

  // Floating-pill template (legacy fallback for pages with no inline mount).
  // The pill toggles a popover with the input + results.
  var FLOATING_TEMPLATE = ''
    + '<div class="azul-search" data-state="closed" data-mode="floating">'
    +   '<button class="azs-toggle" type="button" aria-label="Open search">'
    +     '<span class="azs-toggle-icon" aria-hidden="true">⌕</span>'
    +     '<span class="azs-toggle-label">Search API</span>'
    +     '<kbd class="azs-toggle-key">/</kbd>'
    +   '</button>'
    +   '<div class="azs-panel" role="dialog" aria-label="Search">'
    +     '<div class="azs-input-row">'
    +       '<input class="azs-input" type="search" autocomplete="off" '
    +         'spellcheck="false" placeholder="Search…" aria-label="Search query" />'
    +       '<button class="azs-close" type="button" aria-label="Close">×</button>'
    +     '</div>'
    +     '<div class="azs-meta" aria-live="polite"></div>'
    +     '<ul class="azs-results" role="listbox"></ul>'
    +   '</div>'
    + '</div>';

  // Inline template — the input bar lives in the document flow (no toggle
  // pill). Results expand below as an absolutely-positioned dropdown so they
  // can overflow the surrounding container without affecting layout.
  // `data-state` toggles results visibility just like the floating mode.
  var INLINE_TEMPLATE = ''
    + '<div class="azul-search azs-inline" data-state="closed" data-mode="inline">'
    +   '<div class="azs-inline-row">'
    +     '<span class="azs-inline-icon" aria-hidden="true">⌕</span>'
    +     '<input class="azs-input" type="search" autocomplete="off" '
    +       'spellcheck="false" placeholder="Search…" aria-label="Search query" />'
    +     '<kbd class="azs-toggle-key">/</kbd>'
    +   '</div>'
    +   '<div class="azs-panel azs-panel-inline" role="dialog" aria-label="Search">'
    +     '<div class="azs-meta" aria-live="polite"></div>'
    +     '<ul class="azs-results" role="listbox"></ul>'
    +   '</div>'
    + '</div>';

  function isMobile() {
    return window.matchMedia('(max-width: 1099px)').matches;
  }

  // The page of the api reference that holds an entry, below the version:
  // `dom/`, `widgets/2/`. A module is the first page of its own name; a class
  // and everything inside it is on the page the pages map names. Without the
  // map the first page of the module is the best guess.
  function apiPage(entry, ctx) {
    if (entry.k === 'm') return entry.n + '/';
    var pages = ctx.pages;
    var cls = entry.p || entry.n;
    if (pages && pages.c && pages.c[cls] !== undefined) return pages.p[pages.c[cls]];
    return (entry.m || '') + '/';
  }

  // Resolve an entry's anchor to a fully qualified href. A result on the
  // page the reader is on is the same address plus a fragment, so the
  // browser does the in-page jump.
  function resolveHref(entry, ctx) {
    if (!entry || !entry.a) return '#';
    if (entry.a.indexOf('http') === 0 || entry.a.indexOf('/') === 0) {
      return entry.a; // Pagefind passes absolute URLs through
    }
    return ctx.apiPageUrl + '/' + apiPage(entry, ctx) + '#' + entry.a;
  }

  // Compact one-liner shown for a result by default. Functions/methods
  // and constructors get a third dotted segment; structs/enums/fnptrs
  // stop at `module.Class`. Modules render as `mod foo`. Pagefind hits
  // (kind 'g') show the page title (and parent if any).
  function compactName(e) {
    if (!e) return '';
    if (e.k === 'm') return 'mod ' + e.n;
    // Title only: the section is shown as the row's chip, where it cannot be
    // mistaken for part of what the query matched.
    if (e.k === 'g') return e.n;
    var modPart = e.m ? e.m + '.' : '';
    if (e.p) {
      return modPart + e.p + '.' + e.n;
    }
    return modPart + e.n;
  }

  // Resolve default-search-keys (frontmatter) against the loaded index.
  //   - "Dom"               -> first matching top-level entry by name
  //   - "Dom.add_callback"  -> qualified: name `add_callback` parented by `Dom`
  // Children whose parent is also in the resolved set get depth=1 so the
  // renderer can indent them under the parent.
  function resolveDefaults(index, keys) {
    if (!keys || keys.length === 0) return [];
    var entries = (index && index.e) || [];
    var byName = Object.create(null);
    for (var i = 0; i < entries.length; i++) {
      var e = entries[i];
      (byName[e.n] = byName[e.n] || []).push(e);
    }
    // Rank order for ambiguous bare-name lookups.
    var preferKindOrder = ['m', 's', 'e', 'fp', 'fn', 'cn', 'f', 'ev'];
    var resolved = [];
    var resolvedNames = Object.create(null);
    for (var k = 0; k < keys.length; k++) {
      var key = keys[k];
      var match = null;
      var dot = key.indexOf('.');
      if (dot > 0) {
        var pname = key.slice(0, dot);
        var member = key.slice(dot + 1);
        var c = byName[member] || [];
        for (var ci = 0; ci < c.length; ci++) {
          if (c[ci].p === pname) { match = c[ci]; break; }
        }
      } else {
        var cands = byName[key] || [];
        for (var p = 0; p < preferKindOrder.length && !match; p++) {
          for (var ci2 = 0; ci2 < cands.length; ci2++) {
            if (cands[ci2].k === preferKindOrder[p]) { match = cands[ci2]; break; }
          }
        }
      }
      if (match) {
        resolved.push(match);
        resolvedNames[match.n] = true;
      }
    }
    return resolved.map(function (e) {
      var depth = (e.p && resolvedNames[e.p]) ? 1 : 0;
      return { entry: e, score: 0, depth: depth };
    });
  }

  function renderResults(ulEl, results, tokens, ctx, metaEl) {
    if (results.length === 0) {
      ulEl.innerHTML = '';
      metaEl.textContent = tokens.length === 0
        ? (ctx.entryCount ? ctx.entryCount + ' entries indexed' : '')
        : 'No matches';
      return;
    }
    var targetAttr = ctx.linkTarget && ctx.linkTarget !== '_self'
      ? ' target="' + escapeHtml(ctx.linkTarget) + '" rel="noopener"'
      : '';
    var html = '';
    for (var i = 0; i < results.length; i++) {
      var r = results[i];
      var e = r.entry;
      var kindMeta = KIND[e.k] || { label: e.k, cls: '' };
      // Every guide entry has kind 'g', so a chip reading "guide" on all of
      // them is a column of noise. The section is the one thing that differs.
      var kindLabel = (e.k === 'g' && e.p) ? e.p : kindMeta.label;
      var compact = compactName(e);
      // Pagefind hands us a pre-marked HTML excerpt; trust it verbatim.
      // Otherwise build a snippet from plain doc text and highlight() it.
      var snipHtml = e._html
        ? e._html
        : (e.d ? highlight(snippet(e.d, tokens), tokens) : '');
      var sigLine = e.s ? ('<code class="azs-sig">' + escapeHtml(e.s) + '</code>') : '';
      var depth = r.depth || 0;
      // Prose result: the sentence that matched is the answer, so it is on
      // the row, not behind a hover. A symbol result keeps its signature and
      // doc in the expanding block - the name alone already identifies it.
      var isProse = (e.k === 'g');
      var openSnip = (isProse && snipHtml && tokens.length)
        ? '<div class="azs-snippet">' + snipHtml + '</div>' : '';
      html += '<li class="azs-result" data-idx="' + i + '" data-depth="' + depth + '">'
        +   '<a href="' + escapeHtml(resolveHref(e, ctx)) + '"' + targetAttr + ' tabindex="0">'
        +     '<span class="azs-row">'
        +       '<span class="azs-kind ' + kindMeta.cls + '">' + kindLabel + '</span>'
        +       '<span class="azs-compact' + (isProse ? ' azs-compact-prose' : '') + '">'
        +         highlight(compact, tokens) + '</span>'
        +     '</span>'
        +     openSnip
        +     (isProse ? '' :
              '<div class="azs-expanded">'
        +       (sigLine ? '<div>' + sigLine + '</div>' : '')
        +       (snipHtml ? '<div class="azs-snippet">' + snipHtml + '</div>' : '')
        +     '</div>')
        +   '</a>'
        + '</li>';
    }
    ulEl.innerHTML = html;
    if (tokens.length === 0) {
      // Default state — these are suggestions, not search hits.
      metaEl.textContent = results.length + ' suggested for this page';
    } else {
      metaEl.textContent = results.length + (results.length === 50 ? '+ matches' : ' matches');
    }
  }

  function mount(opts) {
    if (!opts || !opts.source) throw new Error('AzulSearch.mount: source required');

    var hostSel = opts.mount || opts.el;
    var host = typeof hostSel === 'string' ? document.querySelector(hostSel) : hostSel;
    if (!host) throw new Error('AzulSearch.mount: mount element not found');

    // Inline mode: input lives in the document flow (no floating pill).
    // Caller opts in by passing `inline: true` or by providing a mount
    // element marked with `data-azs-inline` / `.azs-mount-inline`.
    var inline = !!opts.inline
      || host.hasAttribute && host.hasAttribute('data-azs-inline')
      || (host.classList && host.classList.contains('azs-mount-inline'));

    host.innerHTML = inline ? INLINE_TEMPLATE : FLOATING_TEMPLATE;
    var root = host.querySelector('.azul-search');
    var panel = host.querySelector('.azs-panel');
    var input = host.querySelector('.azs-input');
    var resultsEl = host.querySelector('.azs-results');
    var metaEl = host.querySelector('.azs-meta');
    var toggleBtn = host.querySelector('.azs-toggle');
    var closeBtn = host.querySelector('.azs-close');
    if (opts.placeholder && input) input.setAttribute('placeholder', opts.placeholder);
    if (opts.label && root && inline) {
      var label = root.querySelector('.azs-inline-icon');
      if (label) label.textContent = opts.label;
    }

    var ctx = {
      apiPageUrl: opts.apiPageUrl || '',
      pages: null,
      onApiPage: !!opts.onApiPage,
      // '_self' (default) | '_blank'. Guide pages set _blank so a click
      // doesn't yank the reader off the tutorial.
      linkTarget: opts.linkTarget || '_self',
      entryCount: 0,
    };

    var adapter = makeAdapter(opts.source);
    var loaded = null;
    var loading = null;
    var debounceTimer = 0;
    var defaults = Array.isArray(opts.defaults) ? opts.defaults.slice() : [];

    function ensureLoaded() {
      if (loaded) return Promise.resolve(loaded);
      if (loading) return loading;
      metaEl.textContent = 'Loading index…';
      loading = adapter.load().then(function (l) {
        loaded = l;
        ctx.entryCount = l.count || 0;
        // Adapter may know the canonical api page URL (auto-discovery
        // path); use it if the caller didn't override.
        if (l.apiPageUrl && !opts.apiPageUrl) ctx.apiPageUrl = l.apiPageUrl;
        ctx.pages = l.pages || null;
        metaEl.textContent = (l.count ? l.count + ' entries' : 'Ready');
        return l;
      }).catch(function (err) {
        metaEl.textContent = 'Failed to load index';
        if (window.console) console.error(err);
        loading = null;
        throw err;
      });
      return loading;
    }

    // Pick what to show given the current input. Empty + defaults
    // configured -> render the page's curated suggestions; otherwise run
    // the live search (or clear).
    function showState() {
      var q = input.value;
      if (q) {
        runQuery(q);
      } else if (defaults.length > 0) {
        runDefaults();
      } else {
        renderResults(resultsEl, [], [], ctx, metaEl);
      }
    }

    function runQuery(q) {
      ensureLoaded().then(function (l) {
        return l.search(q, { limit: 50 }).then(function (results) {
          if (input.value !== q) return; // outdated
          renderResults(resultsEl, results, tokenise(q), ctx, metaEl);
        });
      }, function () { /* error already shown in metaEl */ });
    }

    function runDefaults() {
      ensureLoaded().then(function (l) {
        // Defaults are looked up against the api index. Pagefind sources
        // don't expose `_index`, so this no-ops there.
        var idx = l && l._index;
        if (!idx) {
          renderResults(resultsEl, [], [], ctx, metaEl);
          return;
        }
        var resolved = resolveDefaults(idx, defaults);
        renderResults(resultsEl, resolved, [], ctx, metaEl);
      }, function () { /* error already shown in metaEl */ });
    }

    // `focusInput` defaults to true (user invoked the panel and wants to
    // type immediately). The auto-open path on guide pages with defaults
    // passes false so the page header keeps focus and the reader isn't
    // forced into the search box on landing.
    function open(focusInput) {
      if (focusInput === undefined) focusInput = true;
      root.dataset.state = 'open';
      if (focusInput) {
        // Defer focus so iOS Safari doesn't suppress the soft keyboard.
        setTimeout(function () { input.focus(); input.select(); }, 0);
      }
      ensureLoaded().then(function (l) {
        if (!input.value) showState();
      }, function () { /* ignore */ });
    }

    function close() {
      root.dataset.state = 'closed';
      input.blur();
    }

    if (toggleBtn) {
      toggleBtn.addEventListener('click', function () {
        if (root.dataset.state === 'open') close();
        else open();
      });
    }
    if (closeBtn) closeBtn.addEventListener('click', close);

    if (inline) {
      // Focus opens the dropdown; clicking outside closes it.
      input.addEventListener('focus', function () { open(false); });
      document.addEventListener('mousedown', function (ev) {
        if (root.dataset.state !== 'open') return;
        if (root.contains(ev.target)) return;
        close();
      });
    }

    input.addEventListener('input', function () {
      clearTimeout(debounceTimer);
      debounceTimer = setTimeout(showState, 70);
    });

    input.addEventListener('keydown', function (ev) {
      // From the input field, only ArrowDown drops into the result list
      // (Tab does it natively via the browser's focus order). Letter
      // navigation keys must NOT trigger here — the user is typing.
      if (ev.key === 'ArrowDown') {
        var first = resultsEl.querySelector('.azs-result a');
        if (first) { ev.preventDefault(); first.focus(); }
      } else if (ev.key === 'Enter') {
        var firstA = resultsEl.querySelector('.azs-result a');
        if (firstA) { ev.preventDefault(); firstA.click(); }
      } else if (ev.key === 'Escape') {
        ev.preventDefault();
        if (input.value) { input.value = ''; showState(); }
        else { close(); if (inline) input.blur(); }
      }
    });

    // Result-list navigation: arrows + WASD + HJKL alongside native Tab.
    // We intercept on the results UL via event delegation so any focused
    // anchor benefits, regardless of how it was reached.
    resultsEl.addEventListener('keydown', function (ev) {
      var items = resultsEl.querySelectorAll('.azs-result a');
      if (items.length === 0) return;
      var current = document.activeElement;
      var idx = -1;
      for (var i = 0; i < items.length; i++) {
        if (items[i] === current) { idx = i; break; }
      }
      var down = ev.key === 'ArrowDown' || ev.key === 'j' || ev.key === 's';
      var up = ev.key === 'ArrowUp' || ev.key === 'k' || ev.key === 'w';
      if (down) {
        ev.preventDefault();
        var next = items[Math.min(items.length - 1, idx + 1)];
        if (next) { next.focus(); next.scrollIntoView({ block: 'nearest' }); }
      } else if (up) {
        ev.preventDefault();
        if (idx <= 0) {
          input.focus(); input.select();
        } else {
          var prev = items[idx - 1];
          prev.focus();
          prev.scrollIntoView({ block: 'nearest' });
        }
      } else if (ev.key === 'Escape') {
        ev.preventDefault();
        close();
      }
      // Enter on a focused anchor uses the browser default (activate link).
    });

    // Click-outside on mobile (full-screen overlay): close when tapping
    // backdrop. Desktop panel doesn't have a backdrop.
    panel.addEventListener('click', function (ev) {
      if (ev.target === panel) close();
    });

    // Global hotkeys.
    var hotkey = opts.hotkey !== false;
    function onGlobalKey(ev) {
      // Esc closes the panel from anywhere when it's open — important
      // for the auto-open-with-defaults path where the user may not
      // have focused into the panel yet.
      if (ev.key === 'Escape' && root.dataset.state === 'open') {
        ev.preventDefault();
        close();
        return;
      }
      if (!hotkey) return;
      if (ev.target && /^(INPUT|TEXTAREA|SELECT)$/.test(ev.target.tagName)) return;
      if (ev.target && ev.target.isContentEditable) return;
      if (ev.key === '/' && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
        ev.preventDefault();
        if (inline) { input.focus(); input.select(); }
        else open();
      } else if ((ev.key === 'k' || ev.key === 'K') && (ev.ctrlKey || ev.metaKey)) {
        ev.preventDefault();
        if (inline) { input.focus(); input.select(); }
        else open();
      }
    }
    document.addEventListener('keydown', onGlobalKey);

    // Auto-open on desktop when the page ships curated defaults — that
    // way the suggestions are visible without a click. Mobile keeps the
    // toggle pill (full-screen overlay would be hostile on landing).
    if (defaults.length > 0 && !isMobile()) {
      open(false);
    }

    return {
      open: open,
      close: close,
      destroy: function () {
        document.removeEventListener('keydown', onGlobalKey);
        host.innerHTML = '';
      },
      search: function (q) { input.value = q; runQuery(); },
    };
  }

  // Auto-attach: create our own container appended to <body> if the page
  // didn't provide one.
  function attach(opts) {
    opts = opts || {};
    var host = document.createElement('div');
    host.className = 'azul-search-host';
    document.body.appendChild(host);
    return mount(Object.assign({}, opts, { mount: host }));
  }

  // ---------- public API -------------------------------------------------

  window.AzulSearch = {
    search: search,
    resolveDefaults: resolveDefaults,
    mount: mount,
    attach: attach,
  };
})();
