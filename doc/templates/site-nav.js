// The behavior of the navigation. It drives the flyover cards under the tabs, the drawer of the
// logo orb and the dismiss button of the beta banner. The markup comes from docgen::site_nav.
// Without this file every tab is a plain link, and the flyover opens on hover and on focus
// through CSS alone.
//
// A flyover opens
//   - on hover, after a short pause, so a pointer crossing the strip does not flash the cards;
//   - on keyboard focus of its tab, and on ArrowDown or ArrowUp from the tab;
//   - on the first tap on a touch screen. The second tap follows the link.
// It closes on Escape, when focus leaves it, when the pointer has left it for a moment and on a
// press outside. Arrow keys move between the links. Home and End jump to the first and the last.
(function () {
  'use strict';
  var root = document.documentElement;
  var nav = document.querySelector('.navbar');
  if (!nav) return;
  root.classList.add('has-nav-js');

  var OPEN_DELAY = 90;   // ms before a hovered tab opens its card
  var CLOSE_DELAY = 200; // ms before a card closes when the pointer has left it
  var items = Array.prototype.slice.call(nav.querySelectorAll('.nav-item'));
  var open = null;
  var timer = 0;
  var pointer = 'mouse';
  var quiet = false; // true while the script moves the focus itself

  function keyboardFocus(el) {
    try { return el.matches(':focus-visible'); } catch (e) { return true; }
  }

  function tabOf(item) { return item.querySelector('.fl-tab'); }
  function linksOf(item) {
    return Array.prototype.slice.call(item.querySelectorAll('.fl-fly a'));
  }

  // Put the card under its tab. It stays inside the strip, so a tab near the right edge does not
  // push its card off the screen. Without script the card sits at the left of the strip.
  function place(item) {
    var fly = item.querySelector('.fl-fly');
    var box = nav.querySelector('.container');
    if (!fly || !box) return;
    var t = tabOf(item).getBoundingClientRect();
    var c = box.getBoundingClientRect();
    var most = c.width - fly.offsetWidth - 10;
    fly.style.left = Math.max(10, Math.min(t.left - c.left - 14, most)) + 'px';
  }

  function show(item) {
    window.clearTimeout(timer);
    if (open === item) return;
    if (open) hide(open);
    open = item;
    place(item);
    item.setAttribute('data-open', '');
    tabOf(item).setAttribute('aria-expanded', 'true');
  }

  function hide(item) {
    window.clearTimeout(timer);
    item.removeAttribute('data-open');
    tabOf(item).setAttribute('aria-expanded', 'false');
    if (open === item) open = null;
  }

  function later(fn, ms) {
    window.clearTimeout(timer);
    timer = window.setTimeout(fn, ms);
  }

  items.forEach(function (item, index) {
    var tab = tabOf(item);

    item.addEventListener('pointerenter', function (e) {
      if (e.pointerType !== 'mouse') return;
      if (open) show(item);                       // moving between tabs: no pause
      else later(function () { show(item); }, OPEN_DELAY);
    });
    item.addEventListener('pointerleave', function (e) {
      if (e.pointerType !== 'mouse') return;
      if (open === item) later(function () { hide(item); }, CLOSE_DELAY);
      else window.clearTimeout(timer);
    });

    // Keyboard focus opens the card. A focus that came from a click does not.
    tab.addEventListener('focus', function () {
      if (!quiet && keyboardFocus(tab)) show(item);
    });
    item.addEventListener('focusout', function (e) {
      if (!e.relatedTarget || !item.contains(e.relatedTarget)) hide(item);
    });

    // A tap opens the card first. The second tap on the tab follows its link. A click with no
    // pointer behind it (detail 0) comes from the keyboard and always follows the link.
    tab.addEventListener('click', function (e) {
      if (e.detail !== 0 && pointer !== 'mouse' && open !== item) {
        e.preventDefault();
        show(item);
      }
    });

    item.addEventListener('keydown', function (e) {
      var inFly = e.target !== tab;
      var links = linksOf(item);
      var at = links.indexOf(e.target);
      var key = e.key;
      if (key === 'Escape') {
        if (open === item) {
          hide(item);
          quiet = true;
          tab.focus();
          quiet = false;
          e.preventDefault();
        }
      } else if (!inFly && (key === 'ArrowDown' || key === 'ArrowUp')) {
        show(item);
        if (links.length) links[key === 'ArrowDown' ? 0 : links.length - 1].focus();
        e.preventDefault();
      } else if (!inFly && (key === 'ArrowRight' || key === 'ArrowLeft')) {
        var next = items[index + (key === 'ArrowRight' ? 1 : -1)];
        if (next) { tabOf(next).focus(); e.preventDefault(); }
      } else if (inFly && key === 'ArrowDown') {
        if (at < links.length - 1) links[at + 1].focus();
        e.preventDefault();
      } else if (inFly && key === 'ArrowUp') {
        (at > 0 ? links[at - 1] : tab).focus();
        e.preventDefault();
      } else if (inFly && (key === 'Home' || key === 'End')) {
        links[key === 'Home' ? 0 : links.length - 1].focus();
        e.preventDefault();
      } else if (inFly && (key === 'ArrowRight' || key === 'ArrowLeft')) {
        // across the columns: to the first link of the next or the previous group
        var group = e.target.closest('.fl-fly-group');
        var step = key === 'ArrowRight' ? 'nextElementSibling' : 'previousElementSibling';
        var sibling = group && group[step];
        var target = sibling && sibling.querySelector('a');
        if (target) { target.focus(); e.preventDefault(); }
      }
    });
  });

  // The kind of pointer that pressed last. A mouse follows a link at once. A finger or a pen opens
  // the card first.
  document.addEventListener('pointerdown', function (e) {
    pointer = e.pointerType || 'mouse';
    if (open && !open.contains(e.target)) hide(open);
  }, true);

  // Escape closes what hover opened, wherever the focus is. A card that opened under the pointer
  // has to be dismissible without moving the pointer or the focus (WCAG 1.4.13). The keys inside
  // a card are handled above, and they have closed it by the time this runs.
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && open) hide(open);
  });

  // The drawer of the orb closes on Escape and gives the focus back to the orb.
  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Escape' || !document.body.classList.contains('nav-open')) return;
    document.body.classList.remove('nav-open');
    var orb = nav.querySelector('.fl-orb-menu');
    if (orb) { orb.setAttribute('aria-expanded', 'false'); orb.focus(); }
  });

  // A page that comes back from the history shows no open card.
  window.addEventListener('pageshow', function () { if (open) hide(open); });

  // ---- the beta banner ---------------------------------------------------------------------------
  // The close button hides the bar and remembers it per product. Storage may be blocked: then the bar
  // still closes, and it shows again on the next page.
  var calm = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  Array.prototype.forEach.call(document.querySelectorAll('.fl-beta'), function (bar) {
    var button = bar.querySelector('.fl-beta-x');
    if (!button) return;
    button.addEventListener('click', function () {
      try { window.localStorage.setItem('azul-beta-' + bar.getAttribute('data-beta'), '1'); } catch (e) { /* blocked */ }
      var done = function () { bar.hidden = true; };
      // The bar lies over the top of the page, so closing it moves nothing. Keyboard focus goes to the
      // page, where it would otherwise be lost with the button.
      var main = document.getElementById('main-content');
      if (main) { main.setAttribute('tabindex', '-1'); main.focus({ preventScroll: true }); }
      if (calm) { done(); return; }
      bar.classList.add('is-closing');
      bar.addEventListener('transitionend', done, { once: true });
      window.setTimeout(done, 400);
    });
  });
})();
