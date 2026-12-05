/* The notify form of azul.rs.
 *
 * The page carries the markup and the texts. This file adds the behavior:
 *   - a button or link with data-notify="<product>" opens the popover form of the page,
 *   - every form.fl-notify-form sends its address to the Worker (data-endpoint) as JSON.
 * Without this file the link goes to /notify.html and the form there posts to the Worker. */
(function () {
  'use strict';
  if (window.__azulNotify) return;
  window.__azulNotify = true;

  var SENDING_TIMEOUT_MS = 10000;
  var EMAIL_SHAPE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
  var supportsPopover =
    typeof HTMLElement !== 'undefined' && typeof HTMLElement.prototype.showPopover === 'function';

  var pop = null;      // the popover element, when the page has one
  var trigger = null;  // the button that opened it, while it is open

  function now() { return window.performance && performance.now ? performance.now() : Date.now(); }

  // ---- one form ------------------------------------------------------------------------------

  function show(form, kind, text) {
    var status = form.querySelector('.fl-notify-status');
    var field = form.elements.email;
    status.textContent = text || '';
    if (text) status.setAttribute('data-state', kind); else status.removeAttribute('data-state');
    if (kind === 'invalid') {
      field.setAttribute('aria-invalid', 'true');
    } else {
      field.removeAttribute('aria-invalid');
    }
  }

  function resetClock(form) {
    form.notifyStart = now();
    form.notifyTouched = false;
  }

  function setupForm(form) {
    if (form.getAttribute('data-ready')) return;
    form.setAttribute('data-ready', '1');
    form.noValidate = true;  // the messages below replace the bubbles of the browser
    resetClock(form);
    form.addEventListener('focusin', function () {
      if (!form.notifyTouched) { form.notifyTouched = true; form.notifyStart = now(); }
    });
    form.elements.email.addEventListener('input', function () {
      if (form.elements.email.getAttribute('aria-invalid')) show(form, '', '');
    });
    form.addEventListener('submit', function (event) {
      event.preventDefault();
      send(form);
    });
    preselect(form);
  }

  // The page /notify.html lists the products. ?product=<slug> picks one.
  function preselect(form) {
    var select = form.elements.product;
    if (!select || select.tagName !== 'SELECT') return;
    var wanted = new URLSearchParams(window.location.search).get('product');
    if (!wanted) return;
    for (var i = 0; i < select.options.length; i++) {
      if (select.options[i].value === wanted) { select.value = wanted; return; }
    }
  }

  function send(form) {
    if (form.getAttribute('aria-busy') === 'true') return;
    var field = form.elements.email;
    var address = field.value.trim();
    if (address.length > 254 || !EMAIL_SHAPE.test(address)) {
      show(form, 'invalid', form.getAttribute('data-msg-invalid'));
      field.focus();
      return;
    }
    var endpoint = form.getAttribute('data-endpoint');
    if (!endpoint) {
      show(form, 'error', form.getAttribute('data-msg-failed'));
      return;
    }

    var button = form.querySelector('button[type="submit"]');
    form.setAttribute('aria-busy', 'true');
    button.disabled = true;
    show(form, '', '');

    var controller = new AbortController();
    var timer = setTimeout(function () { controller.abort(); }, SENDING_TIMEOUT_MS);
    var body = {
      email: address,
      product: form.elements.product.value,
      consent: form.elements.consent.value,
      fill_ms: Math.round(now() - form.notifyStart),
      website: form.elements.website.value
    };

    fetch(endpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      credentials: 'omit',
      cache: 'no-store',
      signal: controller.signal
    }).then(function (response) {
      if (response.ok) {
        field.value = '';
        show(form, 'ok', form.getAttribute('data-msg-sent'));
        return;
      }
      return response.json().then(function (answer) { return answer && answer.error; }, function () { return ''; })
        .then(function (code) {
          if (code === 'invalid_email') {
            show(form, 'invalid', form.getAttribute('data-msg-invalid'));
          } else {
            show(form, 'error', form.getAttribute('data-msg-failed'));
          }
        });
    }).catch(function () {
      show(form, 'error', form.getAttribute('data-msg-failed'));
    }).then(function () {
      clearTimeout(timer);
      form.removeAttribute('aria-busy');
      button.disabled = false;
    });
  }

  // ---- the popover ---------------------------------------------------------------------------

  function isOpen() { return !!pop && !pop.hidden; }

  function place() {
    if (!isOpen() || !trigger) return;
    if (trigger.getClientRects().length === 0) { close(false); return; }  // the banner was dismissed
    var anchor = trigger.getBoundingClientRect();
    var width = pop.offsetWidth;
    var edge = 12;
    var room = document.documentElement.clientWidth;
    var left = Math.min(Math.max(anchor.left, edge), Math.max(edge, room - width - edge));
    pop.style.left = left + 'px';
    pop.style.top = Math.round(anchor.bottom + 8) + 'px';
  }

  function open(button) {
    var form = pop.querySelector('form');
    trigger = button;
    form.elements.product.value = button.getAttribute('data-notify');
    show(form, '', '');
    resetClock(form);
    pop.hidden = false;
    if (supportsPopover) { try { pop.showPopover(); } catch (e) { /* already open */ } }
    button.setAttribute('aria-expanded', 'true');
    place();
    form.elements.email.focus({ preventScroll: true });
  }

  function close(returnFocus) {
    if (!isOpen()) return;
    if (supportsPopover) { try { pop.hidePopover(); } catch (e) { /* already closed */ } }
    pop.hidden = true;
    var was = trigger;
    trigger = null;
    if (was) {
      was.setAttribute('aria-expanded', 'false');
      if (returnFocus) was.focus();
    }
  }

  function setupTrigger(button) {
    button.setAttribute('aria-haspopup', 'dialog');
    button.setAttribute('aria-expanded', 'false');
    button.setAttribute('aria-controls', pop.id);
    button.addEventListener('click', function (event) {
      event.preventDefault();
      if (isOpen() && trigger === button) { close(true); } else { close(false); open(button); }
    });
  }

  // Tab past the last field, or back from the first, leaves the popover. The popover can sit far from
  // the button in the page, so focus goes back to the button and the next Tab continues from there.
  function leavesPopover(event) {
    var fields = pop.querySelectorAll('input:not([tabindex="-1"]):not([type="hidden"]), select, button:not([disabled])');
    var edge = event.shiftKey ? fields[0] : fields[fields.length - 1];
    return document.activeElement === edge;
  }

  function setupPopover() {
    document.addEventListener('keydown', function (event) {
      if (!isOpen()) return;
      if (event.key === 'Escape') { event.preventDefault(); close(true); }
      else if (event.key === 'Tab' && pop.contains(event.target) && leavesPopover(event)) {
        event.preventDefault();
        close(true);
      }
    });
    document.addEventListener('pointerdown', function (event) {
      if (!isOpen()) return;
      if (pop.contains(event.target) || (trigger && trigger.contains(event.target))) return;
      close(false);
    }, true);
    document.addEventListener('focusin', function (event) {
      if (!isOpen()) return;
      if (pop.contains(event.target) || (trigger && trigger.contains(event.target))) return;
      close(false);
    });
    window.addEventListener('resize', place);
    window.addEventListener('scroll', place, { passive: true, capture: true });
  }

  // ---- start ---------------------------------------------------------------------------------

  function start() {
    var forms = document.querySelectorAll('form.fl-notify-form');
    for (var i = 0; i < forms.length; i++) setupForm(forms[i]);
    pop = document.getElementById('notify-pop');
    if (!pop) return;  // no popover on this page: the links keep their address
    var triggers = document.querySelectorAll('[data-notify]');
    for (var j = 0; j < triggers.length; j++) setupTrigger(triggers[j]);
    setupPopover();
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();
