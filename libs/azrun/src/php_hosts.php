<?php
// The hosts that this version may reach stand behind a proxy of the app runner. The curl of PHP finds it in its environment. This tells
// file_get_contents() and what else opens an address of https, as long as the app hands over no context of its own.
(static function (): void {
    // A version may have taken one of these out of PHP. Its pages go on without the proxy then.
    foreach (['getenv', 'parse_url', 'base64_encode', 'stream_context_set_default'] as $needed) {
        if (!function_exists($needed)) {
            return;
        }
    }
    $proxy = parse_url((string) getenv('HTTPS_PROXY'));
    if (!isset($proxy['host'], $proxy['port'], $proxy['user'], $proxy['pass'])) {
        return;
    }
    // PHP says the login to the proxy alone, and takes the line out of what it says to the host.
    stream_context_set_default(['http' => [
        'proxy' => "tcp://{$proxy['host']}:{$proxy['port']}",
        'header' => 'Proxy-Authorization: Basic ' . base64_encode("{$proxy['user']}:{$proxy['pass']}"),
    ]]);
})();
