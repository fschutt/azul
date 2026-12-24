<?php
// The router of a packaged PHP site: the PHP server of the app runner asks azrun-router.php first, which gives $azSite (the rules of the
// site, written by azproxy package) and comes here. It answers as the old Apache did: who may read or run a file, which script answers
// a path that is no file. `false` lets the server send the file or run the script by itself.
//
// $azSite: deny, preview (patterns of sdt.toml), access ([folder, regular expression or null, deny|allow|noscripts], in the order of
// the .htaccess files), forbid ([folder, regular expression, whether it is for every path that it does not fit, whether it is for the whole
// path and not for the one inside the folder]), scripts (the only scripts to run; empty: all), pages, fronts, escapes (false, or the line of
// the site that asks for magic_quotes_gpc: azrun-start.php escapes what a visitor sends, and no script runs before it did).

$azSay = static function (int $code): bool {
    http_response_code($code);
    header('Content-Type: text/plain; charset=utf-8');
    echo $code, "\n";
    return true;
};

// Rules that do not say it count as ones that ask for it.
$azSite['escapes'] ??= 'azrun-router.php does not say whether it does';
$azUnsafe = $azSite['escapes'] !== false && !defined('AZL_COMPAT_ESCAPES');
$azStop = static function () use ($azSay, $azSite): bool {
    error_log("azproxy: azrun-start.php did not run before this request, and this site needs it to escape what a visitor sends ({$azSite['escapes']}). No script was run.");
    return $azSay(500);
};

$azTarget = (string) $_SERVER['REQUEST_URI'];
if (strpos($azTarget, '#') !== false) {
    // The server ends the path there and this file does not; no browser sends one.
    return $azSay(400);
}
$azPath = rawurldecode(strcspn($azTarget, '?') < strlen($azTarget) ? substr($azTarget, 0, strcspn($azTarget, '?')) : $azTarget);
if ($azPath === '' || $azPath[0] !== '/' || strlen($azPath) > 8192 || strpbrk($azPath, "\0\\") !== false) {
    return $azSay(400);
}

// The path without `//`, `/./` and `/../`: every rule is asked about this one, since the server finds its file by it.
$azParts = [];
foreach (explode('/', $azPath) as $azPart) {
    if ($azPart === '..') {
        array_pop($azParts);
    } elseif ($azPart !== '' && $azPart !== '.') {
        $azParts[] = $azPart;
    }
}
$azClean = '/' . implode('/', $azParts);
if ($azParts !== [] && preg_match('#/\.{0,2}$#', $azPath)) {
    $azClean .= '/';
}

$azMatches = static function (array $patterns, string $path): bool {
    foreach ($patterns as $pattern) {
        if ($pattern[0] === '*' ? str_ends_with(strtolower($path), strtolower(substr($pattern, 1))) : ($pattern[-1] === '*' ? str_starts_with($path, substr($pattern, 0, -1)) : $path === $pattern)) {
            return true;
        }
    }
    return false;
};
$azRegex = static function (string $regex, string $text, bool $broken): bool {
    // The sign 1 around it, since a regular expression may hold any other. One that PHP does not read counts for what is stricter.
    $found = @preg_match("\x01$regex\x01", $text);
    return $found === false ? $broken : $found === 1;
};

if (preg_match('#/\.(?!well-known(/|$))#', $azClean)) {
    return $azSay(404);
}
// The proxy compared its patterns with the path as it came. One that is written in another way is compared again here; the pages for the
// holder of a preview link stay closed then, since only the proxy knows who that is.
if ($azMatches($azSite['deny'], $azClean) || ($azClean !== $azPath && $azMatches($azSite['preview'], $azClean))) {
    return $azSay(403);
}

// What is there: a file, with the rest of the path behind it (`/index.php/news/1`), or a folder.
$azRoot = rtrim($_SERVER['DOCUMENT_ROOT'], '/');
$azFile = null;
$azRest = '';
$azAt = '';
foreach ($azParts as $azIndex => $azPart) {
    if (!file_exists($azRoot . $azAt . '/' . $azPart)) {
        break;
    }
    $azAt .= '/' . $azPart;
    if (is_file($azRoot . $azAt)) {
        $azFile = $azAt;
        $azRest = substr($azClean, strlen($azAt));
        break;
    }
}
$azIsScript = static fn (?string $file): bool => $file !== null && preg_match('/\.(php[3-8]?|phtml|pht|phar)$/i', $file) === 1;
if ($azFile !== null && $azRest !== '' && !$azIsScript($azFile)) {
    // Something behind a file that is no script: the server would send the file.
    if ($azMatches($azSite['deny'], $azFile) || $azRest === '/') {
        return $azSay(404);
    }
    $azFile = null;
}
$azFolder = $azFile === null && $azAt === rtrim($azClean, '/') && is_dir($azRoot . $azAt);
if ($azFolder) {
    foreach (['index.php', 'index.html', 'index.htm'] as $azPart) {
        if (is_file("$azRoot$azAt/$azPart")) {
            if ($azClean[-1] !== '/' && in_array($_SERVER['REQUEST_METHOD'] ?? 'GET', ['GET', 'HEAD'], true)) {
                // The links of a page are read from its folder.
                header('Location: ' . implode('/', array_map('rawurlencode', explode('/', $azClean))) . '/' . strstr($azTarget, '?'), true, 301);
                return true;
            }
            $azFile = "$azAt/$azPart";
            break;
        }
    }
}

// Who may: the folders from the top down, the last one that says something counts; then the <Files> of all of them, in the same order.
$azMay = static function (string $path, bool $isFile) use ($azSite, $azMatches, $azRegex, $azIsScript): bool {
    $denied = false;
    $runs = true;
    foreach ([false, true] as $byName) {
        foreach ($azSite['access'] as [$dir, $name, $what]) {
            if (($name !== null) !== $byName || strncmp($path . '/', $dir, strlen($dir)) !== 0) {
                continue;
            }
            if ($name !== null && !$azRegex($name, basename($path), $what !== 'allow')) {
                continue;
            }
            if ($what === 'noscripts') {
                $runs = false;
            } else {
                $denied = $what === 'deny';
            }
        }
    }
    if ($denied || !$isFile) {
        return !$denied;
    }
    // The source of a script under another name, and copies of an editor: the server would send them as text.
    if ($azMatches($azSite['deny'], $path) || preg_match('/\.(inc|module|install|theme|profile|engine|phps)$/i', $path) || preg_match('/(~|\.(bak|orig|save|sw[op]))$/i', $path)) {
        return false;
    }
    return !$azIsScript($path) || ($runs && ($azSite['scripts'] === [] || in_array($path, $azSite['scripts'], true)));
};
$azForbids = static function (string $path) use ($azSite, $azRegex): bool {
    foreach ($azSite['forbid'] as [$dir, $regex, $except, $whole]) {
        if (strncmp($path, $dir, strlen($dir)) === 0 && $azRegex($regex, $whole ? $path : substr($path, strlen($dir)), !$except) !== $except) {
            return true;
        }
    }
    return false;
};
// Apache asks its rules again for the file that answers: the index.php of a folder is closed when its own address is.
$azDenied = !$azMay($azFile ?? $azClean, $azFile !== null) || $azForbids($azClean) || ($azFile !== null && $azForbids($azFile));
// `/install.php/x`: the proxy did not see the page for the holder of a preview link in it.
if ($azFile !== null && $azMatches($azSite['preview'], $azFile) && !$azMatches($azSite['preview'], $azClean)) {
    $azDenied = true;
}
if ($azDenied) {
    return $azSay(403);
}

$azScript = $azSite['pages'][$azClean] ?? $azSite['pages'][rtrim($azClean, '/')] ?? null;
if ($azScript === null && $azIsScript($azFile)) {
    if (str_ends_with($azFile, '.php') && $azRest === '' && $azClean === $azPath) {
        if ($azUnsafe) {
            return $azStop();
        }
        unset($azSay, $azUnsafe, $azStop, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azMay, $azForbids, $azDenied, $azDir, $azName, $azWhat, $azScript, $azSite);
        return false;
    }
    $azScript = $azFile;
} elseif ($azScript === null && $azFile === null && !($azFolder && $azClean !== '/')) {
    foreach ($azSite['fronts'] as [$azDir, $azName, $azWhat]) {
        if (strncmp($azClean, $azDir, strlen($azDir)) === 0 || $azClean . '/' === $azDir) {
            $azScript = $azName;
            $azRest = '';
            if ($azWhat !== null) {
                // Apache wrote it into the address before PHP escaped what stands there; the start file did that already.
                $azPart = ltrim((string) substr($azClean, strlen($azDir)), '/');
                $_GET[$azWhat] = $_REQUEST[$azWhat] = $azSite['escapes'] !== false ? addslashes($azPart) : $azPart;
            }
            break;
        }
    }
}
if ($azScript !== null && $azScript !== $azFile && (!$azMay($azScript, true) || $azForbids($azScript))) {
    // A page with another address, and the script that answers what is no file: the rules are asked for the script too.
    return $azSay(403);
}
if ($azScript === null) {
    if ($azFile === null) {
        // Neither a file nor a page: without this the server runs the index.php of a folder above.
        return $azSay($azFolder ? 403 : 404);
    }
    unset($azSay, $azUnsafe, $azStop, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azMay, $azForbids, $azDenied, $azDir, $azName, $azWhat, $azScript, $azSite);
    return false;
}
if ($azUnsafe) {
    return $azStop();
}
$_SERVER['SCRIPT_NAME'] = $azScript;
$_SERVER['PHP_SELF'] = $azScript . $azRest;
$_SERVER['SCRIPT_FILENAME'] = $azRoot . $azScript;
// The PHP server gives the whole path to a script that it did not find itself; Apache gives only what comes after the script.
unset($_SERVER['PATH_INFO']);
if ($azRest !== '') {
    $_SERVER['PATH_INFO'] = $azRest;
}
chdir(dirname($_SERVER['SCRIPT_FILENAME']));
unset($azSay, $azUnsafe, $azStop, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azMay, $azForbids, $azDenied, $azDir, $azName, $azWhat, $azScript, $azSite);
require $_SERVER['SCRIPT_FILENAME'];
return true;
