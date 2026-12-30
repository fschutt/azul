<?php
// The mail() of PHP starts a program that is not in the sandbox. This one hands the mail to the mail door of the app runner, and from there it
// goes to the mail server that the owner of the site set. An app that speaks SMTP itself finds the door in its environment. The runner takes
// mail() out of PHP for it (disable_functions) and says so in azl.mail.
if (!function_exists('mail') && function_exists('get_cfg_var') && get_cfg_var('azl.mail') === '1') {
    function mail($to, $subject, $message, $additional_headers = [], $additional_params = '')
    {
        $door = null;
        $failed = static function (string $why) use (&$door): bool {
            if (is_resource($door)) {
                @fwrite($door, "QUIT\r\n");
                fclose($door);
            }
            trigger_error("mail(): $why", E_USER_WARNING);
            return false;
        };
        // One line, or one that goes on in the next with a space before it, as PHP takes them.
        $line = static fn (string $text): string => preg_replace_callback('/(\r\n[ \t])|[\x00-\x1f\x7f]/', static fn (array $at): string => $at[1] ?? ' ', rtrim($text));
        // The addresses of a list such as `Ada <ada@example.org>, "Bob, B." <bob@example.org>`, without quoted names, comments and the names of groups.
        $addresses = static function (string $list): array {
            $plain = preg_replace(['/"(?:[^"\\\\]|\\\\.)*"|(\((?:[^()\\\\]|\\\\.|(?1))*\))/s', '/(^|[,;])[^<>@,;:]*:/'], ['', '$1'], $list);
            // What cannot be read stays in the list as it is: it is no address, and the mail goes to nobody then.
            $parts = array_filter(array_map('trim', preg_split('/[,;]/', $plain ?? '?')), static fn (string $part): bool => $part !== '');
            return array_map(static fn (string $part): string => preg_match('/^[^<>]*<([^<>]*)>$/D', $part, $in) === 1 ? trim($in[1]) : $part, $parts);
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
        // A line ends with \n or \r\n. A \r alone would begin a header for whoever reads it so, and an empty line ends the head.
        if (preg_match('/^[^!-9;-~]|\r(?!\n)|\n[\r\n]/', $head) === 1) {
            return $failed('Multiple or malformed newlines found in additional_header');
        }
        $fields = $head === '' ? [] : preg_split('/\r?\n(?![ \t])/', $head);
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
        // All of them or nobody: an app hears one answer for the whole mail.
        if (preg_grep('/^[^\x00-\x20\x7f@<>]+@[^\x00-\x20\x7f@<>]+$/D', $recipients, PREG_GREP_INVERT) !== []) {
            return $failed('One of the recipients is no address');
        }
        if (!function_exists('stream_socket_client')) {
            return $failed('disable_functions has stream_socket_client, and this function needs it');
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
        foreach ($recipients as $address) {
            if (!$hears('2', "RCPT TO:<$address>")) {
                return $failed($answer);
            }
        }
        // The answer to the text is the last word: nothing is sent a second time.
        if (!$hears('3', 'DATA') || !$hears('2', (substr($text, -2) === "\r\n" ? $text : "$text\r\n") . '.')) {
            return $failed($answer);
        }
        fclose($door);
        return true;
    }
}

// mb_send_mail() starts that program too. This one writes the mail in the letters of mb_language(), as PHP does, and sends it with the function above:
// a subject such as `Grüße` as =?UTF-8?B?R3LDvMOfZQ==?=, and the text in base64.
if (!function_exists('mb_send_mail') && function_exists('mb_get_info') && function_exists('get_cfg_var') && get_cfg_var('azl.mb_send_mail') === '1') {
    function mb_send_mail($to, $subject, $message, $additional_headers = [], $additional_params = null)
    {
        $said = static function (string $name) use ($additional_headers): ?string {
            if (is_array($additional_headers)) {
                foreach ($additional_headers as $own => $value) {
                    if (strcasecmp((string) $own, $name) === 0) {
                        return implode(' ', (array) $value);
                    }
                }
                return null;
            }
            return preg_match('/^' . $name . '[ \t]*:(.*(?:\r?\n[ \t].*)*)/mi', (string) $additional_headers, $in) === 1 ? $in[1] : null;
        };
        $letters = mb_get_info('mail_charset');
        $type = $said('Content-Type');
        if ($type !== null && preg_match('/;\s*charset\s*=\s*"?([^\s;"]+)/i', $type, $in) === 1) {
            $letters = $in[1];
            try {
                mb_strlen('', $letters);
            } catch (ValueError) {
                trigger_error("mb_send_mail(): Unsupported charset \"$letters\" - will be regarded as ascii", E_USER_WARNING);
                $letters = 'ASCII';
            }
        }
        $wrap = $said('Content-Transfer-Encoding');
        $way = strtolower(trim($wrap ?? mb_get_info('mail_body_encoding')));
        if (!in_array($way, ['base64', '7bit', '8bit'], true)) {
            trigger_error("mb_send_mail(): Unsupported transfer encoding \"$way\" - will be regarded as 8bit", E_USER_WARNING);
            $way = '8bit';
        }
        $text = mb_convert_encoding((string) $message, $letters);
        $own = array_filter([
            'MIME-Version' => $said('MIME-Version') === null ? '1.0' : null,
            'Content-Type' => $type === null ? 'text/plain; charset=' . mb_preferred_mime_name($letters) : null,
            'Content-Transfer-Encoding' => $wrap === null ? $way : null,
        ]);
        if (is_array($additional_headers)) {
            $additional_headers += $own;
        } else {
            $lines = array_map(static fn (string $name, string $value): string => "$name: $value", array_keys($own), $own);
            $additional_headers = implode("\r\n", array_filter(array_merge([rtrim((string) $additional_headers)], $lines), static fn (string $line): bool => $line !== ''));
        }
        return mail(
            $to,
            mb_encode_mimeheader((string) $subject, $letters, mb_get_info('mail_header_encoding') === 'BASE64' ? 'B' : 'Q', "\r\n", strlen('Subject: ')),
            $way === 'base64' ? rtrim(chunk_split(base64_encode($text), 76, "\r\n")) : $text,
            $additional_headers
        );
    }
}
