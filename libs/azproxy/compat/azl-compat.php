<?php
// The functions that PHP 7 and 8 took from old code, each only when it is not there. azproxy package puts this file into the
// build of a site that calls one of them, and azrun-start.php reads it before each script. AZL_COMPAT_OWN names the functions that
// the site defines itself. The functions answer as the PHP manual describes those of PHP 5; a failure is a warning and false, as there.
//
// azl\lenient (azproxy package --lenient) answers as PHP 7 did where PHP 8 stops with a TypeError.

namespace {

function azl_compat_wants(string $name): bool
{
    return !function_exists($name) && !(defined('AZL_COMPAT_OWN') && in_array($name, AZL_COMPAT_OWN, true));
}

// ---- Language ----

if (azl_compat_wants('each')) {
    function each(&$list)
    {
        $key = key($list);
        if ($key === null) {
            return false;
        }
        $value = current($list);
        next($list);
        return [1 => $value, 'value' => $value, 0 => $key, 'key' => $key];
    }
}

if (azl_compat_wants('create_function')) {
    // The code comes from the site itself, as with the function of PHP 5; code that is made from a visitor's text was a hole there too.
    function create_function($args, $code)
    {
        try {
            return eval("return function ($args) {\n$code\n};");
        } catch (\ParseError $error) {
            trigger_error('create_function(): ' . $error->getMessage(), E_USER_WARNING);
            return false;
        }
    }
}

if (azl_compat_wants('is_real')) {
    function is_real($value)
    {
        return is_float($value);
    }
}

foreach (['get_magic_quotes_gpc', 'get_magic_quotes_runtime'] as $azName) {
    if (azl_compat_wants($azName)) {
        eval("function $azName() { return false; }");
    }
}
foreach (['set_magic_quotes_runtime', 'magic_quotes_runtime'] as $azName) {
    if (azl_compat_wants($azName)) {
        eval("function $azName(\$on) { return !\$on; }");
    }
}
unset($azName);

if (azl_compat_wants('money_format')) {
    // The signs of strfmon that sites use: %[=f^+(!-][width][#left][.right](i|n|%), with the money rules of setlocale().
    function money_format($format, $number)
    {
        $locale = localeconv();
        $or = static fn ($value, $other) => $value === 127 || $value === '' ? $other : $value;
        return preg_replace_callback(
            '/%((?:=.|[\^+(!-])*)([0-9]*)(?:#([0-9]+))?(?:\.([0-9]+))?([in%])/',
            static function (array $m) use ($locale, $or, $number) {
                if ($m[5] === '%') {
                    return '%';
                }
                $fill = preg_match('/=(.)/', $m[1], $found) ? $found[1] : ' ';
                $flags = preg_replace('/=./', '', $m[1]);
                $world = $m[5] === 'i';
                $places = $m[4] !== '' ? (int) $m[4] : (int) $or($locale[$world ? 'int_frac_digits' : 'frac_digits'], 2);
                $group = str_contains($flags, '^') ? '' : $locale['mon_thousands_sep'];
                $text = number_format(abs((float) $number), $places, $or($locale['mon_decimal_point'], '.'), $group);
                if ($m[3] !== '') {
                    $whole = strcspn($text, $or($locale['mon_decimal_point'], '.'));
                    $text = str_repeat($fill, max(0, (int) $m[3] + ($group === '' ? 0 : intdiv((int) $m[3] - 1, 3)) - $whole)) . $text;
                }
                $minus = $number < 0;
                $sign = str_contains($flags, '!') ? '' : rtrim($locale[$world ? 'int_curr_symbol' : 'currency_symbol']);
                $side = $minus ? 'n' : 'p';
                if ($sign !== '') {
                    $gap = $or($locale["{$side}_sep_by_space"], $world ? 1 : 0) ? ' ' : '';
                    $text = $or($locale["{$side}_cs_precedes"], 1) ? $sign . $gap . $text : $text . $gap . $sign;
                }
                if (str_contains($flags, '(')) {
                    $text = $minus ? "($text)" : $text;
                } else {
                    $text = ($minus ? $or($locale['negative_sign'], '-') : (str_contains($flags, '+') ? $or($locale['positive_sign'], '+') : '')) . $text;
                }
                return str_pad($text, (int) $m[2], ' ', str_contains($flags, '-') ? STR_PAD_RIGHT : STR_PAD_LEFT);
            },
            $format
        );
    }
}

// ---- Regular expressions of POSIX ----

/** The pattern of ereg() as one of preg_match(): `\` is a sign like others inside [], and `\d` is the letter d. */
function azl_ere($pattern, bool $anyCase): string
{
    // A number as pattern stands for the character with that code.
    $pattern = is_string($pattern) ? $pattern : chr((int) $pattern & 255);
    $out = '';
    $length = strlen($pattern);
    for ($at = 0; $at < $length; $at++) {
        $c = $pattern[$at];
        if ($c === '[') {
            // To the ] that ends the set: a ] right after [ or [^ is a sign, and [:alpha:] has its own.
            $end = $at + 1 + (($pattern[$at + 1] ?? '') === '^' ? 1 : 0);
            $end += ($pattern[$end] ?? '') === ']' ? 1 : 0;
            while ($end < $length && $pattern[$end] !== ']') {
                $end = $pattern[$end] === '[' && in_array($pattern[$end + 1] ?? '', [':', '.', '='], true) && ($close = strpos($pattern, $pattern[$end + 1] . ']', $end + 2)) !== false ? $close + 2 : $end + 1;
            }
            $out .= str_replace(['\\', '~'], ['\\\\', '\\~'], substr($pattern, $at, $end + 1 - $at));
            $at = $end;
        } elseif ($c === '\\' && $at + 1 < $length) {
            $next = $pattern[++$at];
            $out .= ctype_alnum($next) ? $next : '\\' . $next;
        } else {
            $out .= $c === '~' ? '\\~' : $c;
        }
    }
    return '~' . $out . '~sD' . ($anyCase ? 'i' : '');
}

if (azl_compat_wants('ereg')) {
    function ereg($pattern, $string, &$regs = null)
    {
        return azl_ereg_match(azl_ere($pattern, false), $string, $regs, func_num_args() > 2);
    }
}
if (azl_compat_wants('eregi')) {
    function eregi($pattern, $string, &$regs = null)
    {
        return azl_ereg_match(azl_ere($pattern, true), $string, $regs, func_num_args() > 2);
    }
}

function azl_ereg_match(string $pattern, $string, &$regs, bool $wanted)
{
    $found = @preg_match($pattern, (string) $string, $match, PREG_UNMATCHED_AS_NULL);
    if ($found === false) {
        trigger_error('ereg(): ' . preg_last_error_msg(), E_USER_WARNING);
        return false;
    }
    if ($found === 0) {
        return false;
    }
    if (!$wanted) {
        return 1;
    }
    $regs = array_map(static fn ($part) => $part ?? false, $match);
    return max(1, strlen($match[0]));
}

function azl_ereg_replace(string $pattern, $replacement, $string)
{
    $replacement = is_string($replacement) ? $replacement : chr((int) $replacement & 255);
    // \0 to \9 are the groups that the pattern has (an empty text for one without a part), and nothing else is special: $1 is $1.
    $fill = static fn (array $match) => preg_replace_callback('/\\\\([0-9])/', static fn (array $ref) => array_key_exists($ref[1], $match) ? (string) $match[$ref[1]] : $ref[0], $replacement);
    $out = @preg_replace_callback($pattern, $fill, (string) $string, -1, $count, PREG_UNMATCHED_AS_NULL);
    if ($out === null) {
        trigger_error('ereg_replace(): ' . preg_last_error_msg(), E_USER_WARNING);
        return false;
    }
    return $out;
}

if (azl_compat_wants('ereg_replace')) {
    function ereg_replace($pattern, $replacement, $string)
    {
        return azl_ereg_replace(azl_ere($pattern, false), $replacement, $string);
    }
}
if (azl_compat_wants('eregi_replace')) {
    function eregi_replace($pattern, $replacement, $string)
    {
        return azl_ereg_replace(azl_ere($pattern, true), $replacement, $string);
    }
}

function azl_ereg_split(string $pattern, $string, $limit)
{
    // A limit of 0 was one part, a negative one no limit.
    $parts = @preg_split($pattern, (string) $string, $limit < 0 ? -1 : max(1, (int) $limit));
    if ($parts === false) {
        trigger_error('split(): ' . preg_last_error_msg(), E_USER_WARNING);
    }
    return $parts;
}

if (azl_compat_wants('split')) {
    function split($pattern, $string, $limit = -1)
    {
        return azl_ereg_split(azl_ere($pattern, false), $string, $limit);
    }
}
if (azl_compat_wants('spliti')) {
    function spliti($pattern, $string, $limit = -1)
    {
        return azl_ereg_split(azl_ere($pattern, true), $string, $limit);
    }
}
if (azl_compat_wants('sql_regcase')) {
    function sql_regcase($string)
    {
        return preg_replace_callback('/[a-z]/i', static fn (array $m) => '[' . strtoupper($m[0]) . strtolower($m[0]) . ']', (string) $string);
    }
}

// ---- mysql_* on mysqli ----

// A site with a mysql_* function of its own has its own layer: then none comes from here.
if (!extension_loaded('mysql') && extension_loaded('mysqli') && !preg_grep('/^mysql/', defined('AZL_COMPAT_OWN') ? AZL_COMPAT_OWN : [])) {
    foreach (['MYSQL_ASSOC' => 1, 'MYSQL_NUM' => 2, 'MYSQL_BOTH' => 3, 'MYSQL_CLIENT_COMPRESS' => 32, 'MYSQL_CLIENT_IGNORE_SPACE' => 256, 'MYSQL_CLIENT_INTERACTIVE' => 1024, 'MYSQL_CLIENT_SSL' => 2048] as $azName => $azValue) {
        defined($azName) || define($azName, $azValue);
    }
    unset($azName, $azValue);
    // PHP 8.1 throws on an error of the database; the code around these calls looks at the answer.
    mysqli_report(MYSQLI_REPORT_OFF);

    /** The connections by what they were opened with, and the last one. */
    final class AzlMysql
    {
        public static ?\mysqli $last = null;
        /** @var array<string, \mysqli> */
        public static array $open = [];
        public static ?string $refused = null;
        public static int $refusedNumber = 0;
        /** @var \WeakMap<\mysqli_result, \mysqli>|null */
        public static ?\WeakMap $of = null;
    }

    /** The connection that was given, or the last one; without one, PHP 5 opened the one of its settings. */
    function azl_mysql_link($link, string $name): ?\mysqli
    {
        if ($link === null) {
            $link = AzlMysql::$last ?? (mysql_connect() ?: null);
        }
        if ($link instanceof \mysqli) {
            return $link;
        }
        trigger_error("$name(): no connection to the database", E_USER_WARNING);
        return null;
    }

    function azl_mysql_result($result, string $name): ?\mysqli_result
    {
        if ($result instanceof \mysqli_result) {
            return $result;
        }
        trigger_error("$name(): supplied argument is not a valid MySQL result", E_USER_WARNING);
        return null;
    }

    function azl_mysql_query($query, ?\mysqli $link, bool $whole)
    {
        if ($link === null) {
            return false;
        }
        try {
            $result = $link->query((string) $query, $whole ? MYSQLI_STORE_RESULT : MYSQLI_USE_RESULT);
        } catch (\Throwable $error) {
            // A site that turned the exceptions of mysqli on for itself, or a query without text.
            return false;
        }
        if ($result instanceof \mysqli_result) {
            AzlMysql::$of ??= new \WeakMap();
            AzlMysql::$of[$result] = $link;
        }
        return $result;
    }

    function mysql_connect($server = null, $user = null, $password = null, $newLink = false, $flags = 0)
    {
        $server ??= (string) (ini_get('mysqli.default_host') ?: 'localhost');
        $user ??= (string) ini_get('mysqli.default_user');
        $password ??= (string) ini_get('mysqli.default_pw');
        $key = hash('sha256', serialize([$server, $user, $password, $flags]));
        if (!$newLink && isset(AzlMysql::$open[$key])) {
            return AzlMysql::$last = AzlMysql::$open[$key];
        }
        // host, host:port, host:/path/of/socket, :/path/of/socket, [::1]:port
        [$host, $port, $socket] = [(string) $server, null, null];
        if (preg_match('#^(\[[^\]]*\]|[^:]*):(.+)$#', $host, $m)) {
            $host = trim($m[1], '[]');
            [$port, $socket] = ctype_digit($m[2]) ? [(int) $m[2], null] : [null, substr($m[2], strpos($m[2], '/') ?: 0)];
        }
        $link = mysqli_init();
        // PHP 5 let a query name one statement only and LOAD DATA read files; only the first stays.
        $link->options(MYSQLI_OPT_LOCAL_INFILE, 0);
        try {
            $ok = @$link->real_connect($host === '' ? 'localhost' : $host, (string) $user, (string) $password, '', $port ?? (int) (ini_get('mysqli.default_port') ?: 3306), $socket, (int) $flags & (MYSQLI_CLIENT_COMPRESS | MYSQLI_CLIENT_IGNORE_SPACE | MYSQLI_CLIENT_INTERACTIVE | MYSQLI_CLIENT_SSL | MYSQLI_CLIENT_FOUND_ROWS));
        } catch (\mysqli_sql_exception $error) {
            $ok = false;
        }
        AzlMysql::$refused = $ok ? null : (mysqli_connect_error() ?? 'no connection');
        AzlMysql::$refusedNumber = $ok ? 0 : mysqli_connect_errno();
        if (!$ok) {
            // Never the password: only what the database says.
            trigger_error('mysql_connect(): ' . AzlMysql::$refused, E_USER_WARNING);
            return false;
        }
        AzlMysql::$open[$key] = $link;
        return AzlMysql::$last = $link;
    }

    function mysql_pconnect($server = null, $user = null, $password = null, $flags = 0)
    {
        return mysql_connect($server, $user, $password, false, $flags);
    }

    function mysql_close($link = null)
    {
        $link ??= AzlMysql::$last;
        if (!$link instanceof \mysqli) {
            return false;
        }
        AzlMysql::$open = array_filter(AzlMysql::$open, static fn (\mysqli $known) => $known !== $link);
        AzlMysql::$last = AzlMysql::$last === $link ? null : AzlMysql::$last;
        return $link->close();
    }

    function mysql_select_db($database, $link = null)
    {
        return (bool) azl_mysql_link($link, 'mysql_select_db')?->select_db((string) $database);
    }

    function mysql_query($query, $link = null)
    {
        return azl_mysql_query($query, azl_mysql_link($link, 'mysql_query'), true);
    }

    function mysql_unbuffered_query($query, $link = null)
    {
        return azl_mysql_query($query, azl_mysql_link($link, 'mysql_unbuffered_query'), false);
    }

    function mysql_db_query($database, $query, $link = null)
    {
        return mysql_select_db($database, $link) ? mysql_query($query, $link) : false;
    }

    function mysql_fetch_array($result, $type = MYSQL_BOTH)
    {
        return azl_mysql_result($result, 'mysql_fetch_array')?->fetch_array((int) $type) ?? false;
    }

    function mysql_fetch_assoc($result)
    {
        return azl_mysql_result($result, 'mysql_fetch_assoc')?->fetch_assoc() ?? false;
    }

    function mysql_fetch_row($result)
    {
        return azl_mysql_result($result, 'mysql_fetch_row')?->fetch_row() ?? false;
    }

    function mysql_fetch_object($result, $class = 'stdClass', $params = [])
    {
        $result = azl_mysql_result($result, 'mysql_fetch_object');
        return ($params ? $result?->fetch_object($class, $params) : $result?->fetch_object($class)) ?? false;
    }

    function mysql_fetch_lengths($result)
    {
        return azl_mysql_result($result, 'mysql_fetch_lengths')?->lengths ?? false;
    }

    function mysql_result($result, $row = 0, $field = 0)
    {
        $result = azl_mysql_result($result, 'mysql_result');
        if ($result === null || $row < 0 || $row >= $result->num_rows || !$result->data_seek((int) $row)) {
            $result === null || trigger_error("mysql_result(): Unable to jump to row $row", E_USER_WARNING);
            return false;
        }
        $values = $result->fetch_row();
        foreach ($result->fetch_fields() as $at => $known) {
            $names = [$known->name, "$known->table.$known->name"];
            if (is_numeric($field) ? $at === (int) $field : in_array(strtolower((string) $field), array_map('strtolower', $names), true)) {
                return $values[$at];
            }
        }
        trigger_error("mysql_result(): $field not found in MySQL result", E_USER_WARNING);
        return false;
    }

    function mysql_num_rows($result)
    {
        return azl_mysql_result($result, 'mysql_num_rows')?->num_rows ?? false;
    }

    function mysql_num_fields($result)
    {
        return azl_mysql_result($result, 'mysql_num_fields')?->field_count ?? false;
    }

    function mysql_data_seek($result, $row)
    {
        return (bool) azl_mysql_result($result, 'mysql_data_seek')?->data_seek((int) $row);
    }

    function mysql_free_result($result)
    {
        $result = azl_mysql_result($result, 'mysql_free_result');
        $result?->free();
        return $result !== null;
    }

    function mysql_affected_rows($link = null)
    {
        return azl_mysql_link($link, 'mysql_affected_rows')?->affected_rows ?? -1;
    }

    function mysql_insert_id($link = null)
    {
        return azl_mysql_link($link, 'mysql_insert_id')?->insert_id ?? false;
    }

    function mysql_error($link = null)
    {
        $link ??= AzlMysql::$last;
        return $link instanceof \mysqli ? $link->error : (string) AzlMysql::$refused;
    }

    function mysql_errno($link = null)
    {
        $link ??= AzlMysql::$last;
        return $link instanceof \mysqli ? $link->errno : AzlMysql::$refusedNumber;
    }

    function mysql_real_escape_string($text, $link = null)
    {
        return azl_mysql_link($link, 'mysql_real_escape_string')?->real_escape_string((string) $text) ?? false;
    }

    function mysql_escape_string($text)
    {
        return strtr((string) $text, ["\0" => '\\0', "\n" => '\\n', "\r" => '\\r', '\\' => '\\\\', "'" => "\\'", '"' => '\\"', "\x1a" => '\\Z']);
    }

    function mysql_set_charset($charset, $link = null)
    {
        return (bool) azl_mysql_link($link, 'mysql_set_charset')?->set_charset((string) $charset);
    }

    function mysql_client_encoding($link = null)
    {
        return azl_mysql_link($link, 'mysql_client_encoding')?->character_set_name() ?? false;
    }

    function mysql_ping($link = null)
    {
        $link = azl_mysql_link($link, 'mysql_ping');
        return $link !== null && $link->query('SELECT 1') !== false;
    }

    function mysql_stat($link = null)
    {
        return azl_mysql_link($link, 'mysql_stat')?->stat() ?? false;
    }

    function mysql_info($link = null)
    {
        return azl_mysql_link($link, 'mysql_info')?->info ?? false;
    }

    function mysql_thread_id($link = null)
    {
        return azl_mysql_link($link, 'mysql_thread_id')?->thread_id ?? false;
    }

    function mysql_get_server_info($link = null)
    {
        return azl_mysql_link($link, 'mysql_get_server_info')?->server_info ?? false;
    }

    function mysql_get_host_info($link = null)
    {
        return azl_mysql_link($link, 'mysql_get_host_info')?->host_info ?? false;
    }

    function mysql_get_proto_info($link = null)
    {
        return azl_mysql_link($link, 'mysql_get_proto_info')?->protocol_version ?? false;
    }

    function mysql_get_client_info()
    {
        return mysqli_get_client_info();
    }

    function mysql_list_dbs($link = null)
    {
        return mysql_query('SHOW DATABASES', $link);
    }

    function mysql_list_tables($database, $link = null)
    {
        return mysql_query('SHOW TABLES FROM `' . str_replace('`', '``', (string) $database) . '`', $link);
    }

    function mysql_list_fields($database, $table, $link = null)
    {
        $name = static fn ($text) => '`' . str_replace('`', '``', (string) $text) . '`';
        return mysql_query("SELECT * FROM {$name($database)}.{$name($table)} LIMIT 0", $link);
    }

    function mysql_list_processes($link = null)
    {
        return mysql_query('SHOW PROCESSLIST', $link);
    }

    function mysql_db_name($result, $row, $field = 0)
    {
        return mysql_result($result, $row, $field);
    }

    function mysql_tablename($result, $row)
    {
        return mysql_result($result, $row, 0);
    }

    function mysql_create_db($database, $link = null)
    {
        return mysql_query('CREATE DATABASE `' . str_replace('`', '``', (string) $database) . '`', $link);
    }

    function mysql_drop_db($database, $link = null)
    {
        return mysql_query('DROP DATABASE `' . str_replace('`', '``', (string) $database) . '`', $link);
    }

    function mysql_field_seek($result, $field)
    {
        return (bool) azl_mysql_result($result, 'mysql_field_seek')?->field_seek((int) $field);
    }

    /** One field of a result, as mysqli describes it. */
    function azl_mysql_field($result, $at, string $name): ?object
    {
        $result = azl_mysql_result($result, $name);
        $field = $result !== null && $at >= 0 && $at < $result->field_count ? $result->fetch_field_direct((int) $at) : false;
        if ($field === false) {
            $result === null || trigger_error("$name(): Field $at is invalid for MySQL result", E_USER_WARNING);
            return null;
        }
        return $field;
    }

    function azl_mysql_type(object $field): string
    {
        return match ($field->type) {
            MYSQLI_TYPE_TINY, MYSQLI_TYPE_SHORT, MYSQLI_TYPE_LONG, MYSQLI_TYPE_LONGLONG, MYSQLI_TYPE_INT24 => 'int',
            MYSQLI_TYPE_FLOAT, MYSQLI_TYPE_DOUBLE, MYSQLI_TYPE_DECIMAL, MYSQLI_TYPE_NEWDECIMAL => 'real',
            MYSQLI_TYPE_TIMESTAMP => 'timestamp',
            MYSQLI_TYPE_YEAR => 'year',
            MYSQLI_TYPE_DATE, MYSQLI_TYPE_NEWDATE => 'date',
            MYSQLI_TYPE_TIME => 'time',
            MYSQLI_TYPE_DATETIME => 'datetime',
            MYSQLI_TYPE_TINY_BLOB, MYSQLI_TYPE_MEDIUM_BLOB, MYSQLI_TYPE_LONG_BLOB, MYSQLI_TYPE_BLOB => 'blob',
            MYSQLI_TYPE_NULL => 'null',
            MYSQLI_TYPE_GEOMETRY => 'geometry',
            default => 'string',
        };
    }

    function mysql_field_name($result, $at)
    {
        return azl_mysql_field($result, $at, 'mysql_field_name')?->name ?? false;
    }

    function mysql_field_table($result, $at)
    {
        return azl_mysql_field($result, $at, 'mysql_field_table')?->table ?? false;
    }

    function mysql_field_len($result, $at)
    {
        return azl_mysql_field($result, $at, 'mysql_field_len')?->length ?? false;
    }

    function mysql_field_type($result, $at)
    {
        $field = azl_mysql_field($result, $at, 'mysql_field_type');
        return $field === null ? false : azl_mysql_type($field);
    }

    function mysql_field_flags($result, $at)
    {
        $field = azl_mysql_field($result, $at, 'mysql_field_flags');
        if ($field === null) {
            return false;
        }
        $names = [1 => 'not_null', 2 => 'primary_key', 4 => 'unique_key', 8 => 'multiple_key', 16 => 'blob', 32 => 'unsigned', 64 => 'zerofill', 128 => 'binary', 256 => 'enum', 512 => 'auto_increment', 1024 => 'timestamp', 2048 => 'set'];
        return implode(' ', array_filter($names, static fn ($bit) => ($field->flags & $bit) !== 0, ARRAY_FILTER_USE_KEY));
    }

    function mysql_fetch_field($result, $at = null)
    {
        $result = azl_mysql_result($result, 'mysql_fetch_field');
        $field = $at === null ? ($result?->fetch_field() ?: null) : ($result === null ? null : azl_mysql_field($result, $at, 'mysql_fetch_field'));
        if ($field === null) {
            return false;
        }
        $has = static fn (int $bit) => ($field->flags & $bit) !== 0 ? 1 : 0;
        return (object) [
            'name' => $field->name, 'table' => $field->table, 'def' => '', 'max_length' => $field->max_length ?? 0, 'not_null' => $has(1), 'primary_key' => $has(2), 'multiple_key' => $has(8), 'unique_key' => $has(4),
            'numeric' => in_array(azl_mysql_type($field), ['int', 'real', 'year'], true) ? 1 : 0, 'blob' => $has(16), 'type' => azl_mysql_type($field), 'unsigned' => $has(32), 'zerofill' => $has(64),
        ];
    }

    // The names of PHP 3.
    function mysql($database, $query, $link = null) { return mysql_db_query($database, $query, $link); }
    function mysql_selectdb($database, $link = null) { return mysql_select_db($database, $link); }
    function mysql_freeresult($result) { return mysql_free_result($result); }
    function mysql_numrows($result) { return mysql_num_rows($result); }
    function mysql_numfields($result) { return mysql_num_fields($result); }
    function mysql_fieldname($result, $at) { return mysql_field_name($result, $at); }
    function mysql_fieldtable($result, $at) { return mysql_field_table($result, $at); }
    function mysql_fieldlen($result, $at) { return mysql_field_len($result, $at); }
    function mysql_fieldtype($result, $at) { return mysql_field_type($result, $at); }
    function mysql_fieldflags($result, $at) { return mysql_field_flags($result, $at); }
    function mysql_listdbs($link = null) { return mysql_list_dbs($link); }
    function mysql_listtables($database, $link = null) { return mysql_list_tables($database, $link); }
    function mysql_listfields($database, $table, $link = null) { return mysql_list_fields($database, $table, $link); }
    function mysql_dbname($result, $row, $field = 0) { return mysql_db_name($result, $row, $field); }
    function mysql_table_name($result, $row) { return mysql_tablename($result, $row); }
}

}

namespace azl\lenient {

/** A warning with the place of the call in the site, as PHP 7 gave it. */
function warn(string $text): void
{
    \trigger_error($text, E_USER_WARNING);
}

function count($value, $mode = COUNT_NORMAL)
{
    if (\is_array($value) || $value instanceof \Countable) {
        return \count($value, $mode);
    }
    warn('count(): Parameter must be an array or an object that implements Countable');
    return $value === null ? 0 : 1;
}

function strlen($text)
{
    if (\is_array($text)) {
        warn('strlen() expects parameter 1 to be string, array given');
        return null;
    }
    return \strlen((string) $text);
}

/** `==` of PHP 7: a number and a text are compared as numbers. */
function same($one, $two): bool
{
    if ((\is_int($one) || \is_float($one)) && \is_string($two)) {
        return $one == (float) $two;
    }
    if ((\is_int($two) || \is_float($two)) && \is_string($one)) {
        return $two == (float) $one;
    }
    return $one == $two;
}

function in_array($needle, $list, $strict = false)
{
    if (!\is_array($list)) {
        warn('in_array() expects parameter 2 to be array, ' . \get_debug_type($list) . ' given');
        return null;
    }
    if ($strict || !(\is_int($needle) || \is_float($needle) || \is_string($needle))) {
        return \in_array($needle, $list, (bool) $strict);
    }
    foreach ($list as $value) {
        if (same($needle, $value)) {
            return true;
        }
    }
    return false;
}

function array_key_exists($key, $list)
{
    if (\is_object($list)) {
        $list = \get_object_vars($list);
    }
    if (!\is_array($list) || \is_array($key) || \is_object($key)) {
        warn('array_key_exists() expects parameter 2 to be array, ' . \get_debug_type($list) . ' given');
        return \is_array($list) ? false : null;
    }
    return \array_key_exists($key, $list);
}

function implode($glue, $list = null)
{
    if (\is_array($glue)) {
        [$glue, $list] = [$list ?? '', $glue];
    }
    if (!\is_array($list)) {
        warn('implode(): Invalid arguments passed');
        return null;
    }
    return \implode((string) $glue, $list);
}

}
