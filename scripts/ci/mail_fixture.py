#!/usr/bin/env python3
"""The fixture mailbox of the real-server mail job (scripts/ci/mail_server_job.sh): messages of every
kind a mail client meets, built with the standard library only, with fake senders and addresses
(example.org, example.net: nothing here belongs to anybody).

`messages()` yields (folder, flags, internal date, bytes) in the order they are filed; the folders
are real names (not encoded). `FOLDERS` lists every folder to create with its special use.

Kinds: plain ASCII, UTF-8 with encoded words and quoted-printable, HTML next to plain text, HTML
with a picture of its own (cid:), attachments (a PDF, a CSV, a file whose name is UTF-8 by RFC
2231), legacy charsets (ISO-8859-1, Windows-1252, ISO-2022-JP), a thread of three, a message with
no Date, From or Message-ID, a message whose multipart is never closed and whose base64 is bad, a
message with a very long header, and (for the `huge` user only) a 9 MB attachment.
"""
import base64
import datetime
import email.policy
import random
from email.message import EmailMessage
from email.utils import format_datetime

ME = 'Ada Lovelace <ada@example.org>'
DOMAIN = 'example.org'

# (name, special use or None). `Entwürfe`, `Work/Projects` and `Ünïcödé/日本語` are names of the
# kind that need modified UTF-7 and a hierarchy delimiter.
FOLDERS = [
    ('Sent', '\\Sent'),
    ('Drafts', '\\Drafts'),
    ('Junk', '\\Junk'),
    ('Trash', '\\Trash'),
    ('Archive', '\\Archive'),
    ('Entwürfe', None),
    ('Work', None),
    ('Work/Projects', None),
    ('Ünïcödé', None),
    ('Ünïcödé/日本語', None),
]

SEEN = '\\Seen'
FLAGGED = '\\Flagged'

# The pixel of the picture a message carries itself: a 1x1 PNG.
PNG = base64.b64decode(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='
)

# What a test expects of the message `key` (subject, a word of its text, the number of
# attachments); the real-server tests read it from here through `expectations.json`.
EXPECT = {}


def _date(day, hour=10, minute=0):
    return datetime.datetime(2026, 9, day, hour, minute, tzinfo=datetime.timezone(datetime.timedelta(hours=2)))


def _base(key, subject, sender, to, when, message_id=None):
    msg = EmailMessage(policy=email.policy.SMTP)
    msg['Message-ID'] = message_id or '<%s@%s>' % (key, DOMAIN)
    msg['Date'] = format_datetime(when)
    msg['From'] = sender
    msg['To'] = to
    msg['Subject'] = subject
    return msg


def _bytes(msg):
    data = msg.as_bytes()
    # CRLF line ends, as a server stores them.
    return data.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')


def _expect(key, subject, word, attachments=0, inline=0):
    EXPECT[key] = {'subject': subject, 'word': word, 'attachments': attachments, 'inline': inline}


def messages(huge=False):
    """Every message of the fixture: (folder, flags, internal date, bytes)."""
    out = []

    def put(folder, key, msg, flags=(SEEN,), when=None):
        out.append((folder, tuple(flags), when or _date(10), _bytes(msg)))

    # --- INBOX ---
    when = _date(1, 9, 5)
    m = _base('plain', 'Garden plan for Saturday', 'Ben Okafor <ben@example.net>', ME, when)
    m.set_content('Hello Ada,\n\nbring gloves and the long ladder on Saturday.\n\nBen\n')
    _expect('plain', 'Garden plan for Saturday', 'ladder')
    put('INBOX', 'plain', m, flags=(), when=when)

    when = _date(2, 8, 15)
    subject = 'Grüße aus Tübingen – Ünïcödé 日本語'
    m = _base('utf8', subject, 'Jürgen Müller <juergen@example.net>', ME, when)
    m.set_content('Liebe Ada,\n\nschöne Grüße, der Preis ist 12 € – größer als gedacht. 日本語のテキスト.\n',
                  charset='utf-8', cte='quoted-printable')
    _expect('utf8', subject, 'größer')
    put('INBOX', 'utf8', m, flags=(), when=when)

    when = _date(3, 11, 30)
    m = _base('html', 'Garden Weekly: bulbs, frost and a sale', 'Garden Weekly <news@example.net>', ME, when)
    m.set_content('Bulbs are on sale.\nVisit https://example.net/sale\n')
    m.add_alternative(
        '<html><body><h1>Bulbs</h1><p>Bulbs are <b>on sale</b>.</p>'
        '<p><a href="https://example.net/sale">Visit the shop</a></p></body></html>', subtype='html')
    _expect('html', 'Garden Weekly: bulbs, frost and a sale', 'on sale')
    put('INBOX', 'html', m, flags=(), when=when)

    when = _date(4, 7, 45)
    m = _base('inline', 'Photo of the new bench', 'Carla Diaz <carla@example.net>', ME, when)
    m.set_content('The bench is finished, see the photo.\n')
    m.add_alternative('<html><body><p>The bench is <i>finished</i>:</p><img src="cid:bench@example.net"></body></html>',
                      subtype='html')
    m.get_payload()[1].add_related(PNG, 'image', 'png', cid='<bench@example.net>', filename='bench.png',
                                   disposition='inline')
    _expect('inline', 'Photo of the new bench', 'finished', attachments=None, inline=1)
    put('INBOX', 'inline', m, when=when)

    when = _date(5, 16, 20)
    m = _base('attachments', 'Invoice and the minutes', 'Dana Kim <dana@example.net>', ME, when)
    m.set_content('The invoice and the minutes are attached.\n')
    m.add_attachment(b'%PDF-1.4\n% fake pdf for a test\n%%EOF\n', maintype='application', subtype='pdf',
                     filename='invoice-2026-09.pdf')
    m.add_attachment('name,qty\nbulbs,40\nrake,2\n'.encode(), maintype='text', subtype='csv', filename='list.csv')
    m.add_attachment(b'PK\x03\x04 fake zip', maintype='application', subtype='zip', filename='Übersicht Größe.zip')
    _expect('attachments', 'Invoice and the minutes', 'minutes', attachments=3)
    put('INBOX', 'attachments', m, when=when)

    when = _date(6, 12, 0)
    m = _base('latin1', 'Café et thé', 'André <andre@example.net>', ME, when)
    m.set_content('Un café, un thé: très bien. À demain.\n', charset='iso-8859-1', cte='quoted-printable')
    _expect('latin1', 'Café et thé', 'très')
    put('INBOX', 'latin1', m, when=when)

    when = _date(7, 12, 0)
    m = _base('cp1252', 'Preis: 5 € “brutto”', 'Shop <shop@example.net>', ME, when)
    m.set_content('Der Preis ist 5 € – “brutto”.\n', charset='windows-1252', cte='quoted-printable')
    _expect('cp1252', 'Preis: 5 € “brutto”', 'brutto')
    put('INBOX', 'cp1252', m, when=when)

    when = _date(8, 3, 30)
    m = _base('jis', 'こんにちは', 'Sato <sato@example.net>', ME, when)
    m.set_content('こんにちは、元気ですか。\n', charset='iso-2022-jp', cte='7bit')
    _expect('jis', 'こんにちは', '元気')
    put('INBOX', 'jis', m, when=when)

    # a thread of three
    root = '<thread-1@%s>' % DOMAIN
    m = _base('thread1', 'Where do we meet?', 'Ben Okafor <ben@example.net>', ME, _date(9, 9, 0), root)
    m.set_content('Where do we meet on Saturday?\n')
    put('INBOX', 'thread1', m, when=_date(9, 9, 0))
    second = '<thread-2@%s>' % DOMAIN
    m = _base('thread2', 'Re: Where do we meet?', ME, 'Ben Okafor <ben@example.net>', _date(9, 9, 30), second)
    m['In-Reply-To'] = root
    m['References'] = root
    m.set_content('At the greenhouse.\n\n> Where do we meet on Saturday?\n')
    put('INBOX', 'thread2', m, when=_date(9, 9, 30))
    m = _base('thread3', 'Re: Where do we meet?', 'Ben Okafor <ben@example.net>', ME, _date(9, 10, 5))
    m['In-Reply-To'] = second
    m['References'] = '%s %s' % (root, second)
    m.set_content('Good, see you there.\n\n> At the greenhouse.\n>> Where do we meet on Saturday?\n')
    put('INBOX', 'thread3', m, flags=(), when=_date(9, 10, 5))
    EXPECT['thread3'] = {'subject': 'Re: Where do we meet?', 'word': 'greenhouse', 'attachments': 0, 'inline': 0}

    # no Date, no From, no Message-ID: only what a very bad program writes
    out.append(('INBOX', (), _date(11, 6, 0), b'Subject: bare\r\nTo: ada@example.org\r\n\r\nNo date, no sender.\r\n'))
    EXPECT['bare'] = {'subject': 'bare', 'word': 'sender', 'attachments': 0, 'inline': 0}

    # a multipart that is never closed, with bad base64
    broken = (
        b'Message-ID: <broken@example.org>\r\nDate: Fri, 11 Sep 2026 06:00:00 +0200\r\n'
        b'From: Eve <eve@example.net>\r\nTo: ada@example.org\r\nSubject: Broken parts\r\n'
        b'MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary="never-closed"\r\n\r\n'
        b'--never-closed\r\nContent-Type: text/plain\r\n\r\nThe text part is fine.\r\n'
        b'--never-closed\r\nContent-Type: application/pdf\r\nContent-Transfer-Encoding: base64\r\n'
        b'Content-Disposition: attachment; filename="bad.pdf"\r\n\r\n@@@@ not base64 !!!\r\n'
    )
    out.append(('INBOX', (), _date(11, 7, 0), broken))
    EXPECT['broken'] = {'subject': 'Broken parts', 'word': 'fine', 'attachments': None, 'inline': 0}

    # a header that runs on and on
    m = _base('longheader', 'x' * 400 + ' long subject', 'Long <long@example.net>', ME, _date(12, 8, 0))
    m['References'] = ' '.join('<r%d@%s>' % (i, DOMAIN) for i in range(60))
    m.set_content('A long header above.\n')
    put('INBOX', 'longheader', m, when=_date(12, 8, 0))

    # --- the other folders ---
    m = _base('sent1', 'Re: Garden plan for Saturday', ME, 'Ben Okafor <ben@example.net>', _date(1, 10, 0))
    m.set_content('Will do. Ada\n')
    put('Sent', 'sent1', m, when=_date(1, 10, 0))
    m = _base('sent2', 'Seeds order', ME, 'Shop <shop@example.net>', _date(3, 10, 0))
    m.set_content('Please send forty bulbs.\n')
    put('Sent', 'sent2', m, when=_date(3, 10, 0))
    m = _base('draft1', 'Unfinished letter', ME, 'Dana Kim <dana@example.net>', _date(5, 10, 0))
    m.set_content('Dear Dana,\n')
    put('Drafts', 'draft1', m, flags=(SEEN, '\\Draft'), when=_date(5, 10, 0))
    m = _base('junk1', 'You won a prize!!!', 'Prize <prize@example.net>', ME, _date(4, 3, 0))
    m.set_content('Click here now.\n')
    put('Junk', 'junk1', m, flags=(), when=_date(4, 3, 0))
    m = _base('trash1', 'Old receipt', 'Shop <shop@example.net>', ME, _date(2, 3, 0))
    m.set_content('Receipt.\n')
    put('Trash', 'trash1', m, when=_date(2, 3, 0))
    m = _base('archive1', 'Last year', 'Ben Okafor <ben@example.net>', ME, _date(1, 3, 0))
    m.set_content('An old note.\n')
    put('Archive', 'archive1', m, when=_date(1, 3, 0))
    m = _base('german1', 'Notizen', ME, ME, _date(6, 3, 0))
    m.set_content('Notizen im Ordner mit Umlaut.\n')
    put('Entwürfe', 'german1', m, when=_date(6, 3, 0))
    m = _base('work1', 'Kickoff', 'Dana Kim <dana@example.net>', ME, _date(7, 3, 0))
    m.set_content('Kickoff on Monday.\n')
    put('Work/Projects', 'work1', m, flags=(), when=_date(7, 3, 0))
    m = _base('uni1', 'Ordner mit Sonderzeichen', ME, ME, _date(8, 3, 0))
    m.set_content('Im Ordner Ünïcödé/日本語.\n')
    put('Ünïcödé/日本語', 'uni1', m, when=_date(8, 3, 0))

    if huge:
        rng = random.Random(7)
        payload = bytes(rng.getrandbits(8) for _ in range(9 * 1024 * 1024))
        m = _base('huge', 'The big file', 'Frank <frank@example.net>', ME, _date(13, 8, 0))
        m.set_content('Nine megabytes attached.\n')
        m.add_attachment(payload, maintype='application', subtype='octet-stream', filename='big.bin')
        put('INBOX', 'huge', m, when=_date(13, 8, 0))
        EXPECT['huge'] = {'subject': 'The big file', 'word': 'megabytes', 'attachments': 1, 'inline': 0}
    return out


def many(count):
    """`count` small messages for the INBOX of the large mailbox (the 2000-message scenario)."""
    out = []
    for n in range(1, count + 1):
        when = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc) + datetime.timedelta(minutes=7 * n)
        m = _base('bulk%d' % n, 'Message number %d' % n, 'Sender %d <s%d@example.net>' % (n % 40, n % 40), ME, when)
        m.set_content('Body of message %d.\n' % n)
        flags = (SEEN,) if n % 3 else ()
        out.append(('INBOX', flags, when, _bytes(m)))
    return out
