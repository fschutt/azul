<?php
// The one-off setup of this site (run.setup in azproxy.json). The app runner starts it before the app and hands it one JSON object on the
// standard input: {"do": "check" | "setup" | "password", "id", "holder", "issued", "lease_seconds", "site", "values": {}, "secrets": {}}.
// No visitor can call it. It ends with 0 (the site is set up), 3 (the database is empty), 4 (another server is at it), 5 (there is
// something in the database that it did not make) or 1; its last line that starts with "setup: " is what the owner reads.
//
// Who sets the site up stands in the table azl_setup of the database, in one row for each site, before anything else is made. So it happens
// once, also when two servers start at the same moment, and one that was cut off goes on from the beginning. Only then are tables dropped, and
// only its own half-made ones: they were not there when it began, and the row names them. While a setup runs, the data of the
// site carries a mark. A site that works and has none was brought by somebody else, and is left as it is.
if (PHP_SAPI !== 'cli') {
    http_response_code(404);
    exit;
}
error_reporting(E_ALL & ~E_DEPRECATED & ~E_NOTICE & ~E_WARNING);
@set_time_limit(0);

const AZL_SET_UP = 0;
const AZL_FAILED = 1;
const AZL_EMPTY = 3;
const AZL_BUSY = 4;
const AZL_TAKEN = 5;
const AZL_UNSURE = 6;

/** Ends the setup with a sentence for the owner, and with one of the codes above. */
final class AzlEnd extends Exception
{
    public function __construct(string $why, public readonly int $end = AZL_FAILED)
    {
        parent::__construct($why);
    }
}

/** The database of the site, as far as the setup needs it. */
interface AzlDb
{
    /** The rows of a query, each a list of texts. */
    public function rows(string $sql): array;

    /** Runs a statement, and throws what the database says when it refuses. */
    public function run(string $sql): void;

    public function quote(string $text): string;

    /** The names of all tables. */
    public function tables(): array;

    /** The clock of the database, which all servers share, in seconds since 1970. */
    public function now(): int;
}

/** The setup of one kind of app. */
interface AzlApp
{
    /**
     * Connects to the database. An app that looks at its tables while it starts, and ends the process when it finds only half of them, calls
     * `$first` with the database before that look: it takes away what a setup that was cut off left. It may be called more than once.
     */
    public function open(string $do, array $values, callable $first): AzlDb;

    /** How the names of its tables begin, in small letters: two sites in one database have two. Empty when every table is the app's. */
    public function prefix(): string;

    /** Of the names of all tables, the ones of this app. */
    public function own(array $tables): array;

    /** Whether the tables are a site that works, with somebody who can sign in. */
    public function is_site(array $own): bool;

    /** Looks at the values before anything is changed; a wrong one ends the setup with a sentence. */
    public function look(array &$values, array $secrets): void;

    /** Whether the tables are a site that only needs its first admin: a setup adds one and takes nothing away. */
    public function can_finish(array $own): bool;

    /** The table that carries the mark of a setup under way. Every backup of such a site has the table, and none has the mark. */
    public function mark_table(): string;

    public function is_marked(array $own): bool;

    public function unmark(): void;

    /**
     * Makes the site, with the mark in it before anything else is written. `$fresh`: the database was empty. `$tables` gets every statement
     * before it runs. Returns the sentence for the owner.
     */
    public function make(array $values, array $secrets, bool $fresh, AzlTables $tables): string;

    /**
     * Gives an admin a new password. Returns the sentence for the owner. Hands `$stands` to azl_write, which writes the password.
     */
    public function password(array $values, array $secrets, callable $stands): string;
}

/** A database that PDO reaches: MySQL, MariaDB or a file of SQLite. */
final class AzlPdo implements AzlDb
{
    public function __construct(public readonly PDO $pdo)
    {
        $pdo->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
    }

    public static function mysql(string $host, string $port, string $name, string $user, string $password): AzlPdo
    {
        return new AzlPdo(new PDO("mysql:host=$host;port=" . ($port === '' ? '3306' : $port) . ";dbname=$name;charset=utf8mb4", $user, $password));
    }

    private function is_sqlite(): bool
    {
        return $this->pdo->getAttribute(PDO::ATTR_DRIVER_NAME) === 'sqlite';
    }

    public function rows(string $sql): array
    {
        return $this->pdo->query($sql)->fetchAll(PDO::FETCH_NUM);
    }

    public function run(string $sql): void
    {
        $this->pdo->exec($sql);
    }

    public function quote(string $text): string
    {
        return $this->pdo->quote($text);
    }

    public function tables(): array
    {
        return array_column($this->rows($this->is_sqlite() ? "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'" : 'SHOW TABLES'), 0);
    }

    public function now(): int
    {
        return $this->is_sqlite() ? (int) $this->rows("SELECT strftime('%s', 'now')")[0][0] : (int) $this->rows('SELECT UNIX_TIMESTAMP()')[0][0];
    }
}

/** The row that says who sets the site up. */
final class AzlMark
{
    private string $where;

    /** `$prefix`: how the tables of the site begin; null for a row that is about no tables. */
    public function __construct(private AzlDb $db, private string $site, private ?string $prefix)
    {
        $this->where = 'site = ' . $db->quote($site);
    }

    /** The row; null when nobody has begun. */
    public function read(): ?array
    {
        if (!in_array('azl_setup', $this->db->tables(), true)) {
            return null;
        }
        $rows = $this->db->rows("SELECT id, holder, state, began, fresh, made FROM azl_setup WHERE $this->where");
        if (!$rows) {
            return null;
        }
        $row = array_combine(['id', 'holder', 'state', 'began', 'fresh', 'made'], array_map('strval', array_slice(array_values($rows[0]), 0, 6)));
        $row['made'] = array_values(array_filter(explode("\n", $row['made']), 'strlen'));
        return $row;
    }

    public function is_mine(string $id, string $holder, string $state): bool
    {
        $row = $this->read();
        return $row !== null && $row['id'] === $id && $row['holder'] === $holder && $row['state'] === $state;
    }

    private function mine(string $id, string $holder): string
    {
        return "$this->where AND state = 'begun' AND id = " . $this->db->quote($id) . ' AND holder = ' . $this->db->quote($holder);
    }

    private function make_table(): void
    {
        $this->db->run('CREATE TABLE IF NOT EXISTS azl_setup (site VARCHAR(64) NOT NULL PRIMARY KEY, id VARCHAR(64) NOT NULL, holder VARCHAR(64) NOT NULL, state VARCHAR(8) NOT NULL, began BIGINT NOT NULL, fresh INT NOT NULL, made TEXT NOT NULL, table_prefix VARCHAR(64))');
    }

    /** Writes the row of an order. One that is there already stays; whatever else the database refuses is said in its words. */
    private function put(string $id, string $holder, int $began, bool $fresh): void
    {
        $this->make_table();
        try {
            $this->db->run('INSERT INTO azl_setup (site, id, holder, state, began, fresh, made, table_prefix) VALUES (' . $this->db->quote($this->site) . ', ' . $this->db->quote($id) . ', ' . $this->db->quote($holder) . ", 'begun', $began, " . ($fresh ? '1' : '0') . ", '', " . ($this->prefix === null ? 'NULL' : $this->db->quote($this->prefix)) . ')');
        } catch (Throwable $error) {
            if ($this->read() === null) {
                throw $error;
            }
        }
    }

    /** How the tables of the other sites in this database begin. */
    public function neighbours(): array
    {
        if (!in_array('azl_setup', $this->db->tables(), true)) {
            return [];
        }
        return array_map('strval', array_column($this->db->rows("SELECT table_prefix FROM azl_setup WHERE NOT ($this->where) AND table_prefix IS NOT NULL"), 0));
    }

    /** Takes the empty place. Of two servers one gets it. `$fresh`: the site has no table yet. */
    public function claim(string $id, string $holder, bool $fresh): bool
    {
        $this->put($id, $holder, $this->db->now(), $fresh);
        return $this->is_mine($id, $holder, 'begun');
    }

    /** Takes over what the row `$row` began. Of two servers one gets it. */
    public function take_over(array $row, string $id, string $holder): bool
    {
        $this->db->run('UPDATE azl_setup SET id = ' . $this->db->quote($id) . ', holder = ' . $this->db->quote($holder) . ', began = ' . $this->db->now() . " WHERE $this->where AND state = 'begun' AND holder = " . $this->db->quote($row['holder']) . ' AND began = ' . (int) $row['began']);
        return $this->is_mine($id, $holder, 'begun');
    }

    /** Writes down which tables this setup has made. */
    public function made(string $id, string $holder, array $tables): void
    {
        $this->db->run('UPDATE azl_setup SET made = ' . $this->db->quote(implode("\n", $tables)) . ' WHERE ' . $this->mine($id, $holder));
        $this->hold($id, $holder);
    }

    /** Ends a setup that is no longer the one of this server. */
    public function hold(string $id, string $holder): void
    {
        if (!$this->is_mine($id, $holder, 'begun')) {
            throw new AzlEnd('another server has taken the setup over');
        }
    }

    /**
     * The place of an order that every server gets and one carries out: null when this server is to do it, else the code and the words. An order
     * that was given before the last one is over: a server that was off for a while does not bring an old password back.
     */
    public function once(string $id, string $holder, int $issued): ?array
    {
        $this->make_table();
        $row = $this->read();
        if ($row === null) {
            $this->put($id, $holder, $issued, false);
        } elseif ($row['id'] !== $id && (int) $row['began'] < $issued) {
            $this->db->run('UPDATE azl_setup SET id = ' . $this->db->quote($id) . ', holder = ' . $this->db->quote($holder) . ", state = 'begun', began = $issued WHERE $this->where AND began < $issued");
        }
        $row = $this->read() ?? throw new AzlEnd('the line of the order is gone');
        if ($row['id'] !== $id) {
            return [AZL_FAILED, 'an order of ' . gmdate('Y-m-d H:i', (int) $row['began']) . ' UTC has set the password already, and this one is of ' . gmdate('Y-m-d H:i', $issued) . ' UTC: look at the clock of the computer that gives the order'];
        }
        if ($row['state'] === 'done') {
            return [AZL_SET_UP, 'this order was carried out'];
        }
        return $row['holder'] === $holder ? null : [AZL_BUSY, 'another server carries this order out'];
    }

    public function done(string $id, string $holder): bool
    {
        $this->db->run("UPDATE azl_setup SET state = 'done' WHERE " . $this->mine($id, $holder));
        return $this->is_mine($id, $holder, 'done');
    }

    public function give_back(string $id, string $holder): void
    {
        $this->db->run('DELETE FROM azl_setup WHERE ' . $this->mine($id, $holder));
    }
}

/**
 * The tables that a setup makes. An app hands every statement to `before` ahead of running it: the name of a new table is in the row before the
 * table is there. So a server can die at any moment, and the next one knows whose each table is. A table that was there already, or that comes
 * from another program meanwhile, is never written down.
 */
final class AzlTables
{
    private const NAME = '((?:[`"]?[\w$-]+[`"]?\s*\.\s*)?[`"]?[\w$-]+[`"]?)';

    private array $made = [];

    /** `$fresh`: the database was empty. Of a site that was there before the setup no table is ever dropped, so none is written down. */
    public function __construct(private AzlDb $db, private AzlMark $mark, private string $id, private string $holder, private bool $fresh)
    {
        $mark->made($id, $holder, []);
    }

    public function before(string $sql): void
    {
        if (preg_match('/^\s*CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?' . self::NAME . '/i', $sql, $found)) {
            $this->add([$found[1]]);
        } elseif (preg_match('/^\s*(?:RENAME\s+TABLE|ALTER\s+TABLE)\b/i', $sql) && preg_match_all('/' . self::NAME . '\s+(?:RENAME\s+)?(?:TO|AS)\s+' . self::NAME . '/i', $sql, $pairs, PREG_SET_ORDER)) {
            $this->add(array_column(array_filter($pairs, fn ($pair) => in_array(self::plain($pair[1]), $this->made, true)), 2));
        }
    }

    /** Ends the setup when another server has taken it over. */
    public function hold(): void
    {
        $this->mark->hold($this->id, $this->holder);
    }

    /** The name without quotes and without the one of the database, in small letters: some servers write it so. */
    private static function plain(string $name): string
    {
        $parts = explode('.', $name);
        return strtolower(trim(end($parts), " \n\r\t`\""));
    }

    private function add(array $names): void
    {
        $new = array_diff(array_map(self::plain(...), $names), $this->made);
        if (!$this->fresh || $new === []) {
            return;
        }
        $new = array_diff($new, array_map('strtolower', $this->db->tables()));
        if ($new !== []) {
            $this->made = [...$this->made, ...array_values($new)];
            $this->mark->made($this->id, $this->holder, $this->made);
        }
    }
}

/**
 * The tables of this site. With `wp_` and `wp_blog_` in one database, the second site has the tables that begin with the longer word: the first
 * neither counts them nor drops them.
 */
function azl_own(AzlApp $app, AzlDb $db): array
{
    $longer = array_filter(azl_mark($app, $db)->neighbours(), static fn ($prefix) => $prefix !== $app->prefix() && str_starts_with($prefix, $app->prefix()));
    $is_other = static fn ($table) => array_filter($longer, static fn ($prefix) => str_starts_with(strtolower((string) $table), $prefix)) !== [];
    return array_values(array_filter($app->own($db->tables()), static fn ($table) => $table !== 'azl_setup' && !$is_other($table)));
}

function azl_mark(AzlApp $app, AzlDb $db): AzlMark
{
    return new AzlMark($db, hash('sha256', 'tables ' . $app->prefix()), $app->prefix());
}

/** What the database holds: a code, and the words for it. */
function azl_stand(AzlApp $app, AzlDb $db, ?array $row): array
{
    $own = azl_own($app, $db);
    if ($row !== null && $row['state'] === 'begun') {
        return $own !== [] && $app->is_site($own) && !$app->is_marked($own) ? [AZL_SET_UP, 'the site is there', $own] : [AZL_BUSY, 'a setup of this site began and has not ended', $own];
    }
    if ($own === []) {
        return $row === null ? [AZL_EMPTY, 'the database is empty', $own] : [AZL_TAKEN, 'this site was set up once, and its tables are gone: bring them back from a backup, or give the site an empty database', $own];
    }
    if ($app->is_site($own)) {
        // The mark goes when the setup is done. One that could not be removed then goes now, or at the next look.
        if ($row !== null && $app->is_marked($own)) {
            azl_unmark($app);
        }
        return [AZL_SET_UP, 'the site is there', $own];
    }
    if ($app->can_finish($own)) {
        // Set up once, and its people went away since: that is the owner's doing.
        return $row === null ? [AZL_EMPTY, 'the tables are there, and nobody can sign in yet', $own] : [AZL_SET_UP, 'the site is there', $own];
    }
    return [AZL_TAKEN, 'the database holds tables of an unfinished site that this setup did not make: finish it where it comes from, or give the site an empty database', $own];
}

/** Removes the mark. The site is set up with it and without it, so trouble here does not end the setup. */
function azl_unmark(AzlApp $app): void
{
    try {
        $app->unmark();
    } catch (Throwable) {
    }
}

/**
 * Takes over a setup that began and has not ended, and drops the tables it left. Returns its row. While another server may still be at it, the
 * run ends here.
 */
function azl_take_over(AzlApp $app, AzlDb $db, array $input, array $row, array $own): array
{
    [$id, $holder] = [(string) $input['id'], (string) $input['holder']];
    $mark = azl_mark($app, $db);
    if ($row['holder'] !== $holder && $db->now() < (int) $row['began'] + (int) $input['lease_seconds']) {
        throw new AzlEnd('another server sets the site up', AZL_BUSY);
    }
    // Looked at before anything is changed, and again when the place is taken.
    azl_left($app, $db, $row, $own);
    if (!$mark->take_over($row, $id, $holder)) {
        throw new AzlEnd('another server sets the site up', AZL_BUSY);
    }
    $row = $mark->read() ?? throw new AzlEnd('the line of the setup is gone');
    azl_drop($app, $db, azl_left($app, $db, $row, azl_own($app, $db)), static fn () => $mark->hold($id, $holder));
    return $row;
}

/**
 * Takes away what a setup that was cut off left, before the app itself looks at its tables. An app can refuse to start on half of them: then
 * no later setup would come as far as `azl_setup`, and the site could never be set up.
 */
function azl_clear(AzlApp $app, AzlDb $db, array $input): void
{
    $row = azl_mark($app, $db)->read();
    [$code, , $own] = azl_stand($app, $db, $row);
    if ($code === AZL_BUSY && $own !== []) {
        azl_take_over($app, $db, $input, $row, $own);
    }
}

function azl_setup(AzlApp $app, AzlDb $db, array $input): array
{
    [$id, $holder, $values, $secrets] = [(string) $input['id'], (string) $input['holder'], $input['values'], $input['secrets']];
    $mark = azl_mark($app, $db);
    $row = $mark->read();
    [$code, $said, $own] = azl_stand($app, $db, $row);
    if ($code === AZL_SET_UP) {
        return $row !== null && $row['id'] === $id && $row['state'] === 'done' ? [AZL_SET_UP, 'the site is set up'] : [AZL_TAKEN, 'the site was there already and is left as it is'];
    }
    if ($code === AZL_TAKEN) {
        return [$code, $said];
    }
    $app->look($values, $secrets);
    if ($code === AZL_EMPTY) {
        $fresh = $own === [];
        if (!$mark->claim($id, $holder, $fresh)) {
            return [AZL_BUSY, 'another server sets the site up'];
        }
        // Somebody may have put a site there between the look and the claim.
        if ($fresh && azl_own($app, $db) !== []) {
            $mark->give_back($id, $holder);
            return [AZL_BUSY, 'something else fills the database'];
        }
    } else {
        $fresh = azl_take_over($app, $db, $input, $row, $own)['fresh'] === '1';
    }
    $said = $app->make($values, $secrets, $fresh, new AzlTables($db, $mark, $id, $holder, $fresh));
    if (!$app->is_site(azl_own($app, $db))) {
        return [AZL_FAILED, 'the setup ran, and the site is not there'];
    }
    if (!$mark->done($id, $holder)) {
        return [AZL_BUSY, 'another server has taken the setup over'];
    }
    azl_unmark($app);
    return [AZL_SET_UP, $said];
}

/**
 * Gives an admin a new password, once for an order. A try that failed changed nothing, and the same order may be tried again. `$code` is the one
 * of the process: an app can end it by itself, also when the password is set already.
 */
function azl_password(AzlApp $app, AzlDb $db, array $input, int &$code): array
{
    [$id, $holder] = [(string) $input['id'], (string) $input['holder']];
    $mark = new AzlMark($db, hash('sha256', 'password of ' . $app->prefix()), null);
    $over = $mark->once($id, $holder, (int) $input['issued']);
    if ($over !== null) {
        return $over;
    }
    $stands = static function (int $now) use (&$code): void {
        $code = $now;
    };
    $said = null;
    try {
        $said = $app->password($input['values'], $input['secrets'], $stands);
        $stands(AZL_SET_UP);
        // The same order once more would set the same password.
        $mark->done($id, $holder);
    } catch (Throwable $error) {
        if ($code === AZL_FAILED) {
            throw $error;
        }
        $said ??= ($code === AZL_SET_UP ? 'the password is set; who was signed in may still be: ' : 'nobody can say whether the new password holds: ') . azl_why($error);
    }
    return [$code, $said];
}

/**
 * Writes a password with `$write`, and finds out by `$read`, the hash that the database holds, what became of it. An app can fail, or end the
 * process, before the password is written and after it: from the write to the look after it nobody can say which of the two holds.
 */
function azl_write(callable $stands, callable $write, callable $read): void
{
    $before = $read();
    if ($before === '') {
        throw new AzlEnd('the database does not answer, and nothing was changed');
    }
    $stands(AZL_UNSURE);
    $trouble = null;
    try {
        $write();
    } catch (Throwable $error) {
        $trouble = $error;
    }
    $after = $read();
    if ($after === '') {
        throw $trouble ?? new AzlEnd('the database does not answer');
    }
    // Every hash has a salt of its own: the same password would give another one.
    $stands($after === $before ? AZL_FAILED : AZL_SET_UP);
    if ($trouble !== null) {
        throw $trouble;
    }
    if ($after === $before) {
        throw new AzlEnd('the database did not take the new password, and the old one holds');
    }
}

function azl_name(string $table): string
{
    return '`' . str_replace('`', '``', $table) . '`';
}

/**
 * The tables that are there after a setup was cut off, when it made all of them. One that it did not write down, or that holds something in a
 * site without the mark, can be somebody else's: then nothing is dropped, and the owner is asked.
 */
function azl_left(AzlApp $app, AzlDb $db, array $row, array $own): array
{
    if ($row['fresh'] !== '1') {
        return [];
    }
    $is_marked = $app->is_marked($own);
    $is_other = static fn ($table) => !in_array(strtolower((string) $table), $row['made'], true) || (!$is_marked && $db->rows('SELECT 1 FROM ' . azl_name($table) . ' LIMIT 1') !== []);
    $others = array_values(array_filter($own, $is_other));
    if ($others !== []) {
        throw new AzlEnd('a setup of this site was cut off, and it did not make these tables: ' . implode(', ', array_slice($others, 0, 3)) . (count($others) > 3 ? ' and ' . (count($others) - 3) . ' more' : '') . '. Nothing was dropped: give the site an empty database, or bring back all of the site that was there');
    }
    return $own;
}

/**
 * Drops the tables that a setup of this file left half-made; keys between them can ask for more than one round. The one with the mark is the
 * last: a cut in the middle is known by it.
 */
function azl_drop(AzlApp $app, AzlDb $db, array $tables, callable $hold): void
{
    $last = array_values(array_filter($tables, static fn ($table) => strcasecmp($table, $app->mark_table()) === 0));
    foreach ([array_values(array_diff($tables, $last)), $last] as $tables) {
        for ($round = 0; $tables !== [] && $round < 20; $round++) {
            $left = [];
            foreach ($tables as $table) {
                $hold();
                try {
                    $db->run('DROP TABLE ' . azl_name($table));
                } catch (Throwable) {
                    $left[] = $table;
                }
            }
            $tables = $left;
        }
        if ($tables !== []) {
            throw new AzlEnd('tables of a setup that was cut off cannot be removed: ' . implode(', ', array_slice($tables, 0, 3)));
        }
    }
}

/** A message without what looks like a value: a database quotes what a statement held, and that can be an address or the hash of a password. */
function azl_plain(string $text): string
{
    $text = (string) preg_replace_callback("/'([^']*)'/", static fn ($found) => preg_match('/^[A-Za-z0-9_.]{1,64}$/D', $found[1]) ? $found[0] : "'...'", $text);
    return (string) preg_replace('/\S*[@$]\S*/', '...', $text);
}

/** What went wrong, for the owner. Of a database only what the driver says: some libraries put the whole statement into the message. */
function azl_why(Throwable $error): string
{
    if ($error instanceof AzlEnd) {
        return $error->getMessage();
    }
    if ($error instanceof PDOException) {
        $info = is_array($error->errorInfo) ? $error->errorInfo : [(string) $error->getCode()];
        return 'the database refused a statement: ' . azl_plain(implode(' ', array_map('strval', array_filter($info, 'is_scalar'))));
    }
    return get_class($error) . ': ' . azl_plain($error->getMessage());
}

function azl_text(array $values, string $name, string $else): string
{
    $text = trim((string) ($values[$name] ?? ''));
    return $text === '' ? $else : $text;
}

/** Reads the call, does it, and ends the process with the code. Whatever goes wrong on the way ends it with 1. */
function azl_main(AzlApp $app): void
{
    $code = AZL_FAILED;
    // An app that ends the process by itself, with a page about its trouble, has not set anything up.
    register_shutdown_function(static function () use (&$code): void {
        exit($code);
    });
    $input = json_decode((string) stream_get_contents(STDIN), true);
    if (!is_array($input) || !in_array($input['do'] ?? null, ['check', 'setup', 'password'], true)) {
        echo "setup: this program is called by the app runner\n";
        exit;
    }
    $input['values'] = array_map('strval', (array) ($input['values'] ?? []));
    $input['secrets'] = array_map('strval', (array) ($input['secrets'] ?? []));
    $input['values']['site'] = (string) ($input['site'] ?? 'localhost');
    // An app takes its address from the request; here there is none.
    $_SERVER = ['HTTP_HOST' => $input['values']['site'], 'SERVER_NAME' => $input['values']['site'], 'HTTPS' => 'on', 'SERVER_PORT' => '443', 'REQUEST_URI' => '/', 'REQUEST_METHOD' => 'GET', 'REMOTE_ADDR' => '127.0.0.1'] + $_SERVER;
    // What the app prints on the way is not for the log: it can hold anything.
    ob_start();
    try {
        $first = static function (AzlDb $db) use ($app, $input): void {
            if ($input['do'] === 'setup') {
                azl_clear($app, $db, $input);
            }
        };
        $db = $app->open($input['do'], $input['values'], $first);
        if ($input['do'] === 'setup') {
            [$end, $said] = azl_setup($app, $db, $input);
        } else {
            [$end, $said] = azl_stand($app, $db, azl_mark($app, $db)->read());
            if ($input['do'] === 'password') {
                [$end, $said] = $end === AZL_SET_UP ? azl_password($app, $db, $input, $code) : [AZL_FAILED, $said];
            }
        }
    } catch (Throwable $error) {
        [$end, $said] = [$error instanceof AzlEnd ? $error->end : AZL_FAILED, azl_why($error)];
    }
    while (ob_get_level() > 0) {
        ob_end_clean();
    }
    foreach ($input['secrets'] as $secret) {
        if ($secret !== '') {
            $said = str_replace($secret, '***', $said);
        }
    }
    echo 'setup: ' . mb_strcut(trim((string) preg_replace('/\s+/', ' ', strip_tags($said))), 0, 300) . "\n";
    $code = $end;
    exit;
}
?>
