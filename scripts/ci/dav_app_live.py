#!/usr/bin/env python3
"""AzContacts and AzCalendar against a real CardDAV and CalDAV server on this computer: an account is added by hand, its entries are
shown, one is changed (a contact) or deleted (an event) and that is sent, and what changes on the server meanwhile arrives after the
next start.

    python3 scripts/ci/dav_app_live.py --app PATH/AzContacts --dir DIR
    python3 scripts/ci/dav_app_live.py --app PATH/AzCalendar --dir DIR

The app is a normal build, driven by scenario steps (AZ_E2E) without a window; libazul needs its test hooks (LD_LIBRARY_PATH names
its folder). The server is Radicale over HTTPS from scripts/ci/dav_server_setup.py, whose certificate the app's configuration names
as the one root it trusts; the keyring is a file below DIR. No provider's account, no address outside of this computer.
"""
import argparse
import base64
import json
import os
import re
import ssl
import subprocess
import sys
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import dav_server_setup as dav  # noqa: E402

USER = 't15'
BASE = 'https://%s:%d' % (dav.HOST, dav.RADICALE_TLS)
BOOK = '/%s/team/' % USER
CALENDAR = '/%s/work/' % USER
CARD, EVENT = 'text/vcard; charset=utf-8', 'text/calendar; charset=utf-8'

ADA = ('BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ada-1\r\nN:Lovelace;Ada;;;\r\nFN:Ada Lovelace\r\nTEL;TYPE=CELL:+44 20 7946 0001\r\n'
       'X-KEPT-BY-NOBODY-ELSE;X-WHO=phone:a\\, b\r\nitem1.X-ABLABEL:Bridge\r\nEND:VCARD\r\n')
GRACE = 'BEGIN:VCARD\r\nVERSION:3.0\r\nUID:grace-1\r\nN:Hopper;Grace;;;\r\nFN:Grace Hopper\r\nEND:VCARD\r\n'
MARY = 'BEGIN:VCARD\r\nVERSION:3.0\r\nUID:mary-1\r\nN:Jackson;Mary;;;\r\nFN:Mary Jackson\r\nEND:VCARD\r\n'
NEW_BOOK = ('<?xml version="1.0"?><d:mkcol xmlns:d="DAV:" xmlns:b="urn:ietf:params:xml:ns:carddav"><d:set><d:prop><d:resourcetype>'
            '<d:collection/><b:addressbook/></d:resourcetype><d:displayname>Team</d:displayname></d:prop></d:set></d:mkcol>')
NEW_CALENDAR = ('<?xml version="1.0"?><c:mkcalendar xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:set><d:prop>'
                '<d:displayname>Work</d:displayname></d:prop></d:set></c:mkcalendar>')


def event(uid, title, hour, more=''):
    """An event of today, one hour long; the app runs in UTC."""
    day = time.strftime('%Y%m%d', time.gmtime())
    return ('BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\nX-WR-FROM:elsewhere\r\nBEGIN:VEVENT\r\nUID:%s\r\nDTSTAMP:20260101T000000Z\r\n'
            'DTSTART:%sT%02d0000Z\r\nDTEND:%sT%02d0000Z\r\nSUMMARY:%s\r\n%sEND:VEVENT\r\nEND:VCALENDAR\r\n') % (uid, day, hour, day, hour + 1, title, more)


class Server:
    """What the person's other device does."""

    def __init__(self, cert):
        self.context = ssl.create_default_context(cafile=cert)

    def ask(self, method, path, body=None, kind=CARD):
        """(status, text)."""
        login = base64.b64encode(('%s:%s' % (USER, dav.PASSWORD)).encode()).decode()
        headers = {'Authorization': 'Basic ' + login}
        if body:
            headers['Content-Type'] = kind
        request = urllib.request.Request(BASE + path, method=method, data=body.encode() if body else None, headers=headers)
        try:
            with urllib.request.urlopen(request, context=self.context, timeout=20) as answer:
                return answer.status, answer.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def do(self, method, path, body=None, kind=CARD):
        status, answer = self.ask(method, path, body, kind)
        if status >= 300:
            raise SystemExit('FAIL %s %s: %s %s' % (method, path, status, answer[:300]))

    def names(self):
        """The full names in the book, in order."""
        return sorted(re.findall(r'^FN:(.*?)\r?$', self.ask('GET', BOOK)[1], re.M))

    def titles(self):
        """The titles in the calendar, in order."""
        return sorted(re.findall(r'^SUMMARY:(.*?)\r?$', self.ask('GET', CALENDAR)[1], re.M))


def pause(ms=300):
    settled = [{'op': 'wait_frame'}, {'op': 'wait_frame'}, {'op': 'wait_settled', 'timeout_ms': 3000}, {'op': 'wait_frame'}]
    return [{'op': 'wait', 'ms': ms, 'real': True}] + settled


def click(what, ms=300):
    return [{'op': 'click', 'selector' if what[0] in '#.' else 'text': what}] + pause(ms)


def write(field, text):
    return click(field) + [{'op': 'text_input', 'text': text}] + pause()


def shot(text):
    return [{'op': 'print', 'text': 'SHOT ' + text}, {'op': 'take_screenshot'}]


def there(selector, is_there=True):
    return [{'op': 'assert_exists' if is_there else 'assert_not_exists', 'selector': selector}]


def shown(text, is_shown=True):
    answer = '"found":true' if is_shown else '"found":false'
    return [{'op': 'find_node_by_text', 'text': text}, {'op': 'assert_response', 'contains': answer}]


KEY = {'key': 'comma', 'modifiers': {'ctrl': True, 'meta': True}}
BEGIN = [{'op': 'resize', 'width': 1280, 'height': 800}, {'op': 'set_mode', 'mode': 'light'}, {'op': 'set_theme', 'theme': 'flora'}] + pause(1500)
ACCOUNTS = [dict(KEY, op='key_down'), dict(KEY, op='key_up')] + pause() + click('Accounts')
CLOSE = click('#appkit-settings-ok')


def run(args, name, steps):
    """One start of the app with `steps`; what it printed."""
    scenario = os.path.join(args.dir, name + '.json')
    with open(scenario, 'w') as f:
        json.dump([{'name': name, 'description': name, 'steps': steps}], f, indent=1)
    shots, home, data = os.path.join(args.dir, 'shots', name), os.path.join(args.dir, 'home'), os.path.join(args.dir, 'data')
    for folder in (shots, data, os.path.join(home, 'tmp')):
        os.makedirs(folder, exist_ok=True)
    env = dict(os.environ, HOME=home, XDG_DATA_HOME=os.path.join(home, 'share'), TMPDIR=os.path.join(home, 'tmp'), AZLIN_DATA=data,
               AZLIN_CONFIG=os.path.join(args.dir, 'config.json'), AZ_KEYRING_FILE=os.path.join(args.dir, 'keyring.json'), AZ_BACKEND='headless',
               AZ_E2E=scenario, AZ_E2E_SHOT_DIR=shots, LANG='en_US.UTF-8', TZ='UTC')
    log = os.path.join(args.dir, name + '.log')
    with open(log, 'w') as out:
        code = subprocess.run([args.app], env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT, timeout=300).returncode
    with open(log, errors='replace') as f:
        text = re.sub(r'\x1b\[[0-9;]*m', '', f.read())
    good = re.search(r'test %s \.\.\. .*PASS' % name, text) and not re.search(r'test %s \.\.\. .*(FAIL|XPASS)' % name, text)
    dav.say('%s %s (exit %s, %s)' % ('ok  ' if good else 'FAIL', name, code, log))
    if not good:
        dav.say('\n'.join(line[:300] for line in text.splitlines()[-40:]))
        raise SystemExit(1)
    if dav.PASSWORD in text:
        raise SystemExit('FAIL the password is in what the app prints')
    return text


def same(what, have, want):
    if have != want:
        raise SystemExit('FAIL %s: %r, wanted %r' % (what, have, want))
    dav.say('ok   %s' % what)


def with_password(*folders):
    """The files below `folders` that hold the password."""
    found = []
    for folder, _, names in (step for top in folders for step in os.walk(top)):
        for path in (os.path.join(folder, name) for name in names):
            with open(path, 'rb') as f:
                if dav.PASSWORD.encode() in f.read():
                    found.append(path)
    return found


def new_account():
    """The steps from "Add account" to an account that is synced."""
    # OpenSSL has the hybrid key exchanges from version 3.5 on; without them the page asks whether the older encryption is all right
    allow = [] if ssl.OPENSSL_VERSION_INFO >= (3, 5) else there('#dav-trouble') + shot('The server has an older encryption') + click('#dav-go', 8000)
    find = click('#dav-new') + write('#dav-address', USER) + write('#dav-password', dav.PASSWORD) + write('#dav-server', BASE + '/') + click('#dav-go', 3000)
    keep = shot('What the account has') + there('#dav-found') + click('#dav-keep', 4000) + there('#dav-found', False) + there('#dav-state')
    return find + allow + keep + shot('The account is there')


def no_password_in_files(args):
    same('the password is in no file of the app', with_password(os.path.join(args.dir, 'home'), os.path.join(args.dir, 'data')), [])


def contacts(args, server):
    server.do('MKCOL', BOOK, NEW_BOOK, 'application/xml; charset=utf-8')
    server.do('PUT', BOOK + 'ada.vcf', ADA)
    server.do('PUT', BOOK + 'grace.vcf', GRACE)
    change = (click('Ada Lovelace') + click('#__azcontacts_card-edit') + write('#__azcontacts_edit-title', 'Analyst') + click('#__azcontacts_edit-save', 9000)
              + shown('Analyst') + shot('A contact of the server, changed here'))
    text = run(args, 'contacts_first_start', BEGIN + ACCOUNTS + new_account() + CLOSE + shown('Ada Lovelace') + shown('Grace Hopper') + change)
    same('two contacts of the server are shown', re.findall(r'AZCONTACTS_SERVER_LOADED (\d+)', text)[-1], '2')
    card = server.ask('GET', BOOK + 'ada.vcf')[1]
    for line in ('TITLE:Analyst', 'UID:ada-1', 'X-KEPT-BY-NOBODY-ELSE;X-WHO=phone:a\\, b', 'item1.X-ABLABEL:Bridge', '+44 20 7946 0001'):
        same('on the server: ' + line, line in card, True)
    same('no contact is doubled or lost', server.names(), ['Ada Lovelace', 'Grace Hopper'])
    no_password_in_files(args)

    # what happens there while the app is closed
    server.do('PUT', BOOK + 'mary.vcf', MARY)
    server.do('DELETE', BOOK + 'grace.vcf')
    waits = shown('Ada Lovelace') + shown('Mary Jackson', False) + ACCOUNTS + shot('After a start the account waits for the person')
    arrives = click('#dav-sync-now', 4000) + CLOSE + shown('Mary Jackson') + shown('Grace Hopper', False) + shot('What came from the server')
    run(args, 'contacts_second_start', BEGIN + waits + arrives)
    same('the server is as it was', server.names(), ['Ada Lovelace', 'Mary Jackson'])


def calendars(args, server):
    # as on a phone: there a dialog is drawn in the window, on a desktop it is a window of its own no step can click in
    begin = [{'op': 'set_display_preset', 'preset': 'pixel8'}] + BEGIN[1:] + [{'op': 'azcal_view', 'view': 'agenda'}] + pause()
    server.do('MKCALENDAR', CALENDAR, NEW_CALENDAR, 'application/xml; charset=utf-8')
    server.do('PUT', CALENDAR + 'tea.ics', event('tea-1', 'Tea with Ada', 9), EVENT)
    server.do('PUT', CALENDAR + 'series.ics', event('series-1', 'Standup there', 11, 'RRULE:FREQ=DAILY\r\nX-KEPT:1\r\n'), EVENT)
    page = lambda name: [{'op': 'azcal_page', 'page': name}] + pause()  # noqa: E731
    select = lambda title: [{'op': 'azcal_select_event', 'title': title}] + pause()  # noqa: E731
    delete = select('Tea with Ada') + click('#__azcal_preview-delete', 9000) + shown('Deleted "Tea with Ada"') + shot('An event of the server, deleted here')
    text = run(args, 'calendar_first_start', begin + page('calendars') + new_account() + page('none') + shown('Tea with Ada') + shown('Standup there')
               + shot('The events of the server') + delete)
    same('one calendar and one event are left', re.findall(r'AZCAL_SERVER_EVENTS (\d+ \d+)', text)[-1], '1 1')
    same('the event is deleted on the server', server.titles(), ['Standup there'])
    no_password_in_files(args)

    server.do('PUT', CALENDAR + 'review.ics', event('review-1', 'Review there', 14), EVENT)
    waits = shown('Standup there') + shown('Review there', False) + page('calendars') + shot('After a start the account waits for the person')
    undo = (select('Review there') + click('#__azcal_preview-delete', 500) + click('Undo', 9000) + shown('Deleted "Review there"', False) + shown('Review there') + shot('Deleted and taken back'))
    run(args, 'calendar_second_start', begin + waits + click('#dav-sync-now', 4000) + page('none') + shown('Review there') + undo)
    same('nothing is doubled or lost', server.titles(), ['Review there', 'Standup there'])
    series = server.ask('GET', CALENDAR + 'series.ics')[1]
    same('the series is as it was', series.count('X-KEPT:1') + series.count('RRULE:FREQ=DAILY'), 2)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n', 1)[0])
    ap.add_argument('--app', required=True)
    ap.add_argument('--dir', required=True)
    args = ap.parse_args()
    args.dir, args.app = os.path.abspath(args.dir), os.path.abspath(args.app)
    servers = os.path.join(args.dir, 'servers')
    if os.path.exists(servers):
        raise SystemExit('%s was used before: a run begins with an empty folder' % args.dir)
    os.makedirs(servers)
    cert = dav.radicale(servers)[1]
    with open(os.path.join(args.dir, 'config.json'), 'w') as f:
        json.dump({'trust': {'pinned_roots': [cert]}}, f)
    server = Server(cert)
    try:
        for _ in range(100):
            try:
                server.ask('GET', '/')
                break
            except OSError:
                time.sleep(0.2)
        (calendars if os.path.basename(args.app) == 'AzCalendar' else contacts)(args, server)
        dav.say('DAV_APP_LIVE ok')
    finally:
        dav.stop(servers)


if __name__ == '__main__':
    main()
