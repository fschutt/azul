<?php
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
