<?php
/**
 * Plugin Name: Azl Live
 * Description: Lists that the visitor's browser reads from the database through the proxy: [azl_latest] and [azl_search].
 * License: GPL-2.0-or-later
 * License URI: https://www.gnu.org/licenses/gpl-2.0.html
 */

if (!defined('ABSPATH')) {
    exit;
}

// The browser asks the proxy for an approved statement by its handle; no PHP runs for it. The handles are in the list of statements of
// this version (azproxy relay add wrote it), under the names latest and search. A site without a database behind the proxy, or without
// these statements, shows the search form and the list of WordPress instead.
function azl_live_handle(string $name): string
{
    static $handles = null;
    if ($handles === null) {
        $handles = [];
        $file = ABSPATH . '_azl/statements.toml';
        $text = is_readable($file) ? (string) file_get_contents($file) : '';
        foreach (array_slice(explode('[[stmt]]', $text), 1) as $row) {
            if (preg_match('/^handle = "([A-Za-z0-9]+)"$/m', $row, $handle) && preg_match('/^name = "([A-Za-z0-9_-]+)"$/m', $row, $named)) {
                $handles[$named[1]] = $handle[1];
            }
        }
    }
    return (string) getenv('AZL_CLIENT_JS') === '' ? '' : ($handles[$name] ?? '');
}

function azl_live_script(): void
{
    static $done = false;
    if ($done) {
        return;
    }
    $done = true;
    wp_enqueue_script('azl-client', home_url((string) getenv('AZL_CLIENT_JS')), [], null, ['in_footer' => true]);
    wp_add_inline_script('azl-client', <<<'JS'
(function () {
  function show(list, args) {
    var turn = list.azlTurn = (list.azlTurn || 0) + 1;
    return window.azl.sql(list.dataset.azl, args).then(function (answer) {
      if (turn !== list.azlTurn) { return; }
      list.replaceChildren.apply(list, answer.objects().map(function (post) {
        var item = document.createElement('li'), link = document.createElement('a');
        link.href = '/?p=' + encodeURIComponent(post.ID);
        link.textContent = post.post_title;
        item.appendChild(link);
        return item;
      }));
      list.dataset.state = 'ready';
    }).catch(function (error) { list.dataset.state = 'failed'; list.title = error.message; });
  }
  document.querySelectorAll('ul.azl-latest').forEach(function (list) { show(list, []); });
  document.querySelectorAll('form.azl-search').forEach(function (form) {
    var list = form.nextElementSibling, timer;
    function ask() {
      var term = form.elements.s.value.trim();
      if (term.length < 2) { list.replaceChildren(); return; }
      var like = '%' + term.replace(/[\\%_]/g, '\\$&') + '%';
      show(list, [like, like]);
    }
    form.addEventListener('submit', function (event) { event.preventDefault(); ask(); });
    form.addEventListener('input', function () { clearTimeout(timer); timer = setTimeout(ask, 250); });
  });
})();
JS);
}

add_shortcode('azl_latest', function (): string {
    $handle = azl_live_handle('latest');
    if ($handle === '') {
        return '<ul>' . wp_get_archives(['type' => 'postbypost', 'limit' => 10, 'echo' => 0]) . '</ul>';
    }
    azl_live_script();
    return '<ul class="azl-latest" data-azl="' . esc_attr($handle) . '"></ul>';
});

add_shortcode('azl_search', function (): string {
    $handle = azl_live_handle('search');
    if ($handle === '') {
        return get_search_form(['echo' => false]);
    }
    azl_live_script();
    return '<form class="azl-search" action="/" role="search"><input type="search" name="s" maxlength="80" aria-label="' . esc_attr__('Search') . '"><button>' . esc_html__('Search') . '</button></form>'
        . '<ul class="azl-results" data-azl="' . esc_attr($handle) . '" aria-live="polite"></ul>';
});
