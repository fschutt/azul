<?php
// The hosts that this version may reach stand behind a proxy of the app runner. WordPress asks it for every address but the ones of this
// site, and says no to every other host by itself.
(static function (): void {
    $proxy = parse_url((string) getenv('HTTPS_PROXY'));
    if (!isset($proxy['host'], $proxy['port'], $proxy['user'], $proxy['pass'])) {
        return;
    }
    $values = [
        'WP_PROXY_HOST' => $proxy['host'],
        'WP_PROXY_PORT' => (string) $proxy['port'],
        'WP_PROXY_USERNAME' => $proxy['user'],
        'WP_PROXY_PASSWORD' => $proxy['pass'],
        'WP_PROXY_BYPASS_HOSTS' => 'localhost, 127.0.0.1',
        'WP_HTTP_BLOCK_EXTERNAL' => true,
        'WP_ACCESSIBLE_HOSTS' => (string) getenv('AZL_HOSTS'),
    ];
    foreach ($values as $name => $value) {
        defined($name) || define($name, $value);
    }
})();
