/* The pictures of a page, large, one beside the other.
 *
 * The build gives every picture of a page a link to its file (docgen/pictures.rs): `a.pic`, the picture in it and the mark that
 * says it can be made larger. Without this script the link opens the file. With it a press opens all pictures of the page in one
 * row that is scrolled sideways, at the one that was pressed. On a phone a picture is as high as the screen, so a wide one is
 * read by scrolling through it. The files are the ones the page shows a part of, and they are asked for when the row opens.
 *
 * Keys: left and right, Home and End, Escape. The caption is the alternative text of the picture.
 */
(function () {
  'use strict';

  /* i18n:begin */
  function azT(key, english) { var i = window.AzulI18n; return i && i.t ? i.t(key, english) : english; }
  /* i18n:end */

  if (typeof HTMLDialogElement !== 'function') return;

  var box = null;
  var row, count, caption, before, after, close;
  var items = [];
  var now = 0;
  var opener = null;

  function make(tag, name, parent) {
    var el = document.createElement(tag);
    el.className = name;
    parent.appendChild(el);
    return el;
  }

  function button(name, parent, press) {
    var el = make('button', 'gal-button ' + name, parent);
    el.type = 'button';
    el.addEventListener('click', press);
    return el;
  }

  function build() {
    box = document.createElement('dialog');
    box.className = 'gal';
    var bar = make('div', 'gal-bar', box);
    count = make('span', 'gal-count', bar);
    caption = make('p', 'gal-caption', bar);
    caption.setAttribute('aria-live', 'polite');
    before = button('gal-before', bar, function () { go(now - 1, true); });
    after = button('gal-after', bar, function () { go(now + 1, true); });
    close = button('gal-close', bar, function () { box.close(); });
    row = make('div', 'gal-row', box);
    var waits = false;
    row.addEventListener('scroll', function () {
      if (waits) return;
      waits = true;
      requestAnimationFrame(function () { waits = false; look(); });
    });
    // A press on a picture shows it in its full size and back; a press beside it closes the row.
    row.addEventListener('click', function (e) {
      if (e.target.tagName !== 'IMG') { box.close(); return; }
      box.classList.toggle('gal-big');
      go(now, false);
    });
    box.addEventListener('close', function () {
      row.textContent = '';
      items = [];
      if (opener) opener.focus({ preventScroll: true });
      opener = null;
    });
    document.body.appendChild(box);
  }

  function setWord(button, word) {
    button.setAttribute('aria-label', word);
    button.title = word;
  }

  // The words are set each time the row opens: the reader may have changed the language.
  function name() {
    box.setAttribute('aria-label', azT('shell-gallery', 'Pictures'));
    setWord(before, azT('shell-previous', 'Previous'));
    setWord(after, azT('shell-next', 'Next'));
    setWord(close, azT('shell-close', 'Close'));
  }

  // The pictures a reader sees on the page, each file once. The dark twin of a light picture is not among them.
  function pictures() {
    var list = [];
    document.querySelectorAll('a.pic').forEach(function (link) {
      var img = link.querySelector('img');
      if (!img || !link.getClientRects().length) return;
      if (list.some(function (known) { return known.src === img.src; })) return;
      list.push(img);
    });
    return list;
  }

  // Where picture `i` begins: in the middle of the screen when it fits, else at its left edge or `part` of its width further in.
  function place(i, part) {
    var el = items[i];
    var room = row.clientWidth - el.offsetWidth;
    return room > 0 ? el.offsetLeft - room / 2 : el.offsetLeft - 12 + (part || 0) * el.offsetWidth;
  }

  function go(i, smooth, part) {
    i = Math.max(0, Math.min(items.length - 1, i));
    var still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    row.scrollTo({ left: place(i, part), behavior: smooth && !still ? 'smooth' : 'instant' });
    tell(i);
  }

  function tell(i) {
    now = i;
    count.textContent = (i + 1) + ' / ' + items.length;
    var words = items[i].firstChild.alt;
    if (caption.textContent !== words) caption.textContent = words;
    before.disabled = i === 0;
    after.disabled = i === items.length - 1;
  }

  // The picture in the middle of the screen is the one the caption speaks of. At the two ends it is the first or the last.
  function look() {
    if (!items.length) return;
    var middle = row.scrollLeft + row.clientWidth / 2;
    var best = 0;
    items.forEach(function (el, i) { if (el.offsetLeft <= middle) best = i; });
    if (row.scrollLeft <= 1) best = 0;
    if (row.scrollLeft >= row.scrollWidth - row.clientWidth - 1) best = items.length - 1;
    if (best !== now) tell(best);
  }

  function open(link) {
    if (!box) build();
    var pressed = link.querySelector('img');
    var list = pictures();
    var at = 0;
    list.forEach(function (img, i) { if (img.src === pressed.src) at = i; });
    // the part of the picture the page shows: the row begins there
    var seen = link.getBoundingClientRect();
    var whole = pressed.getBoundingClientRect();
    var part = whole.width ? Math.max(0, (seen.left - whole.left) / whole.width) : 0;
    opener = link;
    name();
    box.classList.remove('gal-big');
    row.textContent = '';
    items = list.map(function (img) {
      var figure = make('figure', 'gal-item', row);
      var large = document.createElement('img');
      large.alt = img.alt;
      large.width = img.getAttribute('width');
      large.height = img.getAttribute('height');
      large.style.setProperty('--h', img.getAttribute('height'));
      large.loading = 'lazy';
      large.decoding = 'async';
      large.src = img.src;
      figure.appendChild(large);
      return figure;
    });
    box.showModal();
    go(at, false, part);
  }

  document.addEventListener('click', function (e) {
    if (e.defaultPrevented || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
    var link = e.target.closest ? e.target.closest('a.pic') : null;
    if (!link) return;
    e.preventDefault();
    open(link);
  });

  // While the row is open the keys are its own: the search panel of the page would take Escape for itself, and `/` opens it.
  document.addEventListener('keydown', function (e) {
    if (!box || !box.open) return;
    e.stopPropagation();
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    var to = { ArrowRight: now + 1, ArrowLeft: now - 1, Home: 0, End: items.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    go(to, true);
  }, true);
})();
