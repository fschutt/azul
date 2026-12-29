<?php
// A server dies at each statement of a setup in turn; the next setup has to finish the site, and never drops what somebody else brought.
// php libs/sdt/setup/cut_test.php (needs pdo_sqlite and posix; the app below stands in for a real one)

/** The app part, put behind shared.php in a process of its own. DIE_AT: the statement before which the process is killed. */
const APP = <<<'PHP'

final class DyingDb implements AzlDb
{
    private int $count = 0;
    public ?AzlTables $watch = null;
    public function __construct(private AzlPdo $db) {}
    private function step(string $sql): void
    {
        $this->watch?->before($sql);
        if (++$this->count === (int) getenv('DIE_AT')) {
            posix_kill(getmypid(), SIGKILL);
        }
    }
    public function rows(string $sql): array { $this->step($sql); return $this->db->rows($sql); }
    public function run(string $sql): void { $this->step($sql); $this->db->run($sql); }
    public function quote(string $text): string { return $this->db->quote($text); }
    public function tables(): array { return $this->db->tables(); }
    public function now(): int { return $this->db->now(); }
}

final class Stand implements AzlApp
{
    private DyingDb $db;
    public function open(string $do, array $values, callable $first): AzlDb
    {
        $this->db = new DyingDb(new AzlPdo(new PDO('sqlite:' . getenv('DB'))));
        if ($do === 'setup') {
            $first($this->db);
            // As WordPress does it: the app ends the process by itself when it finds its tables half made.
            if (in_array('options', $this->db->tables(), true) && $this->db->rows("SELECT 1 FROM options WHERE name = 'title'") === []) {
                exit;
            }
        }
        return $this->db;
    }
    public function prefix(): string { return ''; }
    public function own(array $tables): array { return $tables; }
    public function is_site(array $own): bool { return in_array('users', $own, true) && $this->db->rows('SELECT 1 FROM users') !== []; }
    public function look(array &$values, array $secrets): void {}
    public function can_finish(array $own): bool { return false; }
    public function mark_table(): string { return 'options'; }
    public function is_marked(array $own): bool { return in_array('options', $own, true) && $this->db->rows("SELECT 1 FROM options WHERE name = 'azl_setup'") !== []; }
    public function unmark(): void { $this->db->run("DELETE FROM options WHERE name = 'azl_setup'"); }
    public function make(array $values, array $secrets, bool $fresh, AzlTables $tables): string
    {
        $this->db->watch = $tables;
        foreach (['CREATE TABLE options (name TEXT)', 'CREATE TABLE users (name TEXT)', "INSERT INTO options VALUES ('azl_setup')", "INSERT INTO options VALUES ('title')",
            "INSERT INTO users VALUES ('ada')", 'CREATE TABLE IF NOT EXISTS shop (n INT)', 'INSERT INTO shop VALUES (1)', 'INSERT INTO shop VALUES (2)', 'create table tax (n INT)', 'SELECT 1 FROM tax', 'ALTER TABLE tax RENAME TO taxes', 'REPLACE INTO taxes VALUES (7)'] as $sql) {
            $this->db->run($sql);
            if ((string) getenv('MEANWHILE') !== '' && str_contains($sql, 'azl_setup')) {
                (new PDO('sqlite:' . getenv('DB')))->exec(getenv('MEANWHILE'));
            }
        }
        return 'made';
    }
    public function password(array $values, array $secrets, callable $stands): string { return ''; }
}
azl_main(new Stand());
PHP;

$folder = sys_get_temp_dir() . '/azl-cut-' . bin2hex(random_bytes(6));
mkdir($folder);
file_put_contents("$folder/setup.php", file_get_contents(__DIR__ . '/shared.php') . "<?php\n" . APP);

function setup(string $folder, string $db, int $die_at, string $meanwhile = ''): array
{
    $process = proc_open([PHP_BINARY, "$folder/setup.php"], [['pipe', 'r'], ['pipe', 'w'], ['file', "$folder/errors", 'a']], $pipes, null, ['DB' => $db, 'DIE_AT' => (string) $die_at, 'MEANWHILE' => $meanwhile]);
    fwrite($pipes[0], json_encode(['do' => 'setup', 'id' => 'i', 'holder' => 'h', 'issued' => 1, 'lease_seconds' => 900, 'site' => 'app.test', 'values' => [], 'secrets' => ['password' => 'word']]));
    fclose($pipes[0]);
    $said = stream_get_contents($pipes[1]);
    while (($state = proc_get_status($process))['running']) {
        usleep(2000);
    }
    proc_close($process);
    return [$state['signaled'] ? 'killed' : $state['exitcode'], trim($said)];
}

function stop(string $why): never
{
    echo "red: $why\n";
    exit(1);
}

function one(PDO $db, string $sql): string
{
    return (string) $db->query($sql)->fetchColumn();
}

$deaths = 0;
for ($at = 1; ; $at++) {
    $file = "$folder/$at.sqlite";
    [$code] = setup($folder, $file, $at);
    if ($code === 0) {
        break;
    }
    $code === 'killed' || stop("the setup that dies at statement $at ended with $code");
    $deaths++;
    // Somebody else's table, with something in it: it is never dropped, whenever the server died.
    $other = "$folder/$at-other.sqlite";
    copy($file, $other);
    $db = new PDO("sqlite:$other");
    $db->exec('CREATE TABLE orders (n INT)');
    $db->exec('INSERT INTO orders VALUES (7)');
    setup($folder, $other, 0);
    one($db, 'SELECT n FROM orders') === '7' || stop("a table of somebody else is gone after a death at statement $at");
    // One without anything in it, and one that came while the setup ran.
    $empty = "$folder/$at-empty.sqlite";
    copy($file, $empty);
    (new PDO("sqlite:$empty"))->exec('CREATE TABLE orders (n INT)');
    setup($folder, $empty, 0);
    one(new PDO("sqlite:$empty"), "SELECT COUNT(*) FROM sqlite_master WHERE name = 'orders'") === '1' || stop("an empty table of somebody else is gone after a death at statement $at");
    $during = "$folder/$at-during.sqlite";
    setup($folder, $during, $at, 'CREATE TABLE orders (n INT); INSERT INTO orders VALUES (7)');
    $has = one(new PDO("sqlite:$during"), "SELECT COUNT(*) FROM sqlite_master WHERE name = 'orders'");
    setup($folder, $during, 0, 'CREATE TABLE IF NOT EXISTS nothing (n INT)');
    one(new PDO("sqlite:$during"), "SELECT COUNT(*) FROM sqlite_master WHERE name = 'orders'") === $has || stop("a table that came meanwhile is gone after a death at statement $at");
    [$code, $said] = setup($folder, $file, 0);
    $db = new PDO("sqlite:$file");
    // Dead after the setup was done: the site is there, and is left as it is.
    in_array($code, [0, 5], true) || stop("after a death at statement $at: $code $said");
    one($db, "SELECT (SELECT COUNT(*) FROM users) || ' ' || (SELECT COUNT(*) FROM shop) || ' ' || (SELECT COUNT(*) FROM taxes) || ' ' || (SELECT COUNT(*) FROM options)") === '1 2 1 1' || stop("the site is not whole after a death at statement $at: $said");
}
$deaths > 20 || stop("only $deaths deaths");
echo "green: $deaths deaths, each setup after them finished the site\n";
