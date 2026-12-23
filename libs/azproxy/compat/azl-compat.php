<?php
// The functions that PHP 7 and 8 took from old code, each only when it is not there. azproxy package puts this file into the
// build of a site that calls one of them, and azrun-start.php reads it before each script. AZL_COMPAT_OWN names the functions that
// the site defines itself; with AZL_COMPAT_ESCAPES it escapes what visitors send, as the old server did (magic_quotes_gpc). The functions
// answer as the PHP manual describes those of PHP 5; a failure is a warning and false, as there.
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
    // The answer is the name of a function, a text like before: it can be compared, printed and used as a key.
    function create_function($args, $code)
    {
        static $count = 0;
        $name = 'azl_lambda_' . ++$count;
        try {
            eval("function $name($args) {\n$code\n}");
        } catch (\ParseError $error) {
            trigger_error('create_function(): ' . $error->getMessage(), E_USER_WARNING);
            return false;
        }
        return $name;
    }
}

if (azl_compat_wants('is_real')) {
    function is_real($value)
    {
        return is_float($value);
    }
}

if (azl_compat_wants('get_magic_quotes_gpc')) {
    function get_magic_quotes_gpc()
    {
        return defined('AZL_COMPAT_ESCAPES');
    }
}
if (azl_compat_wants('get_magic_quotes_runtime')) {
    function get_magic_quotes_runtime()
    {
        return false;
    }
}
if (azl_compat_wants('set_magic_quotes_runtime')) {
    function set_magic_quotes_runtime($on)
    {
        return !$on;
    }
}
if (azl_compat_wants('magic_quotes_runtime')) {
    function magic_quotes_runtime($on)
    {
        return !$on;
    }
}
if (defined('AZL_COMPAT_ESCAPES')) {
    // As PHP 5: the names of the fields as well as what stands in them, and the name and kind of a file that is sent.
    if (!function_exists('azl_slash')) {
        function azl_slash($value, bool $texts = true)
        {
            if (!is_array($value)) {
                return $texts && is_string($value) ? addslashes($value) : $value;
            }
            $escaped = [];
            foreach ($value as $name => $item) {
                $escaped[is_string($name) ? addslashes($name) : $name] = azl_slash($item, $texts);
            }
            return $escaped;
        }
        // PHP 5 read a query string of the site in the same way as the one of the address. The build calls these for parse_str().
        function azl_parse_str($text, &$found): void
        {
            parse_str((string) $text, $found);
            $found = azl_slash($found);
        }
        function azl_mb_parse_str($text, &$found): bool
        {
            $is_read = mb_parse_str((string) $text, $found);
            $found = azl_slash($found);
            return $is_read;
        }
    }
    [$_GET, $_POST, $_COOKIE, $_REQUEST] = [azl_slash($_GET), azl_slash($_POST), azl_slash($_COOKIE), azl_slash($_REQUEST)];
    foreach ($_FILES as $azName => $azFile) {
        foreach ($azFile as $azPart => $azValue) {
            $azFile[$azPart] = azl_slash($azValue, in_array($azPart, ['name', 'full_path', 'type'], true));
        }
        unset($_FILES[$azName]);
        $_FILES[addslashes((string) $azName)] = $azFile;
    }
    unset($azName, $azFile, $azPart, $azValue);
}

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
                // The name of a currency of the world is three letters and the sign that parts it from the number: `USD `.
                $sign = str_contains($flags, '!') ? '' : ($world ? substr($locale['int_curr_symbol'], 0, 3) : $locale['currency_symbol']);
                $side = $minus ? 'n' : 'p';
                if ($sign !== '') {
                    $gap = $world ? (substr($locale['int_curr_symbol'], 3, 1) ?: ' ') : ($or($locale["{$side}_sep_by_space"], 0) ? ' ' : '');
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

/**
 * The pattern of ereg() for preg_match(), without delimiters: `\` is a sign like others inside [], and `\d` is the letter d. Null for one
 * that POSIX refuses and PCRE reads in its own way: nothing, `a||b`, `(?...)`, `a+?`.
 */
function azl_ere($pattern): ?string
{
    // A number as pattern stands for the character with that code.
    $pattern = is_string($pattern) ? $pattern : chr((int) $pattern & 255);
    $out = '';
    $length = strlen($pattern);
    // What stood last: nothing to repeat ('' at the start of an alternative), something ('x'), or a repetition ('*').
    $last = '';
    for ($at = 0; $at < $length; $at++) {
        $c = $pattern[$at];
        if ($c === '[') {
            // To the ] that ends the set: a ] right after [ or [^ is a sign, and [:alpha:] has its own.
            $end = $at + 1 + (($pattern[$at + 1] ?? '') === '^' ? 1 : 0);
            $end += ($pattern[$end] ?? '') === ']' ? 1 : 0;
            while ($end < $length && $pattern[$end] !== ']') {
                $end = $pattern[$end] === '[' && in_array($pattern[$end + 1] ?? '', [':', '.', '='], true) && ($close = strpos($pattern, $pattern[$end + 1] . ']', $end + 2)) !== false ? $close + 2 : $end + 1;
            }
            if ($end >= $length) {
                return null;
            }
            $out .= str_replace('\\', '\\\\', substr($pattern, $at, $end + 1 - $at));
            [$at, $last] = [$end, 'x'];
        } elseif ($c === '\\') {
            if (++$at >= $length) {
                return null;
            }
            $out .= ctype_alnum($pattern[$at]) ? $pattern[$at] : '\\' . $pattern[$at];
            $last = 'x';
        } elseif ($c === '*' || $c === '+' || $c === '?' || ($c === '{' && ctype_digit($pattern[$at + 1] ?? ''))) {
            if ($last !== 'x') {
                return null;
            }
            $end = $c === '{' ? strpos($pattern, '}', $at) : $at;
            if ($end === false) {
                return null;
            }
            $out .= substr($pattern, $at, $end + 1 - $at);
            [$at, $last] = [$end, '*'];
        } elseif ($c === '|') {
            if ($last === '') {
                return null;
            }
            [$out, $last] = [$out . '|', ''];
        } elseif ($c === '(') {
            // `()` is the empty text; a group that starts in another way has something in it.
            $empty = ($pattern[$at + 1] ?? '') === ')';
            $out .= $empty ? '()' : '(';
            [$at, $last] = $empty ? [$at + 1, 'x'] : [$at, ''];
        } elseif ($c === ')') {
            if ($last === '') {
                return null;
            }
            [$out, $last] = [$out . ')', 'x'];
        } else {
            $out .= $c === '{' ? '\\{' : $c;
            $last = $c === '^' ? '^' : 'x';
        }
    }
    return $last === '' ? null : $out;
}

/**
 * The first match from $from on: the groups with their places, or null. POSIX takes the longest one that starts there, and PCRE the first
 * alternative that fits, so a longer one is asked for until there is none.
 */
function azl_ereg_find(string $regex, string $text, int $from, string $flags): ?array
{
    if (preg_match("\x01$regex\x01$flags", $text, $match, PREG_UNMATCHED_AS_NULL | PREG_OFFSET_CAPTURE, $from) !== 1) {
        return null;
    }
    $length = strlen($text);
    while (($left = $length - $match[0][1] - strlen($match[0][0])) > 0) {
        // Less than $left signs may follow it. A count in PCRE ends at 65535.
        $rest = str_repeat('.{60000}', intdiv($left, 60000)) . '.{' . $left % 60000 . '}';
        if (preg_match("\x01\\G(?:$regex)(?!$rest)\x01$flags", $text, $longer, PREG_UNMATCHED_AS_NULL | PREG_OFFSET_CAPTURE, $match[0][1]) !== 1) {
            break;
        }
        $match = $longer;
    }
    return $match;
}

/** The pattern as azl_ereg_find() takes it, or null with a warning. */
function azl_ereg_pattern($pattern, string $name): ?string
{
    $regex = azl_ere($pattern);
    if ($regex === null || @preg_match("\x01$regex\x01sD", '') === false) {
        trigger_error("$name(): the regular expression is not valid", E_USER_WARNING);
        return null;
    }
    return $regex;
}

function azl_ereg_match($pattern, $string, &$regs, bool $wanted, string $flags, string $name)
{
    $regex = azl_ereg_pattern($pattern, $name);
    $match = $regex === null ? null : azl_ereg_find($regex, (string) $string, 0, $flags);
    if ($match === null) {
        return false;
    }
    if (!$wanted) {
        return 1;
    }
    $regs = array_map(static fn (array $part) => $part[0] ?? false, $match);
    return max(1, strlen($match[0][0]));
}

if (azl_compat_wants('ereg')) {
    function ereg($pattern, $string, &$regs = null)
    {
        return azl_ereg_match($pattern, $string, $regs, func_num_args() > 2, 'sD', 'ereg');
    }
}
if (azl_compat_wants('eregi')) {
    function eregi($pattern, $string, &$regs = null)
    {
        return azl_ereg_match($pattern, $string, $regs, func_num_args() > 2, 'sDi', 'eregi');
    }
}

function azl_ereg_replace($pattern, $replacement, $string, string $flags, string $name)
{
    $regex = azl_ereg_pattern($pattern, $name);
    if ($regex === null) {
        return false;
    }
    $replacement = is_string($replacement) ? $replacement : chr((int) $replacement & 255);
    $string = (string) $string;
    [$out, $at, $length] = ['', 0, strlen($string)];
    while ($at <= $length && ($match = azl_ereg_find($regex, $string, $at, $flags)) !== null) {
        [$found, $place] = $match[0];
        // \0 to \9 are the groups that the pattern has (an empty text for one without a part), and nothing else is special: $1 is $1.
        $out .= substr($string, $at, $place - $at) . preg_replace_callback('/\\\\([0-9])/', static fn (array $ref) => array_key_exists($ref[1], $match) ? (string) $match[$ref[1]][0] : $ref[0], $replacement);
        $at = $place + strlen($found);
        if ($found === '') {
            // An empty match: one sign goes on as it is.
            $out .= substr($string, $at, 1);
            $at++;
        }
    }
    return $out . substr($string, $at);
}

if (azl_compat_wants('ereg_replace')) {
    function ereg_replace($pattern, $replacement, $string)
    {
        return azl_ereg_replace($pattern, $replacement, $string, 'sD', 'ereg_replace');
    }
}
if (azl_compat_wants('eregi_replace')) {
    function eregi_replace($pattern, $replacement, $string)
    {
        return azl_ereg_replace($pattern, $replacement, $string, 'sDi', 'eregi_replace');
    }
}

function azl_ereg_split($pattern, $string, $limit, string $flags, string $name)
{
    $regex = azl_ereg_pattern($pattern, $name);
    if ($regex === null) {
        return false;
    }
    // A limit of 0 was one part, a negative one no limit.
    $string = (string) $string;
    [$parts, $at, $left] = [[], 0, $limit < 0 ? PHP_INT_MAX : max(1, (int) $limit)];
    while (--$left > 0 && ($match = azl_ereg_find($regex, $string, $at, $flags)) !== null) {
        [$found, $place] = $match[0];
        if ($found === '') {
            trigger_error("$name(): the regular expression fits an empty text", E_USER_WARNING);
            return false;
        }
        $parts[] = substr($string, $at, $place - $at);
        $at = $place + strlen($found);
    }
    $parts[] = substr($string, $at);
    return $parts;
}

if (azl_compat_wants('split')) {
    function split($pattern, $string, $limit = -1)
    {
        return azl_ereg_split($pattern, $string, $limit, 'sD', 'split');
    }
}
if (azl_compat_wants('spliti')) {
    function spliti($pattern, $string, $limit = -1)
    {
        return azl_ereg_split($pattern, $string, $limit, 'sDi', 'spliti');
    }
}
if (azl_compat_wants('sql_regcase')) {
    function sql_regcase($string)
    {
        return preg_replace_callback('/[a-z]/i', static fn (array $m) => '[' . strtoupper($m[0]) . strtolower($m[0]) . ']', (string) $string);
    }
}

// ---- mysql_* on mysqli ----

if (!extension_loaded('mysql') && extension_loaded('mysqli')) {
    foreach (['MYSQL_ASSOC' => 1, 'MYSQL_NUM' => 2, 'MYSQL_BOTH' => 3, 'MYSQL_CLIENT_COMPRESS' => 32, 'MYSQL_CLIENT_IGNORE_SPACE' => 256, 'MYSQL_CLIENT_INTERACTIVE' => 1024, 'MYSQL_CLIENT_SSL' => 2048] as $azName => $azValue) {
        defined($azName) || define($azName, $azValue);
    }
    unset($azName, $azValue);

    /** The connections by what they were opened with, and the last one. */
    final class AzlMysql
    {
        public static ?\mysqli $last = null;
        /** @var array<string, \mysqli> */
        public static array $open = [];
        public static ?string $refused = null;
        public static int $refusedNumber = 0;
        /** The result of an unbuffered query that a connection still sends. @var \WeakMap<\mysqli, \WeakReference<\mysqli_result>>|null */
        public static ?\WeakMap $sending = null;
    }

    /**
     * What $do gives. Where mysqli throws (a connection that is closed, a result that is free), PHP 5 gave a warning and false. How mysqli
     * tells its errors is a setting for the whole site: it is another one only in here.
     */
    function azl_mysql_try(string $name, callable $do)
    {
        $driver = new \mysqli_driver();
        $mode = $driver->report_mode;
        mysqli_report(MYSQLI_REPORT_OFF);
        $why = null;
        try {
            return $do();
        } catch (\Error | \mysqli_sql_exception $error) {
            $why = $error->getMessage();
        } finally {
            mysqli_report($mode);
        }
        trigger_error("$name(): $why", E_USER_WARNING);
        return false;
    }

    function azl_mysql_open(string $host, string $user, #[\SensitiveParameter] string $password, int $port, ?string $socket, int $flags): ?\mysqli
    {
        $driver = new \mysqli_driver();
        $mode = $driver->report_mode;
        mysqli_report(MYSQLI_REPORT_OFF);
        try {
            $link = mysqli_init();
            // PHP 5 let LOAD DATA read files of the server; that does not come back.
            $link->options(MYSQLI_OPT_LOCAL_INFILE, 0);
            $ok = @$link->real_connect($host, $user, $password, '', $port, $socket, $flags & (MYSQLI_CLIENT_COMPRESS | MYSQLI_CLIENT_IGNORE_SPACE | MYSQLI_CLIENT_INTERACTIVE | MYSQLI_CLIENT_SSL | MYSQLI_CLIENT_FOUND_ROWS));
            AzlMysql::$refused = $ok ? null : (mysqli_connect_error() ?? 'no connection');
            AzlMysql::$refusedNumber = $ok ? 0 : mysqli_connect_errno();
            // The old servers spoke latin1 with a site that said nothing; a new one says UTF-8, and a site in another set reads it wrong.
            $set = ['iso-8859-1' => 'latin1', 'windows-1252' => 'latin1', 'iso-8859-15' => 'latin1', 'windows-1251' => 'cp1251', 'koi8-r' => 'koi8r'][strtolower((string) ini_get('default_charset'))] ?? null;
            if ($ok && $set !== null) {
                $link->set_charset($set);
            }
            return $ok ? $link : null;
        } finally {
            mysqli_report($mode);
        }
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

    function azl_mysql_name($name): string
    {
        return '`' . str_replace('`', '``', (string) $name) . '`';
    }

    function azl_mysql_query($query, ?\mysqli $link, bool $whole)
    {
        if ($link === null) {
            return false;
        }
        return azl_mysql_try($whole ? 'mysql_query' : 'mysql_unbuffered_query', static function () use ($query, $link, $whole) {
            AzlMysql::$sending ??= new \WeakMap();
            $before = isset(AzlMysql::$sending[$link]) ? AzlMysql::$sending[$link]->get() : null;
            if ($before !== null) {
                // The rows that nobody read are in the way of the next query; PHP 5 threw them away.
                try {
                    $before->free();
                } catch (\Error $free) {
                    // It is free already.
                }
                unset(AzlMysql::$sending[$link]);
            }
            $query = (string) $query;
            $result = $query === '' ? false : $link->query($query, $whole ? MYSQLI_STORE_RESULT : MYSQLI_USE_RESULT);
            if (!$whole && $result instanceof \mysqli_result) {
                AzlMysql::$sending[$link] = \WeakReference::create($result);
            }
            return $result;
        });
    }

    /** One field of a result, as mysqli describes it. */
    function azl_mysql_field($result, $at, string $name): ?object
    {
        $result = azl_mysql_result($result, $name);
        if ($result === null) {
            return null;
        }
        return azl_mysql_try($name, static function () use ($result, $at, $name) {
            if ($at >= 0 && $at < $result->field_count) {
                return $result->fetch_field_direct((int) $at);
            }
            trigger_error("$name(): Field $at is invalid for MySQL result", E_USER_WARNING);
            return null;
        }) ?: null;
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

    if (azl_compat_wants('mysql_connect')) {
        function mysql_connect($server = null, $user = null, #[\SensitiveParameter] $password = null, $newLink = false, $flags = 0)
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
            $link = azl_mysql_open($host === '' ? 'localhost' : $host, (string) $user, (string) $password, $port ?? (int) (ini_get('mysqli.default_port') ?: 3306), $socket, (int) $flags);
            if ($link === null) {
                // Never the password: only what the database says.
                trigger_error('mysql_connect(): ' . AzlMysql::$refused, E_USER_WARNING);
                return false;
            }
            AzlMysql::$open[$key] = $link;
            return AzlMysql::$last = $link;
        }
    }

    if (azl_compat_wants('mysql_pconnect')) {
        function mysql_pconnect($server = null, $user = null, #[\SensitiveParameter] $password = null, $flags = 0)
        {
            return mysql_connect($server, $user, $password, false, $flags);
        }
    }

    if (azl_compat_wants('mysql_close')) {
        function mysql_close($link = null)
        {
            $link ??= AzlMysql::$last;
            if (!$link instanceof \mysqli) {
                return false;
            }
            AzlMysql::$open = array_filter(AzlMysql::$open, static fn (\mysqli $known) => $known !== $link);
            AzlMysql::$last = AzlMysql::$last === $link ? null : AzlMysql::$last;
            return azl_mysql_try('mysql_close', static fn () => $link->close());
        }
    }

    if (azl_compat_wants('mysql_select_db')) {
        function mysql_select_db($database, $link = null)
        {
            $link = azl_mysql_link($link, 'mysql_select_db');
            return $link === null ? false : azl_mysql_try('mysql_select_db', static fn () => $link->select_db((string) $database));
        }
    }

    if (azl_compat_wants('mysql_query')) {
        function mysql_query($query, $link = null)
        {
            return azl_mysql_query($query, azl_mysql_link($link, 'mysql_query'), true);
        }
    }

    if (azl_compat_wants('mysql_unbuffered_query')) {
        function mysql_unbuffered_query($query, $link = null)
        {
            return azl_mysql_query($query, azl_mysql_link($link, 'mysql_unbuffered_query'), false);
        }
    }

    if (azl_compat_wants('mysql_db_query')) {
        function mysql_db_query($database, $query, $link = null)
        {
            return mysql_select_db($database, $link) ? mysql_query($query, $link) : false;
        }
    }

    if (azl_compat_wants('mysql_fetch_array')) {
        function mysql_fetch_array($result, $type = MYSQL_BOTH)
        {
            $result = azl_mysql_result($result, 'mysql_fetch_array');
            return $result === null ? false : (azl_mysql_try('mysql_fetch_array', static fn () => $result->fetch_array((int) $type)) ?? false);
        }
    }

    if (azl_compat_wants('mysql_fetch_assoc')) {
        function mysql_fetch_assoc($result)
        {
            $result = azl_mysql_result($result, 'mysql_fetch_assoc');
            return $result === null ? false : (azl_mysql_try('mysql_fetch_assoc', static fn () => $result->fetch_assoc()) ?? false);
        }
    }

    if (azl_compat_wants('mysql_fetch_row')) {
        function mysql_fetch_row($result)
        {
            $result = azl_mysql_result($result, 'mysql_fetch_row');
            return $result === null ? false : (azl_mysql_try('mysql_fetch_row', static fn () => $result->fetch_row()) ?? false);
        }
    }

    if (azl_compat_wants('mysql_fetch_object')) {
        function mysql_fetch_object($result, $class = 'stdClass', $params = [])
        {
            $result = azl_mysql_result($result, 'mysql_fetch_object');
            return $result === null ? false : (azl_mysql_try('mysql_fetch_object', static fn () => $params ? $result->fetch_object($class, $params) : $result->fetch_object($class)) ?? false);
        }
    }

    if (azl_compat_wants('mysql_fetch_lengths')) {
        function mysql_fetch_lengths($result)
        {
            $result = azl_mysql_result($result, 'mysql_fetch_lengths');
            return $result === null ? false : (azl_mysql_try('mysql_fetch_lengths', static fn () => $result->lengths) ?? false);
        }
    }

    if (azl_compat_wants('mysql_result')) {
        function mysql_result($result, $row = 0, $field = 0)
        {
            $result = azl_mysql_result($result, 'mysql_result');
            if ($result === null) {
                return false;
            }
            return azl_mysql_try('mysql_result', static function () use ($result, $row, $field) {
                if ($row < 0 || $row >= $result->num_rows || !$result->data_seek((int) $row)) {
                    trigger_error("mysql_result(): Unable to jump to row $row", E_USER_WARNING);
                    return false;
                }
                $values = $result->fetch_row();
                foreach ($result->fetch_fields() as $at => $known) {
                    // A text is a name, also '1'.
                    $names = [strtolower($known->name), strtolower("$known->table.$known->name")];
                    if (is_string($field) ? in_array(strtolower($field), $names, true) : $at === (int) $field) {
                        return $values[$at];
                    }
                }
                trigger_error("mysql_result(): $field not found in MySQL result", E_USER_WARNING);
                return false;
            });
        }
    }

    if (azl_compat_wants('mysql_num_rows')) {
        function mysql_num_rows($result)
        {
            $result = azl_mysql_result($result, 'mysql_num_rows');
            return $result === null ? false : (azl_mysql_try('mysql_num_rows', static fn () => $result->num_rows) ?? false);
        }
    }

    if (azl_compat_wants('mysql_num_fields')) {
        function mysql_num_fields($result)
        {
            $result = azl_mysql_result($result, 'mysql_num_fields');
            return $result === null ? false : (azl_mysql_try('mysql_num_fields', static fn () => $result->field_count) ?? false);
        }
    }

    if (azl_compat_wants('mysql_data_seek')) {
        function mysql_data_seek($result, $row)
        {
            $result = azl_mysql_result($result, 'mysql_data_seek');
            return $result === null ? false : (azl_mysql_try('mysql_data_seek', static fn () => $result->data_seek((int) $row)) ?? false);
        }
    }

    if (azl_compat_wants('mysql_free_result')) {
        function mysql_free_result($result)
        {
            $result = azl_mysql_result($result, 'mysql_free_result');
            return $result !== null && azl_mysql_try('mysql_free_result', static function () use ($result) {
                // Read first: a result that is free already is an error.
                $result->field_count;
                $result->free();
                return true;
            });
        }
    }

    if (azl_compat_wants('mysql_affected_rows')) {
        function mysql_affected_rows($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_affected_rows');
            return $link === null ? -1 : azl_mysql_try('mysql_affected_rows', static fn () => $link->affected_rows);
        }
    }

    if (azl_compat_wants('mysql_insert_id')) {
        function mysql_insert_id($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_insert_id');
            return $link === null ? false : azl_mysql_try('mysql_insert_id', static fn () => $link->insert_id);
        }
    }

    if (azl_compat_wants('mysql_error')) {
        function mysql_error($link = null)
        {
            $link ??= AzlMysql::$last;
            return $link instanceof \mysqli ? azl_mysql_try('mysql_error', static fn () => $link->error) : (string) AzlMysql::$refused;
        }
    }

    if (azl_compat_wants('mysql_errno')) {
        function mysql_errno($link = null)
        {
            $link ??= AzlMysql::$last;
            return $link instanceof \mysqli ? azl_mysql_try('mysql_errno', static fn () => $link->errno) : AzlMysql::$refusedNumber;
        }
    }

    if (azl_compat_wants('mysql_real_escape_string')) {
        function mysql_real_escape_string($text, $link = null)
        {
            $link = azl_mysql_link($link, 'mysql_real_escape_string');
            return $link === null ? false : azl_mysql_try('mysql_real_escape_string', static fn () => $link->real_escape_string((string) $text));
        }
    }

    if (azl_compat_wants('mysql_escape_string')) {
        function mysql_escape_string($text)
        {
            return strtr((string) $text, ["\0" => '\\0', "\n" => '\\n', "\r" => '\\r', '\\' => '\\\\', "'" => "\\'", '"' => '\\"', "\x1a" => '\\Z']);
        }
    }

    if (azl_compat_wants('mysql_set_charset')) {
        function mysql_set_charset($charset, $link = null)
        {
            $link = azl_mysql_link($link, 'mysql_set_charset');
            return $link === null ? false : azl_mysql_try('mysql_set_charset', static fn () => $link->set_charset((string) $charset));
        }
    }

    if (azl_compat_wants('mysql_client_encoding')) {
        function mysql_client_encoding($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_client_encoding');
            return $link === null ? false : azl_mysql_try('mysql_client_encoding', static fn () => $link->character_set_name());
        }
    }

    if (azl_compat_wants('mysql_ping')) {
        function mysql_ping($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_ping');
            return $link === null ? false : azl_mysql_try('mysql_ping', static fn () => $link->query('SELECT 1') !== false);
        }
    }

    if (azl_compat_wants('mysql_stat')) {
        function mysql_stat($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_stat');
            return $link === null ? false : azl_mysql_try('mysql_stat', static fn () => $link->stat());
        }
    }

    if (azl_compat_wants('mysql_info')) {
        function mysql_info($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_info');
            return $link === null ? false : azl_mysql_try('mysql_info', static fn () => $link->info ?? false);
        }
    }

    if (azl_compat_wants('mysql_thread_id')) {
        function mysql_thread_id($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_thread_id');
            return $link === null ? false : azl_mysql_try('mysql_thread_id', static fn () => $link->thread_id);
        }
    }

    if (azl_compat_wants('mysql_get_server_info')) {
        function mysql_get_server_info($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_get_server_info');
            return $link === null ? false : azl_mysql_try('mysql_get_server_info', static fn () => $link->server_info);
        }
    }

    if (azl_compat_wants('mysql_get_host_info')) {
        function mysql_get_host_info($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_get_host_info');
            return $link === null ? false : azl_mysql_try('mysql_get_host_info', static fn () => $link->host_info);
        }
    }

    if (azl_compat_wants('mysql_get_proto_info')) {
        function mysql_get_proto_info($link = null)
        {
            $link = azl_mysql_link($link, 'mysql_get_proto_info');
            return $link === null ? false : azl_mysql_try('mysql_get_proto_info', static fn () => $link->protocol_version);
        }
    }

    if (azl_compat_wants('mysql_get_client_info')) {
        function mysql_get_client_info()
        {
            return mysqli_get_client_info();
        }
    }

    if (azl_compat_wants('mysql_list_dbs')) {
        function mysql_list_dbs($link = null)
        {
            return mysql_query('SHOW DATABASES', $link);
        }
    }

    if (azl_compat_wants('mysql_list_tables')) {
        function mysql_list_tables($database, $link = null)
        {
            return mysql_query('SHOW TABLES FROM ' . azl_mysql_name($database), $link);
        }
    }

    if (azl_compat_wants('mysql_list_fields')) {
        function mysql_list_fields($database, $table, $link = null)
        {
            return mysql_query('SELECT * FROM ' . azl_mysql_name($database) . '.' . azl_mysql_name($table) . ' LIMIT 0', $link);
        }
    }

    if (azl_compat_wants('mysql_list_processes')) {
        function mysql_list_processes($link = null)
        {
            return mysql_query('SHOW PROCESSLIST', $link);
        }
    }

    if (azl_compat_wants('mysql_db_name')) {
        function mysql_db_name($result, $row, $field = 0)
        {
            return mysql_result($result, $row, $field);
        }
    }

    if (azl_compat_wants('mysql_tablename')) {
        function mysql_tablename($result, $row)
        {
            return mysql_result($result, $row, 0);
        }
    }

    if (azl_compat_wants('mysql_create_db')) {
        function mysql_create_db($database, $link = null)
        {
            return mysql_query('CREATE DATABASE ' . azl_mysql_name($database), $link);
        }
    }

    if (azl_compat_wants('mysql_drop_db')) {
        function mysql_drop_db($database, $link = null)
        {
            return mysql_query('DROP DATABASE ' . azl_mysql_name($database), $link);
        }
    }

    if (azl_compat_wants('mysql_field_seek')) {
        function mysql_field_seek($result, $field)
        {
            $result = azl_mysql_result($result, 'mysql_field_seek');
            return $result === null ? false : (azl_mysql_try('mysql_field_seek', static fn () => $result->field_seek((int) $field)) ?? false);
        }
    }

    if (azl_compat_wants('mysql_field_name')) {
        function mysql_field_name($result, $at)
        {
            return azl_mysql_field($result, $at, 'mysql_field_name')?->name ?? false;
        }
    }

    if (azl_compat_wants('mysql_field_table')) {
        function mysql_field_table($result, $at)
        {
            return azl_mysql_field($result, $at, 'mysql_field_table')?->table ?? false;
        }
    }

    if (azl_compat_wants('mysql_field_len')) {
        function mysql_field_len($result, $at)
        {
            return azl_mysql_field($result, $at, 'mysql_field_len')?->length ?? false;
        }
    }

    if (azl_compat_wants('mysql_field_type')) {
        function mysql_field_type($result, $at)
        {
            $field = azl_mysql_field($result, $at, 'mysql_field_type');
            return $field === null ? false : azl_mysql_type($field);
        }
    }

    if (azl_compat_wants('mysql_field_flags')) {
        function mysql_field_flags($result, $at)
        {
            $field = azl_mysql_field($result, $at, 'mysql_field_flags');
            if ($field === null) {
                return false;
            }
            $names = [1 => 'not_null', 2 => 'primary_key', 4 => 'unique_key', 8 => 'multiple_key', 16 => 'blob', 32 => 'unsigned', 64 => 'zerofill', 128 => 'binary', 256 => 'enum', 512 => 'auto_increment', 1024 => 'timestamp', 2048 => 'set'];
            return implode(' ', array_filter($names, static fn ($bit) => ($field->flags & $bit) !== 0, ARRAY_FILTER_USE_KEY));
        }
    }

    if (azl_compat_wants('mysql_fetch_field')) {
        function mysql_fetch_field($result, $at = null)
        {
            if ($at === null) {
                $result = azl_mysql_result($result, 'mysql_fetch_field');
                $field = $result === null ? null : (azl_mysql_try('mysql_fetch_field', static fn () => $result->fetch_field()) ?: null);
            } else {
                $field = azl_mysql_field($result, $at, 'mysql_fetch_field');
            }
            if ($field === null) {
                return false;
            }
            $has = static fn (int $bit) => ($field->flags & $bit) !== 0 ? 1 : 0;
            return (object) [
                'name' => $field->name, 'table' => $field->table, 'def' => '', 'max_length' => $field->max_length ?? 0, 'not_null' => $has(1), 'primary_key' => $has(2), 'multiple_key' => $has(8), 'unique_key' => $has(4),
                'numeric' => in_array(azl_mysql_type($field), ['int', 'real', 'year'], true) ? 1 : 0, 'blob' => $has(16), 'type' => azl_mysql_type($field), 'unsigned' => $has(32), 'zerofill' => $has(64),
            ];
        }
    }

    if (azl_compat_wants('mysql')) {
        function mysql($database, $query, $link = null)
        {
            return mysql_db_query($database, $query, $link);
        }
    }

    if (azl_compat_wants('mysql_selectdb')) {
        function mysql_selectdb($database, $link = null)
        {
            return mysql_select_db($database, $link);
        }
    }

    if (azl_compat_wants('mysql_freeresult')) {
        function mysql_freeresult($result)
        {
            return mysql_free_result($result);
        }
    }

    if (azl_compat_wants('mysql_numrows')) {
        function mysql_numrows($result)
        {
            return mysql_num_rows($result);
        }
    }

    if (azl_compat_wants('mysql_numfields')) {
        function mysql_numfields($result)
        {
            return mysql_num_fields($result);
        }
    }

    if (azl_compat_wants('mysql_fieldname')) {
        function mysql_fieldname($result, $at)
        {
            return mysql_field_name($result, $at);
        }
    }

    if (azl_compat_wants('mysql_fieldtable')) {
        function mysql_fieldtable($result, $at)
        {
            return mysql_field_table($result, $at);
        }
    }

    if (azl_compat_wants('mysql_fieldlen')) {
        function mysql_fieldlen($result, $at)
        {
            return mysql_field_len($result, $at);
        }
    }

    if (azl_compat_wants('mysql_fieldtype')) {
        function mysql_fieldtype($result, $at)
        {
            return mysql_field_type($result, $at);
        }
    }

    if (azl_compat_wants('mysql_fieldflags')) {
        function mysql_fieldflags($result, $at)
        {
            return mysql_field_flags($result, $at);
        }
    }

    if (azl_compat_wants('mysql_listdbs')) {
        function mysql_listdbs($link = null)
        {
            return mysql_list_dbs($link);
        }
    }

    if (azl_compat_wants('mysql_listtables')) {
        function mysql_listtables($database, $link = null)
        {
            return mysql_list_tables($database, $link);
        }
    }

    if (azl_compat_wants('mysql_listfields')) {
        function mysql_listfields($database, $table, $link = null)
        {
            return mysql_list_fields($database, $table, $link);
        }
    }

    if (azl_compat_wants('mysql_dbname')) {
        function mysql_dbname($result, $row, $field = 0)
        {
            return mysql_db_name($result, $row, $field);
        }
    }

    if (azl_compat_wants('mysql_table_name')) {
        function mysql_table_name($result, $row)
        {
            return mysql_tablename($result, $row);
        }
    }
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

/** `==` of PHP 7: a number and a text that is none are compared as numbers; every other pair compares as in PHP 8. */
function same($one, $two): bool
{
    if ((\is_int($one) || \is_float($one)) && \is_string($two) && !\is_numeric($two)) {
        return $one == (float) $two;
    }
    if ((\is_int($two) || \is_float($two)) && \is_string($one) && !\is_numeric($one)) {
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
