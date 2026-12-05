/* The language of the Storage SDK examples and the Copy buttons.
   The reader picks a language once, as on the UI Framework page: the picker keeps the choice. */
(function () {
  'use strict';
  var node = document.getElementById('sp-snippets');
  if (!node) return;
  var data;
  try { data = JSON.parse(node.textContent); } catch (e) { return; }
  var fallback = data.fallback || 'rust';

  function show(lang) {
    var used = data.langs[lang] ? lang : fallback;
    var rows = data.langs[used];
    for (var i = 0; i < data.ids.length; i++) {
      var code = document.getElementById('sp-code-' + data.ids[i]);
      if (code) code.textContent = rows[i];
    }
    var buttons = document.querySelectorAll('.sp-langbar button[data-lang]');
    for (var j = 0; j < buttons.length; j++) {
      var base = used.indexOf('cpp') === 0 ? 'cpp' : used;
      var on = buttons[j].getAttribute('data-lang') === base || buttons[j].getAttribute('data-lang') === used;
      buttons[j].setAttribute('aria-pressed', on ? 'true' : 'false');
    }
  }

  // The dropdown of the C++ standards has no visible label of its own.
  var standards = document.querySelectorAll('.sp-langbar select.dialect-select');
  for (var k = 0; k < standards.length; k++) {
    standards[k].setAttribute('aria-label', 'C++ standard');
  }

  if (window.AzulLangPicker) {
    window.AzulLangPicker.onChange(show);
    show(window.AzulLangPicker.getLang());
  } else {
    show(fallback);
  }

  var status = document.getElementById('sp-copy-status');
  function copyText(text) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(text);
    }
    return new Promise(function (resolve, reject) {
      var area = document.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', '');
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      var ok = false;
      try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
      document.body.removeChild(area);
      if (ok) resolve(); else reject(new Error('copy failed'));
    });
  }

  document.addEventListener('click', function (ev) {
    var btn = ev.target.closest ? ev.target.closest('.sp-copy') : null;
    if (!btn) return;
    var code = document.getElementById(btn.getAttribute('data-target'));
    if (!code) return;
    copyText(code.textContent).then(function () {
      btn.textContent = 'Copied';
      if (status) status.textContent = 'Copied';
      setTimeout(function () {
        btn.textContent = 'Copy';
        if (status) status.textContent = '';
      }, 1500);
    });
  });
})();
