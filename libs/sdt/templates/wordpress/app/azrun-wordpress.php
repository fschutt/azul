<?php
// What WordPress needs of its app runner and of the proxy. PHP reads this file before each script (auto_prepend_file in azrun.ini), so what
// it defines stands before wp-config.php, and a constant that is defined keeps its value. Every value comes from the environment.
(static function (): void {
    // wp-config.php defines the same names again, and PHP warns about each at every request. Every other message goes its usual way.
    set_error_handler(static function (int $level, string $text): bool {
        return preg_match('/^Constant (DB_(ENGINE|HOST|NAME|USER|PASSWORD)|DISALLOW_FILE_MODS|AUTOMATIC_UPDATER_DISABLED|WP_AUTO_UPDATE_CORE|WP_PROXY_(HOST|PORT|USERNAME|PASSWORD|BYPASS_HOSTS)|WP_HTTP_BLOCK_EXTERNAL|WP_ACCESSIBLE_HOSTS) already defined/', $text) === 1;
    }, E_WARNING | E_NOTICE);
})();

// The database of the site, when it has one behind the relay of the proxy. DB_ENGINE tells the SQLite plugin to step aside.
(static function (): void {
    if ((string) getenv('AZL_DB_HOST') === '') {
        return;
    }
    $password = @file_get_contents('/run/secrets/AZL_DB_PASSWORD');
    $values = [
        'DB_ENGINE' => 'mysql',
        'DB_HOST' => (string) getenv('AZL_DB_HOST'),
        'DB_NAME' => (string) getenv('AZL_DB_NAME'),
        // A page that is made for everybody gets the kept answers of the relay, and a request that has a name there the ones that were asked for it.
        'DB_USER' => (string) getenv('AZL_DB_USER') . (($_SERVER['HTTP_X_AZPROXY_EVERYBODY'] ?? '') === '1' ? '.e' : (preg_match('/^[0-9a-f]{20}$/D', $_SERVER['HTTP_X_AZPROXY_AHEAD'] ?? '') === 1 ? '.' . $_SERVER['HTTP_X_AZPROXY_AHEAD'] : '')),
        'DB_PASSWORD' => $password === false ? (string) getenv('AZL_DB_PASSWORD') : trim($password),
    ];
    foreach ($values as $name => $value) {
        defined($name) || define($name, $value);
    }
})();

// The mail of WordPress goes to the mail door of the app runner, and from there to the mail server that the owner of the site set. A
// plugin that sends its mails in another way comes after this one and keeps its way.
(static function (): void {
    $port = (int) getenv('SMTP_PORT');
    if ($port === 0) {
        return;
    }
    // WordPress takes over the hooks that are there before it starts.
    $hook = static function (string $name, int $priority, int $arguments, callable $does): void {
        $GLOBALS['wp_filter'][$name][$priority][] = ['function' => $does, 'accepted_args' => $arguments];
    };
    // The first line of the door says how the mail stands. Nothing is sent for it.
    $stands = static function () use ($port): string {
        static $word = null;
        if ($word === null) {
            $word = '';
            $door = @stream_socket_client("tcp://127.0.0.1:$port", $code, $text, 3);
            if ($door !== false) {
                stream_set_timeout($door, 3);
                $word = preg_match('/ azl-mail=([a-z-]+)/', (string) fgets($door, 512), $found) === 1 ? $found[1] : '';
                fclose($door);
            }
        }
        return $word;
    };
    $say = static fn (): string => str_starts_with(determine_locale(), 'de') ? 'E-Mail ist nicht eingerichtet.' : 'Mail is not set up.';

    $hook('phpmailer_init', 5, 1, static function ($mailer) use ($port): void {
        $mailer->isSMTP();
        $mailer->Host = '127.0.0.1';
        $mailer->Port = $port;
        $mailer->SMTPAuth = true;
        $mailer->AuthType = 'PLAIN';
        $mailer->Username = (string) getenv('SMTP_USER');
        $mailer->Password = trim((string) @file_get_contents('/run/secrets/SMTP_PASSWORD'));
        $mailer->SMTPSecure = '';
        $mailer->SMTPAutoTLS = false;
        // The sender is the one of the owner. The address that WordPress makes up when nobody set one is no address to answer to.
        if (strncasecmp((string) $mailer->From, 'wordpress@', 10) === 0) {
            $mailer->From = 'wordpress@site.invalid';
            $mailer->Sender = '';
        }
    });
    $hook('pre_wp_mail', PHP_INT_MAX, 2, static function ($done, $mail) use ($stands, $say) {
        $mailer = $GLOBALS['phpmailer'] ?? null;
        $other = is_object($mailer) && !in_array(get_class($mailer), ['PHPMailer\PHPMailer\PHPMailer', 'WP_PHPMailer'], true);
        if ($done !== null || $other || $stands() !== 'not-set-up') {
            return $done;
        }
        do_action('wp_mail_failed', new WP_Error('wp_mail_failed', $say(), $mail));
        return false;
    });
    $hook('admin_notices', 10, 0, static function () use ($stands, $say): void {
        if (($GLOBALS['pagenow'] ?? '') === 'index.php' && current_user_can('manage_options') && $stands() === 'not-set-up') {
            printf('<div class="notice notice-warning"><p>%s</p></div>', esc_html($say()));
        }
    });
})();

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

// The program files of the site are the ones of its version and cannot be written, unless their folder is one that the site keeps. The pages that
// would change them say how it is done here.
(static function (): void {
    foreach (explode(':', (string) getenv('AZL_KEPT_FOLDERS')) as $folder) {
        if (in_array(basename($folder), ['wp-content', 'plugins', 'themes'], true)) {
            return;
        }
    }
    foreach (['DISALLOW_FILE_MODS' => true, 'AUTOMATIC_UPDATER_DISABLED' => true, 'WP_AUTO_UPDATE_CORE' => false] as $name => $value) {
        defined($name) || define($name, $value);
    }
    $tell = static function (): void {
        $pages = ['update-core.php', 'update.php', 'plugin-install.php', 'theme-install.php', 'plugin-editor.php', 'theme-editor.php'];
        if (!in_array($GLOBALS['pagenow'] ?? '', $pages, true) || !current_user_can('manage_options')) {
            return;
        }
        [$title, $text] = str_starts_with(determine_locale(), 'de')
            ? ['Neue Version', 'WordPress, Plugins und Themes werden mit einer neuen Version der Website aktualisiert.']
            : ['New version', 'WordPress, plugins and themes are updated with a new version of the site.'];
        wp_die(esc_html($text), esc_html($title), ['response' => 403, 'back_link' => true]);
    };
    foreach (['admin_page_access_denied', 'admin_init'] as $name) {
        $GLOBALS['wp_filter'][$name][1][] = ['function' => $tell, 'accepted_args' => 0];
    }
})();
