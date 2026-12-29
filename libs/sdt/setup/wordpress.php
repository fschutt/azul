<?php
// The part for WordPress. It uses the functions of WordPress itself: wp_install and what goes with it.

/** The database as WordPress reaches it: MySQL, or the file of the SQLite plugin. */
final class AzlWpDb implements AzlDb
{
    private function wpdb(): object
    {
        $GLOBALS['wpdb']->suppress_errors(true);
        return $GLOBALS['wpdb'];
    }

    public function rows(string $sql): array
    {
        $rows = $this->wpdb()->get_results($sql, ARRAY_N);
        if ($rows === null || (string) $this->wpdb()->last_error !== '') {
            throw new AzlEnd('the database refused a question: ' . azl_plain((string) $this->wpdb()->last_error));
        }
        return $rows;
    }

    public function run(string $sql): void
    {
        if ($this->wpdb()->query($sql) === false) {
            throw new AzlEnd('the database refused a statement: ' . azl_plain((string) $this->wpdb()->last_error));
        }
    }

    public function quote(string $text): string
    {
        return "'" . $this->wpdb()->_real_escape($text) . "'";
    }

    public function tables(): array
    {
        return array_column($this->rows('SHOW TABLES'), 0);
    }

    public function now(): int
    {
        return (int) $this->rows('SELECT UNIX_TIMESTAMP()')[0][0];
    }
}

final class AzlWordPress implements AzlApp
{
    public function open(string $do, array $values, callable $first): AzlDb
    {
        if (!is_file(__DIR__ . '/wp-load.php')) {
            throw new AzlEnd('the files of WordPress are not in the package');
        }
        if ($do === 'check') {
            // Only as much of WordPress as the database needs.
            define('SHORTINIT', true);
        } elseif ($do === 'setup') {
            define('WP_INSTALLING', true);
            $language = self::language($values);
            if ($language !== 'en_US') {
                $GLOBALS['locale'] = $language;
            }
            // While it loads, WordPress looks for its tables and ends the process when it finds only half of them. The filter is there before
            // WordPress is, which takes over what stands in this variable, and it runs ahead of the first question to the database.
            $asked = false;
            $GLOBALS['wp_filter']['query'][0]['azl_first'] = ['accepted_args' => 1, 'function' => static function ($sql) use ($first, &$asked) {
                if (!$asked) {
                    $asked = true;
                    $first(new AzlWpDb());
                }
                return $sql;
            }];
        }
        // WordPress expects to be loaded at the top level: what its files set belongs to everybody.
        (static function (): void {
            foreach (array_keys($GLOBALS) as $name) {
                global $$name;
            }
            global $wpdb, $table_prefix, $wp_version, $wp_db_version, $required_php_version, $required_mysql_version, $wp_local_package, $wp_rewrite, $wp_locale, $wp_plugin_paths, $wp_filter, $wp_roles, $wp;
            require __DIR__ . '/wp-load.php';
        })();
        if (empty($GLOBALS['wpdb'])) {
            throw new AzlEnd('the database does not answer');
        }
        return new AzlWpDb();
    }

    public function prefix(): string
    {
        return strtolower((string) $GLOBALS['wpdb']->prefix);
    }

    // Some servers write the names of the tables in small letters, whatever the prefix is.
    public function own(array $tables): array
    {
        return array_values(array_filter($tables, fn ($table) => str_starts_with(strtolower((string) $table), $this->prefix())));
    }

    private static function has(array $own, string $table): bool
    {
        return in_array(strtolower($GLOBALS['wpdb']->prefix . $table), array_map('strtolower', $own), true);
    }

    public function is_site(array $own): bool
    {
        if (!self::has($own, 'options') || !self::has($own, 'users')) {
            return false;
        }
        $prefix = (string) $GLOBALS['wpdb']->prefix;
        $db = new AzlWpDb();
        return $db->rows("SELECT option_value FROM {$prefix}options WHERE option_name = 'siteurl'") !== [] && (int) $db->rows("SELECT COUNT(*) FROM {$prefix}users")[0][0] > 0;
    }

    public function can_finish(array $own): bool
    {
        return false;
    }

    public function mark_table(): string
    {
        return $GLOBALS['wpdb']->prefix . 'options';
    }

    public function is_marked(array $own): bool
    {
        return self::has($own, 'options') && (new AzlWpDb())->rows('SELECT option_value FROM ' . $this->mark_table() . " WHERE option_name = 'azl_setup'") !== [];
    }

    private function mark(): void
    {
        (new AzlWpDb())->run('INSERT INTO ' . $this->mark_table() . " (option_name, option_value, autoload) VALUES ('azl_setup', '1', 'no')");
    }

    public function unmark(): void
    {
        (new AzlWpDb())->run('DELETE FROM ' . $this->mark_table() . " WHERE option_name = 'azl_setup'");
    }

    private static function language(array $values): string
    {
        $language = azl_text($values, 'language', 'en_US');
        if (!preg_match('/^[a-z]{2,3}(_[A-Za-z0-9]{2,20}){0,2}$/D', $language)) {
            throw new AzlEnd('the language is a word such as de_DE_formal or en_US');
        }
        return $language;
    }

    private static function plugins(array $values): array
    {
        return array_values(array_filter(array_map('trim', explode(',', $values['plugins'] ?? '')), 'strlen'));
    }

    public function look(array &$values, array $secrets): void
    {
        $values['title'] = azl_text($values, 'title', $values['site']);
        $values['admin'] = azl_text($values, 'admin', 'admin');
        $values['email'] = azl_text($values, 'email', 'admin@' . $values['site']);
        $values['language'] = self::language($values);
        if (sanitize_user($values['admin'], true) !== $values['admin'] || strlen($values['admin']) > 60) {
            throw new AzlEnd('the name of the admin has letters, digits, spaces and . - _ @, at most 60');
        }
        if (!is_email($values['email'])) {
            throw new AzlEnd('the e-mail address of the admin is none');
        }
        if (($secrets['password'] ?? '') === '') {
            throw new AzlEnd('the admin has no password');
        }
        require_once ABSPATH . 'wp-admin/includes/plugin.php';
        foreach (self::plugins($values) as $plugin) {
            if (is_wp_error(validate_plugin($plugin))) {
                throw new AzlEnd('the package has no plugin ' . $plugin . ' (such as akismet/akismet.php)');
            }
        }
        $theme = azl_text($values, 'theme', '');
        if ($theme !== '' && (validate_file($theme) !== 0 || !wp_get_theme($theme)->exists())) {
            throw new AzlEnd('the package has no theme ' . $theme);
        }
    }

    public function make(array $values, array $secrets, bool $fresh, AzlTables $tables): string
    {
        // Nothing goes out: no mail with the address of the site, no trial request to a site that does not answer yet.
        if (!function_exists('wp_new_blog_notification')) {
            function wp_new_blog_notification($title, $url, $user, $password)
            {
            }
        }
        add_filter('pre_wp_mail', '__return_false', PHP_INT_MAX);
        add_filter('pre_http_request', static fn () => new WP_Error('azl_setup', 'no request during the setup'), PHP_INT_MAX);
        require_once ABSPATH . 'wp-admin/includes/upgrade.php';
        if (is_blog_installed()) {
            throw new AzlEnd('a WordPress is in this database already');
        }
        add_filter('query', static function ($sql) use ($tables) {
            $tables->before((string) $sql);
            return $sql;
        }, PHP_INT_MAX);
        // The tables are there and empty: from here on the site carries the mark.
        add_action('populate_options', function () use ($tables): void {
            $tables->hold();
            $this->mark();
        }, 0);
        defined('WP_SITEURL') || define('WP_SITEURL', defined('WP_HOME') ? WP_HOME : 'https://' . $values['site']);
        $made = wp_install($values['title'], $values['admin'], $values['email'], ($values['public'] ?? '1') !== '0', '', $secrets['password'], $values['language'] === 'en_US' ? '' : $values['language']);
        $tables->hold();
        $user = get_user_by('login', $values['admin']);
        if (!is_array($made) || !$user || !wp_check_password($secrets['password'], $user->user_pass, $user->ID)) {
            throw new AzlEnd('WordPress did not make the admin');
        }
        update_option('blogdescription', '');
        if (get_option('timezone_string') === '' && in_array($zone = azl_text($values, 'timezone', ''), timezone_identifiers_list(), true)) {
            update_option('timezone_string', $zone);
        }
        global $wp_rewrite;
        $wp_rewrite->init();
        $wp_rewrite->set_permalink_structure('/%postname%/');
        $wp_rewrite->flush_rules(false);
        $theme = azl_text($values, 'theme', '');
        if ($theme !== '') {
            switch_theme($theme);
        }
        foreach (self::plugins($values) as $plugin) {
            $done = activate_plugin($plugin);
            $tables->hold();
            if (is_wp_error($done)) {
                throw new AzlEnd('the plugin ' . $plugin . ' does not start: ' . $done->get_error_message());
            }
        }
        wp_cache_flush();
        $language = $values['language'];
        $has_language = $language === 'en_US' || is_file(WP_LANG_DIR . '/' . $language . '.mo') || is_file(WP_LANG_DIR . '/' . $language . '.l10n.php');
        return 'WordPress is set up, the admin is ' . $values['admin'] . ($has_language ? '' : ' (its texts are English: the files of the language ' . $language . ' are not in the package)');
    }

    public function password(array $values, array $secrets, callable $stands): string
    {
        $admins = get_users(['role' => 'administrator', 'number' => 20]);
        $name = azl_text($values, 'admin', count($admins) === 1 ? $admins[0]->user_login : '');
        foreach ($admins as $user) {
            if ($user->user_login === $name) {
                add_filter('pre_wp_mail', '__return_false', PHP_INT_MAX);
                global $wpdb;
                $hash = static fn () => (string) $wpdb->get_var($wpdb->prepare("SELECT user_pass FROM $wpdb->users WHERE ID = %d", $user->ID));
                azl_write($stands, static fn () => wp_set_password($secrets['password'], $user->ID), $hash);
                WP_Session_Tokens::get_instance($user->ID)->destroy_all();
                return 'the admin ' . $name . ' has a new password';
            }
        }
        throw new AzlEnd('there is no admin ' . $name . '; the admins are ' . implode(', ', array_map(static fn ($user) => $user->user_login, $admins)));
    }
}

azl_main(new AzlWordPress());
