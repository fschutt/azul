<?php
// The program files of the site are the ones of its version and cannot be written. The pages that would change them say how it is done here.
(static function (): void {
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
