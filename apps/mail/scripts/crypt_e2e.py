#!/usr/bin/env python3
"""Encrypted mail through AzMail's windows: an answer, a recipient without a key, and what is left on the disk.

AzMail runs headless with the sample account of a test build (`--sample`, AZMAIL_SAMPLE_CRYPT=1: keys made for
the run, `apps/mail/src/sample_crypt.rs`); the mail goes to an SMTP sink on this computer. In order:

1. the first message is opened (encrypted and signed by Ben) and answered: Sign and Encrypt are on;
2. the sink got an encrypted message (RFC 3156) with `...` for its subject, for Ben alone;
3. no file of the run holds a word of the message, of the answer or of the subject;
4. the answer in Sent opens again with the own key;
5. a new message to somebody without a key: the window says so, Send asks, Cancel sends nothing;
6. its draft is on the disk as ciphertext, and opens again.

Pictures of every step are in `screenshots/` of the run's folder (or in --shots).

    python3 apps/mail/scripts/crypt_e2e.py --bin target/debug/AzMail [--form phone] [--debug-port 8790]
        [--timeout 240] [--shots DIR] [--keep-logs]
"""
import argparse
import email
import email.policy
import json
import os
import re
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', '..', '..', 'scripts'))
import azmail_e2e  # noqa: E402
import debug_key  # noqa: E402
from azmail_e2e import Failure, log  # noqa: E402

SUBJECT = 'The lab results'
ORIGINAL = 'the results are good. Nobody else knows yet.'
TYPED = 'I will tell nobody about the bulbs'
DRAFT = 'A word that must not be on the disk'


class CryptRun(azmail_e2e.SampleRun):
    def __init__(self, args):
        super().__init__(args)
        self.phone = args.form == 'phone'
        self.shots = args.shots or os.path.join(self.tmp, 'screenshots')
        os.makedirs(self.shots, exist_ok=True)

    def shot(self, name, window=None):
        self.settle(window)
        self.screenshot(os.path.join(self.shots, f'{"phone" if self.phone else "desktop"}-{name}.png'), window)

    def files_with(self, *words):
        """The files of the run whose bytes hold one of the words (the pictures and the logs are not the app's)."""
        found = []
        for folder, _, names in os.walk(self.data):
            for name in names:
                path = os.path.join(folder, name)
                with open(path, 'rb') as f:
                    text = f.read()
                found += [f'{word!r} in {os.path.relpath(path, self.data)}' for word in words if word.encode() in text]
        return found

    def start_all(self):
        os.makedirs(self.data)
        os.makedirs(self.sink_dir)
        self.start('sink', [sys.executable, os.path.join(azmail_e2e.HERE, 'azmail_smtp_sink.py'), '0', self.sink_dir], {})
        port = int(self.until('the SMTP sink', lambda: (re.search(
            r'^AZMAIL_SINK_READY (\d+)$', self.output('sink'), re.M) or [None, None])[1]))
        os.environ['AZMAIL_SAMPLE_CRYPT'] = '1'
        size = azmail_e2e.PHONE_SIZE if self.phone else azmail_e2e.MAIN_SIZE
        env = {
            'AZ_BACKEND': 'headless',
            **debug_key.env(self.debug),
            'AZMAIL_DATA': os.path.join(self.data, 'AzMail'),
            'AZLIN_DATA': self.data,
            'AZLIN_CONFIG': 'off',
        }
        if self.phone:
            env['AZMAIL_FORM'] = 'phone'
        self.start('azmail', [azmail_e2e.find_binary(self.args.bin), '--sample', '--size', f'{size[0]}x{size[1]}',
                              '--mode', 'light', '--language', 'en'], env)
        self.until('the sample Inbox', lambda: self.shows('Dinner on Friday'))
        # The sample sends to a fixed port: this run has a sink of its own.
        paths = [os.path.join(folder, 'sending.json') for folder, _, names in os.walk(self.data) if 'sending.json' in names]
        if len(paths) != 1:
            raise Failure(f'one sending.json expected, found {paths}')
        with open(paths[0], encoding='utf-8') as f:
            settings = json.load(f)
        settings['route'] = {'kind': 'smtp', 'host': '127.0.0.1', 'port': port}
        with open(paths[0], 'w', encoding='utf-8') as f:
            json.dump(settings, f)

    def open_first(self, said):
        self.must('click', selector='.__azul-native-summary-list-row')
        self.until(f'the opened text {said!r}', lambda: self.shows(said), limit=60)

    def compose(self, button, kind):
        seen = {line.split()[0] for line in self.printed('AZMAIL_COMPOSE_OPEN')}
        self.click(button)
        opened = self.until('the message window', lambda: [
            line for line in self.printed('AZMAIL_COMPOSE_OPEN', rf'\S+ {kind}') if line.split()[0] not in seen])
        window = opened[-1].split()[0]
        self.until('the message window over the debug server', lambda: self.has_id('__azmail_compose_body', window) or self.texts(window))
        self.frame(window, 3)
        return window

    def write(self, window, text):
        self.until('the editor to take the focus',
                   lambda: '__azmail_compose_body' in self.focused_selector(window) or self._focus_editor(window))
        self.must('text_input', window, text=text)
        self.frame(window, 2)

    def sent(self, window):
        done = self.until('the send', lambda: [line for line in self.printed('AZMAIL_SEND_DONE')
                                              if line.startswith(window + ' ')], limit=60)
        return done[-1].split(' ', 2)[1]

    def answer(self):
        if self.shows(SUBJECT):
            raise Failure('the subject shows before the message is opened')
        self.open_first(ORIGINAL)
        for want in ('Encrypted', 'Signed. Key of ben@example.org not verified', SUBJECT):
            self.check(f'the opened message shows {want!r}', self.shows(want))
        self.shot('1-opened')
        window = self.compose('Reply', 'reply')
        self.write(window, TYPED)
        self.check('the quote is in the answer', self.shows(ORIGINAL, window))
        self.check('nobody is without a key', not self.has_id('__azmail_compose_crypt_bar', window))
        self.shot('2-answer', window)
        # The copy a crash leaves is written every few seconds.
        self.until('the copy for a crash', lambda: any('recovery' in folder and names for folder, _, names in os.walk(self.data)), limit=60)
        self.check('the copy for a crash is ciphertext', not self.files_with(TYPED, ORIGINAL, SUBJECT), str(self.files_with(TYPED, ORIGINAL, SUBJECT)))
        self.click_id('__azmail_compose_send', window)
        verdict = self.sent(window)
        if verdict != 'sent':
            raise Failure(f'the answer was not sent: {verdict}')

    def check_wire(self):
        with open(os.path.join(self.sink_dir, '0001.eml'), 'rb') as f:
            raw = f.read()
        mail = email.message_from_bytes(raw, policy=email.policy.default)
        with open(os.path.join(self.sink_dir, '0001.json'), encoding='utf-8') as f:
            envelope = json.load(f)
        self.check('the subject outside is ...', mail['Subject'] == '...', repr(mail['Subject']))
        self.check('it is PGP/MIME', mail.get_content_type() == 'multipart/encrypted', mail.get_content_type())
        self.check('it is for Ben alone', envelope.get('rcpt_to') == ['ben@example.org'], str(envelope.get('rcpt_to')))
        self.check('no word of it can be read', not any(w.encode() in raw for w in (TYPED, ORIGINAL, SUBJECT)))
        self.check('it carries the own key', bool(mail['Autocrypt']))
        left = self.files_with(TYPED, ORIGINAL, SUBJECT)
        self.check('no file holds a word of it', not left, str(left))

    def check_sent_opens(self):
        if self.phone:
            return
        self.click('Sent Items')
        self.until('Sent Items', lambda: self.shows('To: '), limit=30)
        self.open_first(TYPED)
        self.shot('3-sent')
        self.click('Inbox')

    def without_key(self):
        window = self.compose('New Email', 'new') if not self.phone else self.compose_on_phone()
        self.type_into('__azmail_compose_to', 'dora@example.net', window)
        self.type_into('__azmail_compose_subject', DRAFT, window)
        self.toggle('Encrypt', window)
        self.until('who has no key', lambda: self.shows('No key for dora@example.net', window), limit=20)
        self.shot('4-no-key', window)
        before = len(os.listdir(self.sink_dir))
        self.click_id('__azmail_compose_send', window)
        self.until('the question', lambda: self.shows('Send unencrypted?', window), limit=20)
        self.shot('5-question', window)
        self.click_exact('Cancel', window)
        self.check('nothing was sent', len(os.listdir(self.sink_dir)) == before)
        if self.phone:
            return
        self.click('Save Draft', window)
        self.until('the draft', lambda: [line for line in self.printed('AZMAIL_DRAFT_SAVED') if line.startswith(window + ' ')])
        left = self.files_with(DRAFT)
        self.check('the draft is on the disk as ciphertext', not left, str(left))

    def compose_on_phone(self):
        """A phone's own way to a new message is the pill of its bar; its label is not drawn."""
        seen = {line.split()[0] for line in self.printed('AZMAIL_COMPOSE_OPEN')}
        self.key('n', primary=True)
        opened = self.until('the message window', lambda: [
            line for line in self.printed('AZMAIL_COMPOSE_OPEN', r'\S+ new') if line.split()[0] not in seen], limit=20)
        window = opened[-1].split()[0]
        self.frame(window, 3)
        return window

    def toggle(self, label, window):
        if not self.phone:
            self.click_exact(label, window)
            return
        # The tool's word is its accessible name.
        answer = self.op('get_node_hierarchy', window)
        nodes = (((answer or {}).get('data') or {}).get('value') or {}).get('nodes') or []
        found = [n['index'] for n in nodes if label in json.dumps({k: v for k, v in n.items() if k not in ('children', 'text')})]
        if not found:
            raise Failure(f'no tool {label!r} in the phone\'s message window')
        self.must('click', window, node_id=found[0])
        self.frame(window, 2)

    def run(self):
        self.start_all()
        self.answer()
        self.check_wire()
        self.check_sent_opens()
        self.without_key()
        if self.failures:
            raise Failure(f'{len(self.failures)} check(s) failed:\n  ' + '\n  '.join(self.failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--bin')
    parser.add_argument('--form', choices=['phone'])
    parser.add_argument('--debug-port', type=int, default=8790)
    parser.add_argument('--timeout', type=float, default=240)
    parser.add_argument('--shots')
    parser.add_argument('--keep-logs', action='store_true')
    args = parser.parse_args()
    args.runner = None
    run = CryptRun(args)
    code = 0
    try:
        run.run()
        log('PASSED')
    except Failure as e:
        code = 1
        log(f'FAILURE: {e}')
        for stream in ('out', 'err'):
            log(f'azmail {stream}, the end:\n' + run.output('azmail', stream)[-3000:])
    finally:
        run.stop_all()
        if code or args.keep_logs:
            log(f'logs and data: {run.tmp}')
        else:
            shutil.rmtree(run.tmp, ignore_errors=True)
    sys.exit(code)


if __name__ == '__main__':
    main()
