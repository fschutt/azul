#!/usr/bin/env python3
"""Writes the showcase mailbox of AzMail's sample account: examples/azul-mail/scripts/sample_mail_showcase/
(`AZMAIL_SAMPLE_SET=showcase` with `--sample`, examples/azul-mail/src/sample.rs). It is made up, and says so
where a person could take it for real: Ada Lovelace's garden club in a town that does not exist, senders
with invented names at example.org / example.net (domains reserved for examples), a thread of three, two
attachments and a PDF (a few bytes that are no real document), one newsletter with a picture of its own,
six unread messages of twelve, one flagged.

    python3 scripts/ci/azmail_showcase_mail.py [OUT]

The files are committed: the app embeds them. A message's flags are the header `X-Sample-Flags`
(`\\Seen`, `\\Flagged`), which the sample's filing reads; no header, no flags (unread).
"""
import base64
import datetime
import email.policy
import sys
from email.message import EmailMessage
from email.utils import format_datetime
from pathlib import Path

ME = 'Ada Lovelace <ada@example.org>'
TZ = datetime.timezone(datetime.timedelta(hours=1))
SEEN = '\\Seen'

# A 2x2 pixel PNG: the picture the newsletter carries.
PNG = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFklEQVR42mNk+M9Qz0AEYBxVSF+FAP5FDvcfRYWgAAAAAElFTkSuQmCC')


def when(month, day, hour, minute):
    return datetime.datetime(2026, month, day, hour, minute, tzinfo=TZ)


def base(key, subject, sender, to, at, flags=None, extra=None):
    m = EmailMessage(policy=email.policy.SMTP)
    m['Message-ID'] = '<%s@example.org>' % key
    m['Date'] = format_datetime(at)
    m['From'] = sender
    m['To'] = to
    m['Subject'] = subject
    for name, value in (extra or {}).items():
        m[name] = value
    if flags is not None:
        m['X-Sample-Flags'] = flags
    return m


def write(out, folder, number, slug, message):
    directory = out / folder
    directory.mkdir(parents=True, exist_ok=True)
    data = message.as_bytes().replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
    (directory / ('%04d-%s.eml' % (number, slug))).write_bytes(data)


def main():
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[2] / 'examples/azul-mail/scripts/sample_mail_showcase'
    n = 0

    def inbox(slug, message):
        nonlocal n
        n += 1
        write(out, 'INBOX', n, slug, message)

    m = base('showcase-seed-swap', 'Seed swap at the greenhouse on Saturday', 'Mara Lindqvist <mara.lindqvist@example.net>', ME, when(11, 30, 17, 40))
    m.set_content('Hi Ada,\n\nthe seed swap is on Saturday at ten, in the big greenhouse. Bring what you have left over\n'
                  'and a pen for the labels. Tea and ginger cake from eleven.\n\nMara\n')
    inbox('seed-swap', m)

    m = base('showcase-invoice', 'Invoice 2026-114: cold frame and bulbs', 'Okonkwo Garden Supply <orders@okonkwo-garden.example.net>', ME, when(11, 30, 14, 5))
    m.set_content('Dear Ada,\n\nthe invoice for the cold frame and forty tulip bulbs is attached. Delivery is on Tuesday\n'
                  'between eight and noon.\n\nKind regards,\nOkonkwo Garden Supply\n')
    m.add_attachment(b'%PDF-1.4\n% an example, not a real document\n%%EOF\n', maintype='application', subtype='pdf', filename='invoice-2026-114.pdf')
    inbox('invoice', m)

    m = base('showcase-trail-map', 'Trail map for the spring walk', 'Priya Raman <priya.raman@example.net>', ME, when(11, 27, 9, 12), flags=SEEN)
    m.set_content('Hello Ada,\n\ncould you look over the trail map for the spring walk? I marked the benches and the\n'
                  'muddy part near the stream.\n\nPriya\n')
    inbox('trail-map', m)

    m = base('showcase-trail-map-2', 'Re: Trail map for the spring walk', 'Tomás Herrera <tomas.herrera@example.net>', 'Priya Raman <priya.raman@example.net>, Ada Lovelace <ada@example.org>',
             when(11, 27, 18, 30), extra={'In-Reply-To': '<showcase-trail-map@example.org>', 'References': '<showcase-trail-map@example.org>'})
    m.set_content('I can bring the boots for the muddy part, two pairs are in the shed.\n\n> could you look over the trail map for the spring walk? I marked the benches and the\n> muddy part near the stream.\n\nTomás\n', charset='utf-8')
    inbox('trail-map-reply', m)

    m = base('showcase-library', 'Two books are due on Friday', 'Harbor City Library <desk@harborcity-library.example.net>', ME, when(11, 26, 8, 0), flags=SEEN)
    m.set_content('Dear Ada Lovelace,\n\ntwo books are due on Friday: "The Winter Garden" and "Small Orchards". You can renew\nthem online or at the desk.\n\nHarbor City Library\n')
    inbox('library', m)

    m = base('showcase-newsletter', 'Garden Weekly: what to plant in December', 'Garden Weekly <news@gardenweekly.example.net>', ME, when(11, 25, 6, 30))
    m.set_content('What to plant in December: garlic, broad beans and a hedge. Read it online: https://gardenweekly.example.net/december\n')
    m.add_alternative('<html><body style="font-family: sans-serif"><h2>What to plant in December</h2>'
                      '<p><img src="cid:garlic@example.net" width="64" height="64" alt=""></p>'
                      '<p>Garlic, broad beans and a hedge: the ground is cold but not frozen.</p>'
                      '<p><a href="https://gardenweekly.example.net/december">Read it online</a></p></body></html>', subtype='html')
    m.get_payload()[1].add_related(PNG, 'image', 'png', cid='<garlic@example.net>', filename='garlic.png', disposition='inline')
    inbox('newsletter', m)

    m = base('showcase-photos', 'Photos from the orchard', 'Nina Vogt <nina.vogt@example.net>', ME, when(11, 23, 20, 15), flags='\\Seen \\Flagged')
    m.set_content('Here are two photos from Sunday: the old pear tree and the new gate.\n\nNina\n')
    m.add_attachment(b'\xff\xd8\xff\xe0 example image, not a photo', maintype='image', subtype='jpeg', filename='pear-tree.jpg')
    m.add_attachment(b'\xff\xd8\xff\xe0 example image, not a photo', maintype='image', subtype='jpeg', filename='new-gate.jpg')
    inbox('photos', m)

    m = base('showcase-minutes', 'Minutes of the November meeting', 'Allotment Committee <committee@allotments.example.net>', ME, when(11, 22, 12, 0))
    m.set_content('Dear members,\n\nthe minutes of the November meeting are attached. The water rota for the new year\nneeds two more names.\n\nThe committee\n')
    m.add_attachment(b'PK\x03\x04 example, not a real document', maintype='application',
                     subtype='vnd.openxmlformats-officedocument.wordprocessingml.document', filename='minutes-november.docx')
    inbox('minutes', m)

    m = base('showcase-lunch', 'Lunch on Thursday?', 'Tomás Herrera <tomas.herrera@example.net>', ME, when(11, 20, 11, 45), flags=SEEN)
    m.set_content('Are you free on Thursday for lunch? The new soup place by the market opens at noon.\n\nTomás\n', charset='utf-8')
    inbox('lunch', m)

    m = base('showcase-welcome', 'Welcome to the Orchard Co-op, Ada', 'Orchard Co-op <hello@orchard-coop.example.net>', ME, when(11, 18, 10, 0), flags=SEEN)
    m.set_content('Welcome! Your membership starts today. Pick-up days are on Saturdays from nine to noon.\n')
    inbox('welcome', m)

    m = base('showcase-frost', 'Frost warning for tonight', 'Harbor City Weather <alerts@harborcity-weather.example.net>', ME, when(11, 17, 15, 30), flags=SEEN)
    m.set_content('Frost is expected tonight: down to -3 C after midnight. Cover tender plants.\n')
    inbox('frost', m)

    m = base('showcase-trail-map-3', 'Re: Re: Trail map for the spring walk', 'Priya Raman <priya.raman@example.net>', ME, when(11, 28, 7, 50),
             extra={'In-Reply-To': '<showcase-trail-map-2@example.org>', 'References': '<showcase-trail-map@example.org> <showcase-trail-map-2@example.org>'})
    m.set_content('Thank you both. Boots are settled, then. I will print the map on Friday.\n\n> I can bring the boots for the muddy part, two pairs are in the shed.\n>> could you look over the trail map for the spring walk?\n\nPriya\n')
    inbox('trail-map-last', m)

    # Sent
    m = base('showcase-sent-1', 'Re: Seed swap last year', ME, 'Mara Lindqvist <mara.lindqvist@example.net>', when(11, 12, 9, 0), flags=SEEN)
    m.set_content('Yes, I will bring the sweet pea seeds again.\n\nAda\n')
    write(out, 'Sent', 1, 'seed-swap', m)
    m = base('showcase-sent-2', 'Order: forty tulip bulbs', ME, 'Okonkwo Garden Supply <orders@okonkwo-garden.example.net>', when(11, 19, 16, 20), flags=SEEN)
    m.set_content('Please send forty tulip bulbs (mixed red) and the cold frame from the catalogue.\n\nAda Lovelace\n')
    write(out, 'Sent', 2, 'order', m)
    # a draft and a junk mail
    m = base('showcase-draft-1', 'Thank you for the map', ME, 'Priya Raman <priya.raman@example.net>', when(11, 28, 8, 5), flags=SEEN)
    m.set_content('Dear Priya,\n')
    write(out, 'Drafts', 1, 'draft', m)
    m = base('showcase-junk-1', 'Claim your free garden gnome', 'Prize Desk <win@prizes.example.net>', ME, when(11, 21, 3, 0), flags=SEEN)
    m.set_content('Click here to claim. This is an example of junk mail.\n')
    write(out, 'Spam', 1, 'junk', m)
    print('wrote', out)


if __name__ == '__main__':
    main()
