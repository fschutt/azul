<?php
// The program in the sandbox of a server function: it loads the functions of the site, says that it is ready, takes one call, answers it and
// ends. It is started ahead of the call. What it says and hears on its standard output and input is described in functions/frame.rs.
declare(strict_types=1);

namespace Azl;

/** Says no to a call. The sentence is shown to the visitor; every other exception is only a line of the log. */
final class Refused extends \Exception
{
}

/** What a webhook sent: the body byte for byte (a signature is made over it), and the headers that azproxy.json names. */
final class Hook
{
    public readonly array $headers;

    public function __construct(public readonly string $body, array $headers)
    {
        $this->headers = array_change_key_case($headers);
    }

    public function header(string $name): ?string
    {
        return $this->headers[strtolower($name)] ?? null;
    }
}

/** Who asks, as the proxy has read it from the token of the visitor. Empty for a visitor who is not signed in. */
function identity(): array
{
    return Runner::$identity;
}

/** Calls a server function. Here, on the server, it is the function itself. */
function call(string $name, array $input = []): mixed
{
    return Runner::run($name, $input);
}

/** Not for the code of a site. */
final class Runner
{
    public static array $identity = [];
    private static array $functions = [];
    private static bool $called = false;
    private static bool $answered = false;
    private static ?string $reserve = null;

    private static function bytes(int $count): string
    {
        $data = '';
        while (strlen($data) < $count) {
            $part = fread(STDIN, min(65536, $count - strlen($data)));
            if ($part === false || $part === '') {
                // The runner has gone: nobody waits for this program any more.
                exit(0);
            }
            $data .= $part;
        }
        return $data;
    }

    private static function take(string $kind): string
    {
        $head = self::bytes(5);
        if ($head[0] !== $kind) {
            fwrite(STDERR, "a frame $kind was expected\n");
            exit(3);
        }
        return self::bytes(unpack('N', $head, 1)[1]);
    }

    private static function give(string $kind, string $body): void
    {
        $data = $kind . pack('N', strlen($body)) . $body;
        for ($at = 0; $at < strlen($data); $at += $count) {
            $count = fwrite(STDOUT, substr($data, $at, 1 << 20));
            if ($count === false || $count === 0) {
                exit(0);
            }
        }
        fflush(STDOUT);
    }

    private static function json(mixed $value): string
    {
        return json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_INVALID_UTF8_SUBSTITUTE | JSON_THROW_ON_ERROR);
    }

    private static function failed(string $message, string $where): void
    {
        self::$answered = true;
        self::give('E', self::json(['message' => substr($message, 0, 2000), 'where' => $where]));
    }

    private static function code(array $function): \Closure
    {
        if (isset($function['function'])) {
            return $function['function'](...);
        }
        $method = new \ReflectionMethod($function['class'], $function['method']);
        return $method->isStatic() ? $method->getClosure() : $method->getClosure(new $function['class']());
    }

    public static function run(string $name, array $input): mixed
    {
        $code = self::code(self::$functions[$name] ?? throw new \Error("no server function $name"));
        $parameters = (new \ReflectionFunction($code))->getParameters();
        // A function with one list as its parameter gets all fields in it; any other gets each field under the name of its parameter.
        if (count($parameters) === 1 && !array_key_exists($parameters[0]->getName(), $input) && in_array((string) $parameters[0]->getType(), ['', 'array', 'mixed'], true)) {
            return $code($input);
        }
        return $code(...$input);
    }

    /** What the site prints is for the log. Its answer is what the function returns. */
    private static function printed(string $text): string
    {
        if (trim($text) !== '') {
            fwrite(STDERR, substr($text, 0, 8192) . "\n");
        }
        return '';
    }

    private static function load(): void
    {
        $init = json_decode(self::take('I'), true, 64, JSON_THROW_ON_ERROR);
        $root = $init['root'];
        foreach ($init['env'] + $init['secrets'] as $name => $value) {
            putenv("$name=$value");
            $_ENV[$name] = $_SERVER[$name] = $value;
        }
        $_SERVER['HTTP_HOST'] = $_SERVER['SERVER_NAME'] = $init['site'];
        $_SERVER['HTTPS'] = 'on';
        // WordPress reads its database from constants, and one that is defined keeps its value.
        if (isset($init['env']['AZL_DB_NAME']) && is_file("$root/wp-load.php")) {
            foreach (['DB_ENGINE' => 'mysql', 'DB_HOST' => getenv('AZL_DB_HOST'), 'DB_NAME' => getenv('AZL_DB_NAME'), 'DB_USER' => getenv('AZL_DB_USER'), 'DB_PASSWORD' => getenv('AZL_DB_PASSWORD')] as $name => $value) {
                defined($name) || define($name, $value);
            }
        }
        $_SERVER['DOCUMENT_ROOT'] = $root;
        chdir($root);
        set_include_path($root);
        self::$functions = $init['functions'];
        if (is_file("$root/{$init['boot']}")) {
            (static function (string $file): void {
                require_once $file;
            })("$root/{$init['boot']}");
        }
        foreach (self::$functions as $name => $function) {
            $there = isset($function['function']) ? function_exists($function['function']) : method_exists($function['class'], $function['method']);
            if (!$there) {
                throw new \Error("the code of the server function $name is not in the server's half of the site");
            }
        }
    }

    public static function main(): void
    {
        ob_start(self::printed(...), 4096);
        register_shutdown_function(static function (): void {
            self::$reserve = null;
            if (self::$called && !self::$answered) {
                $last = error_get_last();
                self::failed($last['message'] ?? 'the function ended the program (exit)', isset($last) ? "{$last['file']}:{$last['line']}" : '');
            }
        });
        try {
            self::load();
        } catch (\Throwable $error) {
            fwrite(STDERR, get_class($error) . ': ' . $error->getMessage() . " in {$error->getFile()}:{$error->getLine()}\n");
            exit(1);
        }
        fwrite(STDOUT, "\0azl-fn 1\n");
        self::give('R', '');

        $call = json_decode(self::take('C'), true, 64, JSON_THROW_ON_ERROR);
        $hook = isset($call['hook']) ? new Hook(self::take('B'), $call['hook']['headers']) : null;
        self::$called = true;
        self::$reserve = str_repeat(' ', 256 * 1024);
        self::$identity = $call['identity'];
        // The moment of the call, and not the one at which this program was started.
        $_SERVER['REQUEST_TIME_FLOAT'] = microtime(true);
        $_SERVER['REQUEST_TIME'] = time();
        $_SERVER['REQUEST_METHOD'] = 'POST';
        ini_set('memory_limit', (string) $call['memory_bytes']);
        try {
            $hook === null ? self::answer(self::run($call['name'], $call['input'])) : self::answer_hook(self::code(self::$functions[$call['name']])($hook));
        } catch (Refused $no) {
            self::$answered = true;
            self::give('N', self::json(['message' => $no->getMessage()]));
        } catch (\Throwable $error) {
            self::failed(get_class($error) . ': ' . $error->getMessage(), "{$error->getFile()}:{$error->getLine()}");
        }
    }

    private static function answer(mixed $result): void
    {
        if ($result === null || $result === []) {
            $result = new \stdClass();
        } elseif (is_scalar($result)) {
            $result = ['value' => $result];
        } elseif (is_array($result) && array_is_list($result)) {
            throw new \Error('a server function returns its fields by name, and not a list');
        }
        $body = self::json($result);
        if ($body[0] !== '{') {
            throw new \Error('a server function returns its fields by name');
        }
        self::$answered = true;
        self::give('A', $body);
    }

    /** A webhook answers with nothing (204), a status, a text, or ['status' => 200, 'type' => 'text/plain', 'body' => '...']. */
    private static function answer_hook(mixed $result): void
    {
        $answer = match (true) {
            $result === null => ['status' => 204],
            is_int($result) => ['status' => $result],
            is_string($result) => ['status' => 200, 'body' => $result],
            is_array($result) => $result,
            default => throw new \Error('a webhook returns nothing, a status, a text or an array'),
        };
        $body = (string) ($answer['body'] ?? '');
        self::$answered = true;
        self::give('A', self::json(['status' => (int) ($answer['status'] ?? 200), 'type' => (string) ($answer['type'] ?? 'text/plain; charset=utf-8')]));
        self::give('B', $body);
    }
}

Runner::main();
