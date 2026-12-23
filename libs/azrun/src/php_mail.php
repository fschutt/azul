<?php
// The mail() of PHP starts a program that is not in the sandbox. This one hands the mail to the mail door of the app runner, and from there it
// goes to the mail server that the owner of the site set. An app that speaks SMTP itself finds the door in its environment. The runner takes
// mail() out of PHP for it (disable_functions) and says so in azl.mail. PHP reads this file twice for some requests.
if (!function_exists('mail') && function_exists('get_cfg_var') && get_cfg_var('azl.mail') === '1') {
    function mail($to, $subject, $message, $additional_headers = [], $additional_params = '')
    {
        $door = null;
        $failed = static function (string $why) use (&$door): bool {
            if (is_resource($door)) {
                fclose($door);
            }
            trigger_error("mail(): $why", E_USER_WARNING);
            return false;
        };
        // One line, or one that goes on in the next with a space before it, as PHP takes them.
        $line = static fn (string $text): string => preg_replace_callback('/(\r\n[ \t])|[\x00-\x1f\x7f]/', static fn (array $at): string => $at[1] ?? ' ', rtrim($text));
        // The addresses of a list such as `Ada <ada@example.org>, "Bob, B." <bob@example.org>`.
        $addresses = static function (string $list): array {
            $parts = preg_split('/[,;]/', (string) preg_replace('/"(?:[^"\\\\]|\\\\.)*"|\([^()]*\)/s', '', $list));
            $found = array_map(static fn (string $part): string => (string) preg_replace('/[\x00-\x20\x7f]+/', '', preg_match('/<([^<>]*)>/', $part, $in) === 1 ? $in[1] : $part), $parts);
            return array_filter($found, static fn (string $address): bool => strpos($address, '@') !== false);
        };

        if (is_array($additional_headers)) {
            $lines = [];
            foreach ($additional_headers as $name => $values) {
                foreach ((array) $values as $value) {
                    $lines[] = $line("$name: $value");
                }
            }
            $additional_headers = implode("\r\n", $lines);
        }
        $head = rtrim((string) $additional_headers);
        if (preg_match('/^[^!-9;-~]|\r\r|\n\r?\n/', $head) === 1) {
            return $failed('Multiple or malformed newlines found in additional_header');
        }
        $fields = $head === '' ? [] : preg_split('/\r\n?(?![ \t\n])|(?<!\r)\n(?![ \t])/', $head);
        $named = [];
        $recipients = $addresses((string) $to);
        foreach ($fields as $at => $field) {
            [$name, $value] = explode(':', $field, 2) + [1 => ''];
            $name = strtolower(rtrim($name));
            $named[$name] = true;
            if (in_array($name, ['to', 'cc', 'bcc'], true)) {
                $recipients = array_merge($recipients, $addresses($value));
            }
            if ($name === 'bcc') {
                unset($fields[$at]);
            }
        }
        $recipients = array_unique($recipients);
        if ($recipients === []) {
            return $failed('No recipient has an address');
        }
        $host = (string) ($_SERVER['HTTP_HOST'] ?? '');
        $own = [
            'to' => 'To: ' . $line((string) $to),
            'subject' => 'Subject: ' . $line((string) $subject),
            'date' => 'Date: ' . gmdate('D, d M Y H:i:s') . ' +0000',
            'message-id' => 'Message-ID: <' . bin2hex(random_bytes(16)) . '@' . (preg_match('/^[a-z0-9.-]+$/Di', $host) === 1 ? $host : 'localhost') . '>',
        ];
        $text = implode("\r\n", array_merge(array_diff_key($own, $named), $fields)) . "\r\n\r\n" . $message;
        // Each line ends as a mail has it, and one that is a point alone is not the end.
        $text = preg_replace(['/\r\n|\r|\n/', '/^\./m'], ["\r\n", '..'], $text);

        $door = @stream_socket_client('tcp://127.0.0.1:' . (int) getenv('SMTP_PORT'), $code, $why, 5);
        if ($door === false) {
            return $failed('The mail door of the app runner does not answer');
        }
        stream_set_timeout($door, 120);
        $answer = '';
        // Says a line, or nothing, and hears whether the answer begins with this digit.
        $hears = static function (string $digit, ?string $said = null) use ($door, &$answer): bool {
            $answer = 'The mail door of the app runner left';
            if ($said !== null && fwrite($door, "$said\r\n") !== strlen($said) + 2) {
                return false;
            }
            do {
                $got = fgets($door, 4096);
                if ($got === false) {
                    return false;
                }
            } while (substr($got, 3, 1) === '-');
            $answer = rtrim($got);
            return $answer !== '' && $answer[0] === $digit;
        };
        $login = base64_encode("\0" . getenv('SMTP_USER') . "\0" . getenv('SMTP_PASSWORD'));
        if (!$hears('2') || !$hears('2', 'EHLO localhost') || !$hears('2', "AUTH PLAIN $login") || !$hears('2', 'MAIL FROM:<>')) {
            return $failed($answer);
        }
        $taken = 0;
        foreach ($recipients as $address) {
            if ($hears('2', "RCPT TO:<$address>")) {
                $taken++;
            } else {
                trigger_error("mail(): $answer", E_USER_WARNING);
            }
        }
        if ($taken === 0) {
            return $failed('No recipient was taken');
        }
        // The answer to the text is the last word: nothing is sent a second time.
        if (!$hears('3', 'DATA') || !$hears('2', (substr($text, -2) === "\r\n" ? $text : "$text\r\n") . '.')) {
            return $failed($answer);
        }
        $hears('2', 'QUIT');
        fclose($door);
        return true;
    }
}
