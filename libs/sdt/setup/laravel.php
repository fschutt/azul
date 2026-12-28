<?php
// The part for Laravel. It uses Laravel itself: its migrations, its seeders, and the model that its sign-in uses.

final class AzlLaravel implements AzlApp
{
    /** The mark of a setup under way: a line among the migrations that is none. */
    private const MARK = 'azl_setup';

    private ?object $app = null;

    public function open(string $do, array $values): AzlDb
    {
        if (!is_file(__DIR__ . '/vendor/autoload.php') || !is_file(__DIR__ . '/bootstrap/app.php')) {
            throw new AzlEnd('the files of Laravel are not in the package (vendor/ belongs into it: composer install --no-dev)');
        }
        require_once __DIR__ . '/vendor/autoload.php';
        // Laravel does not start without these folders, and the storage of a new site is empty. A second server may make them at the same moment.
        $storage = (string) getenv('LARAVEL_STORAGE_PATH');
        foreach ($storage === '' ? [] : ['app/public', 'framework/cache/data', 'framework/sessions', 'framework/views', 'logs'] as $folder) {
            if (!is_dir("$storage/$folder") && !@mkdir("$storage/$folder", 0755, true) && !is_dir("$storage/$folder")) {
                throw new AzlEnd("the folder $folder of the storage could not be made");
            }
        }
        $this->app = require __DIR__ . '/bootstrap/app.php';
        $this->app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
        $connection = config('database.connections.' . config('database.default'));
        // A database that is a file is made by whoever uses it first.
        if (($connection['driver'] ?? '') === 'sqlite' && !is_file((string) $connection['database'])) {
            touch((string) $connection['database']);
        }
        $db = $this->app->make('db')->connection();
        if (!in_array($db->getDriverName(), ['mysql', 'mariadb', 'sqlite'], true)) {
            throw new AzlEnd('this setup knows the databases mysql, mariadb and sqlite, not ' . $db->getDriverName() . ': take run.setup out of azproxy.json, and make the tables and the first user yourself');
        }
        return new AzlPdo($db->getPdo());
    }

    public function prefix(): string
    {
        return strtolower((string) $this->app->make('db')->connection()->getTablePrefix());
    }

    // Without a prefix every table counts as one of the app, but those of a site that this setup made: beside any other app it is never set up.
    // Some servers write the names of the tables in small letters, whatever the prefix is.
    public function own(array $tables): array
    {
        return array_values(array_filter($tables, fn ($table) => str_starts_with(strtolower((string) $table), $this->prefix())));
    }

    /** The table with the names of the migrations that have run, without the prefix. */
    private function migrations(): string
    {
        $table = config('database.migrations');
        return is_array($table) ? (string) ($table['table'] ?? 'migrations') : (string) ($table ?? 'migrations');
    }

    public function mark_table(): string
    {
        return $this->app->make('db')->connection()->getTablePrefix() . $this->migrations();
    }

    private function has_migrations_table(array $own): bool
    {
        return in_array(strtolower($this->mark_table()), array_map('strtolower', $own), true);
    }

    /** Whether migrations have run, and a table came of it. */
    private function is_migrated(array $own): bool
    {
        return count($own) > 1 && $this->has_migrations_table($own) && $this->app->make('db')->connection()->table($this->migrations())->where('migration', '<>', self::MARK)->count() > 0;
    }

    /** Whether somebody can sign in; null for an app that has no users with an e-mail address and a password. */
    private function has_people(): ?bool
    {
        $user = $this->person();
        return $user === null ? null : $user->getConnection()->table($user->getTable())->limit(1)->count() > 0;
    }

    public function is_site(array $own): bool
    {
        return $this->is_migrated($own) && $this->has_people() !== false;
    }

    public function can_finish(array $own): bool
    {
        return $this->is_migrated($own) && $this->has_people() === false;
    }

    public function is_marked(array $own): bool
    {
        return $this->has_migrations_table($own) && $this->app->make('db')->connection()->table($this->migrations())->where('migration', self::MARK)->exists();
    }

    public function unmark(): void
    {
        $this->app->make('db')->connection()->table($this->migrations())->where('migration', self::MARK)->delete();
    }

    /** The class of the people who sign in; null when the app has none. */
    private function model(): ?string
    {
        $model = config('auth.providers.' . config('auth.guards.' . config('auth.defaults.guard') . '.provider') . '.model');
        return is_string($model) && class_exists($model) ? $model : null;
    }

    /** A person who is not saved yet; null when the app has no users with an e-mail address and a password. */
    private function person(): ?object
    {
        $model = $this->model();
        $user = $model === null ? null : new $model();
        return $user !== null && method_exists($user, 'getAuthPassword') && array_diff(['email', 'password'], self::columns($user)) === [] ? $user : null;
    }

    private static function columns(object $user): array
    {
        return $user->getConnection()->getSchemaBuilder()->getColumnListing($user->getTable());
    }

    /** The columns that the owner names for the first user, such as `is_admin=1, role=admin`. */
    private static function more(array $values): array
    {
        $more = [];
        foreach (array_filter(array_map('trim', explode(',', $values['columns'] ?? '')), 'strlen') as $pair) {
            if (!preg_match('/^([a-z_][a-z0-9_]{0,63})\s*=\s*(.*)$/Dis', $pair, $found) || in_array($found[1], ['password', 'email'], true)) {
                throw new AzlEnd('columns has pairs such as is_admin=1, role=admin');
            }
            $more[$found[1]] = $found[2];
        }
        return $more;
    }

    public function look(array &$values, array $secrets): void
    {
        $values['admin'] = azl_text($values, 'admin', 'admin');
        $values['email'] = azl_text($values, 'email', 'admin@' . $values['site']);
        if (filter_var($values['email'], FILTER_VALIDATE_EMAIL) === false) {
            throw new AzlEnd('the e-mail address of the first user is none');
        }
        if (($secrets['password'] ?? '') === '') {
            throw new AzlEnd('the first user has no password');
        }
        self::more($values);
        $migrator = $this->app->make('migrator');
        if ($migrator->getMigrationFiles([...$migrator->paths(), database_path('migrations')]) === []) {
            throw new AzlEnd('the package has no migrations: an app that makes its tables in another way has no use for this setup, so take run.setup out of azproxy.json');
        }
        // `migrate` hands such a file to the client program of the database, and there is none here.
        $db = $this->app->make('db')->connection();
        if (glob(database_path('schema/' . $db->getName() . '-schema.*')) !== [] && !$this->is_migrated($this->own((new AzlPdo($db->getPdo()))->tables()))) {
            throw new AzlEnd('the first migrations of this app are in one file, database/schema/' . $db->getName() . '-schema.sql: load it into the database, then the setup adds the rest and the first user');
        }
    }

    /** Runs a command of artisan inside this process. */
    private function artisan(string $command): void
    {
        $kernel = $this->app->make(Illuminate\Contracts\Console\Kernel::class);
        if ($kernel->call($command, ['--force' => true]) !== 0) {
            throw new AzlEnd("artisan $command failed: " . mb_strcut(trim($kernel->output()), 0, 200));
        }
    }

    private static function give(object $user, string $password): void
    {
        $user->forceFill(['password' => Illuminate\Support\Facades\Hash::make($password)]);
        // A model may hash what it is given.
        if (!Illuminate\Support\Facades\Hash::check($password, (string) $user->getAuthPassword())) {
            $user->forceFill(['password' => $password]);
        }
        if (!Illuminate\Support\Facades\Hash::check($password, (string) $user->getAuthPassword())) {
            throw new AzlEnd('the model ' . get_class($user) . ' does not keep a password in the way of Laravel');
        }
    }

    public function make(array $values, array $secrets, bool $fresh, callable $seen): string
    {
        $this->app->make('config')->set('mail.default', 'array');
        $db = $this->app->make('db')->connection();
        // A migration can make a table and fill it.
        if (method_exists($db, 'beforeExecuting')) {
            $tables = new AzlTables($seen(...));
            $db->beforeExecuting(static fn ($sql) => $tables->before((string) $sql));
        }
        $done = $this->app->make('migration.repository');
        if (!$done->repositoryExists()) {
            $done->createRepository();
        }
        $seen();
        if (!$this->is_marked([$this->mark_table()])) {
            $done->log(self::MARK, 0);
        }
        $seen();
        $this->app->make('events')->listen('Illuminate\Database\Events\MigrationEnded', static function () use ($seen): void {
            $seen();
        });
        $this->artisan('migrate');
        $seen();
        // The seeders are for tables that are empty.
        if ($fresh && ($values['seed'] ?? '0') === '1') {
            $this->artisan('db:seed');
        }
        $user = $this->person();
        if ($user === null) {
            return 'the tables are made; the app has no users with e-mail and password, so nobody was added';
        }
        // The seeders may have made the same person already.
        $user = $user->newQuery()->where('email', $values['email'])->first() ?? $user;
        $columns = self::columns($user);
        $give = ['email' => $values['email']];
        foreach (['name', 'username'] as $name) {
            if (in_array($name, $columns, true)) {
                $give[$name] = $values['admin'];
            }
        }
        if (in_array('email_verified_at', $columns, true)) {
            $give['email_verified_at'] = now();
        }
        foreach (self::more($values) as $name => $value) {
            if (!in_array($name, $columns, true)) {
                throw new AzlEnd("the table of the users has no column $name");
            }
            $give[$name] = $value;
        }
        $user->forceFill($give);
        self::give($user, $secrets['password']);
        $user->save();
        return 'the tables are made, the first user is ' . $values['email'];
    }

    public function password(array $values, array $secrets, callable $stands): string
    {
        $model = $this->model();
        if ($model === null) {
            throw new AzlEnd('the app has no users');
        }
        $name = azl_text($values, 'admin', '');
        $columns = self::columns(new $model());
        $found = $model::query()->when($name !== '', static function ($query) use ($name, $columns): void {
            $query->where(static function ($query) use ($name, $columns): void {
                foreach (array_intersect(['email', 'name', 'username'], $columns) as $column) {
                    $query->orWhere($column, $name);
                }
            });
        })->limit(2)->get();
        if (count($found) !== 1) {
            throw new AzlEnd($name === '' ? 'the app has more than one user: name one by the e-mail address' : (count($found) === 0 ? "there is no user $name" : "more than one user is called $name: name one by the e-mail address"));
        }
        $user = $found[0];
        self::give($user, $secrets['password']);
        if (in_array('remember_token', $columns, true)) {
            $user->forceFill(['remember_token' => Illuminate\Support\Str::random(60)]);
        }
        $hash = static fn () => (string) $model::query()->withoutGlobalScopes()->whereKey($user->getKey())->toBase()->useWritePdo()->value('password');
        azl_write($stands, static fn () => $user->save(), $hash);
        // Who is signed in as this user is so no more.
        $table = (string) config('session.table', 'sessions');
        if (config('session.driver') === 'database' && $user->getConnection()->getSchemaBuilder()->hasTable($table)) {
            $user->getConnection()->table($table)->where('user_id', $user->getKey())->delete();
        }
        return 'the user ' . $user->email . ' has a new password';
    }
}

azl_main(new AzlLaravel());
