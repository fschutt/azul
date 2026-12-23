    var currentLang = window.AzulLangPicker ? AzulLangPicker.getLang() : 'rust';
    var currentCppVersion = window.AzulLangPicker ? AzulLangPicker.getCppVersion() : 'cpp23';
    var detectedOS = detectOS();
    // The chosen install route per language group, by variant id
    // (e.g. {c: 'linux-apt', python: 'windows-pip'}).
    var currentVariant = {};

    (function() {
      var savedVariants = localStorage.getItem('azul-install-variants');
      if (savedVariants) {
        try { currentVariant = JSON.parse(savedVariants); } catch(e) {}
      }
    })();

    function detectOS() {
      var platform = (window.navigator?.userAgentData?.platform || window.navigator.platform || '').toLowerCase();
      if (platform.indexOf('mac') !== -1) return 'macos';
      if (platform.indexOf('win') !== -1) return 'windows';
      return 'linux';
    }

    if (window.AzulLangPicker) {
      AzulLangPicker.onChange(function(lang, cppVer) {
        currentLang = lang;
        currentCppVersion = cppVer;
        updateAllUI();
      });
    }

    function selectInstallVariant(id) {
      currentVariant[getBaseLang(currentLang)] = id;
      localStorage.setItem('azul-install-variants', JSON.stringify(currentVariant));
      updateAllUI();
    }

    // Get the base language group (e.g., cpp23 -> cpp, rust -> rust)
    function getBaseLang(lang) {
      var langConfig = installationConfig.languages[lang];
      if (langConfig && langConfig.dialectOf) {
        return langConfig.dialectOf;
      }
      return lang;
    }

    // Check if a language is a dialect (variant) of another language group
    function isDialect(lang) {
      var langConfig = installationConfig.languages[lang];
      return langConfig && langConfig.dialectOf;
    }

    // Get the current dialect variant for a dialect group
    function getCurrentDialectVariant(dialectGroup) {
      if (dialectGroup === 'cpp') return currentCppVersion;
      return dialectGroup; // fallback
    }

    // The documented routes of a language (a dialect such as cpp23 carries
    // its own list, with the same ids as its siblings).
    function getVariants(lang) {
      var langConfig = installationConfig.languages[lang];
      return (langConfig && langConfig.install) || [];
    }

    // The route to show: the remembered choice if this language has it,
    // else the first route that applies to the visitor's OS, else the first.
    function getVariant(lang) {
      var variants = getVariants(lang);
      if (variants.length === 0) return null;
      var wanted = currentVariant[getBaseLang(lang)];
      for (var i = 0; i < variants.length; i++) {
        if (variants[i].id === wanted) return variants[i];
      }
      for (var j = 0; j < variants.length; j++) {
        if (variants[j].os.indexOf(detectedOS) !== -1) return variants[j];
      }
      return variants[0];
    }

    // The OS whose screenshot to show: the selected route's, when it is
    // specific to one OS; otherwise the visitor's.
    function screenshotOS() {
      var v = getVariant(currentLang);
      if (v && v.os.length === 1) return v.os[0];
      return detectedOS;
    }

    // Get dialect variants for a dialect group (from dialects config)
    function getDialectVariants(dialectGroup) {
      var dialect = installationConfig.dialects[dialectGroup];
      if (!dialect) return {};
      return dialect.variants;
    }

    function updateAllUI() {
      document.querySelectorAll('select.cpp-version').forEach(function(sel) {
        // Hide these - dialect is now selected via the tab dropdown
        sel.style.display = 'none';
      });

      // The install-route dropdown: one option per documented route of the
      // current language; hidden when there is only one.
      var variants = getVariants(currentLang);
      var chosen = getVariant(currentLang);
      document.querySelectorAll('select.install-select').forEach(function(sel) {
        if (variants.length <= 1) {
          sel.style.display = 'none';
          return;
        }
        sel.style.display = 'inline-block';
        sel.innerHTML = variants.map(function(v) {
          return '<option value="' + escHtml(v.id) + '">' + escHtml(v.label) + '</option>';
        }).join('');
        sel.value = chosen.id;
      });

      // Update the install commands of every example block (/ui and the product pages)
      document.querySelectorAll('.install-commands').forEach(updateInstallCommands);

      // Update example code
      Object.keys(examples).forEach(updateExampleCode);

      // Update images
      updateImages();
    }

    // The Copy button carries the command in a double-quoted onclick
    // attribute: JS-escape it (quotes, backslashes, newlines) and THEN
    // HTML-escape it, or a `"` inside the command ends the attribute.
    function updateInstallCommands(container) {
      // For installation, use the actual language key (e.g., cpp23 for specific install steps)
      var langConfig = installationConfig.languages[currentLang];

      if (!langConfig) {
        container.innerHTML = '<div class="install-step"><span class="command">Select a language</span></div>';
        return;
      }

      var variant = getVariant(currentLang);
      var steps = variant ? variant.steps : null;

      if (!steps || steps.length === 0) {
        container.innerHTML = '';
        return;
      }

      var html = '';
      steps.forEach(function(step) {
        if (step.type === 'command') {
          html += '<div class="install-step">' +
            '<span class="command">' + escHtml(step.content) + '</span>' +
            '<button class="copy-btn" data-i18n="shell-copy" onclick="copyText(\'' + escHtml(escJs(step.content)) + '\')">' + copyLabel() + '</button>' +
            '</div>';
        } else if (step.type === 'code') {
          html += '<div class="install-step">' +
            '<pre style="margin:0;flex:1;">' + escHtml(step.content) + '</pre>' +
            '<button class="copy-btn" data-i18n="shell-copy" onclick="copyText(\'' + escHtml(escJs(step.content)) + '\')">' + copyLabel() + '</button>' +
            '</div>';
        } else if (step.type === 'text') {
          html += '<div class="install-step"><span class="command note" style="color:#888;">' + escHtml(step.content) + '</span></div>';
        }
      });

      container.innerHTML = html;
    }

    // The word on a Copy button. The buttons are made anew with each choice, so they ask for the word of the page's language.
    function copyLabel() {
      var i = window.AzulI18n;
      return i && i.t ? i.t('shell-copy', 'Copy') : 'Copy';
    }

    function updateExampleCode(id) {
      var ex = examples[id];
      if (!ex) return;

      var code = ex['code_' + currentLang];
      // For dialect variants, try the specific variant first, then fallback
      if (!code && isDialect(currentLang)) {
        code = ex['code_' + currentCppVersion] || ex['code_cpp23'] || '';
      }
      if (!code) code = '';

      // Map language to Prism language class
      var prismLang = currentLang;
      if (currentLang.startsWith('cpp')) prismLang = 'cpp';
      if (currentLang === 'c') prismLang = 'c';
      if (currentLang === 'python') prismLang = 'python';
      if (currentLang === 'rust') prismLang = 'rust';
      if (currentLang === 'node') prismLang = 'javascript';

      var el = document.getElementById('example-code-' + id);
      if (el) {
        var codeEl = document.createElement('code');
        codeEl.className = 'language-' + prismLang;
        codeEl.textContent = code;

        var preEl = document.createElement('pre');
        preEl.appendChild(codeEl);

        el.innerHTML = '';
        el.appendChild(preEl);
        // A language without a program shows the empty frame: no Copy button, no text.
        el.classList.toggle('is-empty', !code);
        if (code) {
          el.insertAdjacentHTML('beforeend', '<button class="copy-btn" data-i18n="shell-copy" onclick="copyExampleCode(\'' + id + '\')">' + copyLabel() + '</button>');
        }

        // Apply Prism highlighting
        if (typeof Prism !== 'undefined') {
          Prism.highlightElement(codeEl);
        }
      }
    }

    function updateImages() {
      document.querySelectorAll('.showcase').forEach(function(img) { img.style.display = 'none'; });
      var os = screenshotOS();
      var cls = os === 'macos' ? 'mac' : os;
      document.querySelectorAll('.showcase.' + cls).forEach(function(img) { img.style.display = 'block'; });
    }

    // The Copy buttons call the one copy function of the site (copy-button.js, in the
    // footer of every page). The button that says "Copied!" is the one that was clicked.
    function clickedButton() {
      var target = typeof event !== 'undefined' && event ? event.target : null;
      return target && target.tagName === 'BUTTON' ? target : null;
    }
    function copyText(t) {
      window.AzulCopy.copy(t, clickedButton());
    }

    function copyExampleCode(id) {
      var ex = examples[id];
      if (!ex) return;
      var code = ex['code_' + currentLang];
      if (!code && isDialect(currentLang)) {
        code = ex['code_' + currentCppVersion] || ex['code_cpp23'] || '';
      }
      if (code) window.AzulCopy.copy(code, clickedButton());
    }

    function escHtml(t) {
      return t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
    }

    function escJs(t) {
      return t.replace(/\\/g, '\\\\').replace(/'/g, "\\'").replace(/\n/g, "\\n").replace(/\r/g, "");
    }

    document.addEventListener("DOMContentLoaded", updateAllUI);
