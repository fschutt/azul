  // The Copy buttons of the site, written once in the footer of every page (docgen::azlin_footer).
  (function () {
    'use strict';
    /* i18n:begin */
    function azT(key, english) { var i = window.AzulI18n; return i && i.t ? i.t(key, english) : english; }
    /* i18n:end */
    function write(text, done) {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(done, function () {});
        return;
      }
      try { // a page that is not secure has no async clipboard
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
    // "Copied!" for a moment, then the label from before the first click.
    function flash(button) {
      if (!button) return;
      var held = button._azCopy;
      if (held) clearTimeout(held.timer);
      else held = button._azCopy = { label: button.textContent, timer: 0 };
      button.textContent = azT('shell-copied', 'Copied!');
      held.timer = setTimeout(function () {
        button.textContent = held.label;
        button._azCopy = null;
      }, 1500);
    }
    function copy(text, button) {
      write(text, function () { flash(button); });
    }
    window.AzulCopy = { copy: copy };
    // The Copy button of a code block goes into a wrapper AROUND the pre, not inside it:
    // a child of a scrolling box scrolls with the code and rode off to the right.
    // Every code block of a text has one, whichever wrapper holds the text: the docs, the copy of an app or a tool, a README.
    var BLOCKS = ['.docs-content pre', '.app-copy pre', '.app-readme pre'];
    document.addEventListener('DOMContentLoaded', function () {
      BLOCKS.forEach(function (selector) {
        document.querySelectorAll(selector).forEach(wrapBlock);
      });
    });
    function wrapBlock(pre) {
      // a block in two of the wrappers (the docs of an app) has its button already
      if (pre.parentNode.className === 'docs-pre') return;
      var wrap = document.createElement('div');
      wrap.className = 'docs-pre';
      pre.parentNode.insertBefore(wrap, pre);
      wrap.appendChild(pre);
      var btn = document.createElement('button');
      btn.className = 'docs-copy-btn';
      btn.type = 'button';
      btn.textContent = azT('shell-copy', 'Copy');
      btn.addEventListener('click', function () {
        var code = pre.querySelector('code');
        copy((code || pre).innerText, btn);
      });
      wrap.appendChild(btn);
    }
    // A button that carries its text in data-copy: the printed commands of the product pages.
    document.addEventListener('click', function (e) {
      var b = e.target.closest ? e.target.closest('[data-copy]') : null;
      if (b) copy(b.getAttribute('data-copy'), b);
    });
  })();
