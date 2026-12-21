<?php
// The router of a packaged PHP site: the PHP server of the app runner asks azrun-router.php first, which gives $azSite (the rules of the
// site, written by azproxy package) and comes here. It answers as the old Apache did: who may read or run a file, which script answers
// a path that is no file. `false` lets the server send the file or run the script by itself.
//
// $azSite: deny, preview (patterns of sdt.toml), access ([folder, regular expression or null, deny|allow|noscripts], in the order of
// the .htaccess files), forbid ([folder, regular expression, whether it is for every path
// that it does not fit]), scripts (the only scripts to run; empty: all), pages, fronts.

$azSay = static function (int $code): bool {
    http_response_code($code);
    header('Content-Type: text/plain; charset=utf-8');
    echo $code, "\n";
    return true;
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
    // A regular expression that PHP does not read counts for what is stricter.
    $found = @preg_match('~' . str_replace('~', '\~', $regex) . '~', $text);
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
$azIsScript = static fn (?string $file): bool => $file !== null && preg_match('/\.(php[3-7]?|phtml|phar)$/i', $file) === 1;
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
$azAsked = $azFile ?? $azClean;
$azDenied = false;
$azRuns = true;
foreach ([false, true] as $azByName) {
    foreach ($azSite['access'] as [$azDir, $azName, $azWhat]) {
        if (($azName !== null) !== $azByName || strncmp($azAsked . '/', $azDir, strlen($azDir)) !== 0) {
            continue;
        }
        if ($azName !== null && !$azRegex($azName, basename($azAsked), $azWhat !== 'allow')) {
            continue;
        }
        if ($azWhat === 'noscripts') {
            $azRuns = false;
        } else {
            $azDenied = $azWhat === 'deny';
        }
    }
}
foreach ($azSite['forbid'] as [$azDir, $azName, $azWhat]) {
    $azDenied = $azDenied || (strncmp($azClean, $azDir, strlen($azDir)) === 0 && $azRegex($azName, substr($azClean, strlen($azDir)), !$azWhat) !== $azWhat);
}
// `/install.php/x`: the proxy did not see the page for the holder of a preview link in it.
if ($azFile !== null && $azMatches($azSite['preview'], $azFile) && !$azMatches($azSite['preview'], $azClean)) {
    $azDenied = true;
}
if ($azFile !== null) {
    $azDenied = $azDenied || $azMatches($azSite['deny'], $azFile)
        // The source of a script under another name: the server would send it as text.
        || preg_match('/\.(inc|module|install|theme|profile|engine)$/i', $azFile)
        || preg_match('/(~|\.(bak|orig|save|sw[op]))$/i', $azFile);
    if ($azIsScript($azFile)) {
        $azDenied = $azDenied || !$azRuns || ($azSite['scripts'] !== [] && !in_array($azFile, $azSite['scripts'], true));
    }
}
if ($azDenied) {
    return $azSay(403);
}

$azScript = $azSite['pages'][$azClean] ?? $azSite['pages'][rtrim($azClean, '/')] ?? null;
if ($azScript === null && $azIsScript($azFile)) {
    if (str_ends_with($azFile, '.php') && $azRest === '' && $azClean === $azPath) {
        unset($azSay, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azAsked, $azDenied, $azRuns, $azByName, $azDir, $azName, $azWhat, $azScript, $azSite);
        return false;
    }
    $azScript = $azFile;
} elseif ($azScript === null && $azFile === null && !($azFolder && $azClean !== '/')) {
    foreach ($azSite['fronts'] as [$azDir, $azName, $azWhat]) {
        if (strncmp($azClean, $azDir, strlen($azDir)) === 0 || $azClean . '/' === $azDir) {
            $azScript = $azName;
            $azRest = '';
            if ($azWhat !== null) {
                $_GET[$azWhat] = $_REQUEST[$azWhat] = ltrim((string) substr($azClean, strlen($azDir)), '/');
            }
            break;
        }
    }
}
if ($azScript === null) {
    if ($azFile === null) {
        // Neither a file nor a page: without this the server runs the index.php of a folder above.
        return $azSay($azFolder ? 403 : 404);
    }
    unset($azSay, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azAsked, $azDenied, $azRuns, $azByName, $azDir, $azName, $azWhat, $azScript, $azSite);
    return false;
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
unset($azSay, $azTarget, $azPath, $azParts, $azPart, $azClean, $azMatches, $azRegex, $azRoot, $azFile, $azRest, $azAt, $azIndex, $azIsScript, $azFolder, $azAsked, $azDenied, $azRuns, $azByName, $azDir, $azName, $azWhat, $azScript, $azSite);
require $_SERVER['SCRIPT_FILENAME'];
return true;
