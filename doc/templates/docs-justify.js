/* docs-justify.js: Knuth-Plass line breaking and hyphenation for the long texts of the site (blog posts, guide pages).

   The browser cannot do what TeX does: `text-wrap: pretty` only repairs the last lines. This loads tex-linebreak
   (MIT, Robert Knight) and its English hyphenation patterns and sets every paragraph and list item of `.docs-content`
   with them. Without the script, or while it loads, the CSS justification of flora.css stays: same look, plainer
   breaks. The paragraph with the initial (`p.dropcap-kanzlei`) is left to CSS, because the library cannot flow text round a floated initial.
   The API reference (`#api`) is a listing of names and signatures; only its documentation paragraphs (`p.doc`)
   and their lists are prose. A page without `.docs-content` does nothing. */
(function () {
    'use strict';
    if (!document.querySelector('.docs-content')) {
        return;
    }
    function load(src) {
        return new Promise(function (ok, fail) {
            var s = document.createElement('script');
            s.src = src;
            s.onload = ok;
            s.onerror = fail;
            document.head.appendChild(s);
        });
    }
    function start() {
        var lib = window.texLineBreak_lib;
        var patterns = window['texLineBreak_hyphens_en-us'];
        if (!lib || !patterns) {
            return;
        }
        var hyphenator = lib.createHyphenator(patterns);
        var list = [];
        function pick() {
            return Array.prototype.slice.call(document.querySelectorAll('.docs-content p, .docs-content li')).filter(function (e) {
                return !e.closest('pre, table, .docs-guide-footer')
                    && !e.matches('p.dropcap-kanzlei')
                    && !(e.closest('#api') && !e.matches('p.doc, .doc-list li'))
                    && !e.querySelector('ul, ol, pre, img')
                    && e.getBoundingClientRect().width > 200;
            });
        }
        function run() {
            list = pick();
            try {
                lib.justifyContent(list, hyphenator);
                document.documentElement.setAttribute('data-kp', 'on');
            } catch (x) {
                console.log('tex-linebreak', x);
            }
        }
        function redo() {
            try {
                lib.unjustifyContent(list);
            } catch (x) {
                /* nothing was justified yet */
            }
            run();
        }
        (document.fonts && document.fonts.ready ? document.fonts.ready : Promise.resolve()).then(run);
        var timer;
        window.addEventListener('resize', function () {
            clearTimeout(timer);
            timer = setTimeout(redo, 200);
        });
    }
    Promise.all([load('/ui/vendor/tex-linebreak.js'), load('/ui/vendor/hyphens_en-us.js')]).then(start, function () {});
})();
