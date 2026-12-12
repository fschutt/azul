#!/usr/bin/env python3
"""gen_mail.py <count> <seed> <out.jsonl>: SYNTHETIC mail with labels, for the sorting evaluation and for scenario seeds.

Every name, company, address and number is invented here; no real person or message is in it. The mails are built
from phrase pools, so they are more regular than real mail: a model's accuracy on them is an UPPER bound. A share of
them (kind "hard") is built to confuse a word list: a newsletter about invoices, a personal mail that mentions a
meeting in passing, an invoice that asks for an answer, a calendar invitation sent by a machine.

Labels (several per mail): invoice, newsletter, needs_reply, meeting, personal.
Output line: {id, lang, kind, family, from_name, from_addr, subject, body, headers:{list_unsubscribe,list_id,
precedence,auto_submitted,calendar_part}, labels:[...]}.
Standard library only.
"""
import json, random, sys

EN_FIRST = ["Alex", "Maria", "Tom", "Priya", "Chris", "Dana", "Ben", "Nora", "Sam", "Lena", "Omar", "Julia"]
DE_FIRST = ["Jonas", "Anke", "Stefan", "Mia", "Lukas", "Heike", "Matthias", "Sophie", "Felix", "Greta", "Jens", "Paula"]
LAST = ["Meyer", "Keller", "Brandt", "Novak", "Lindqvist", "Okafor", "Ruiz", "Hartmann", "Weber", "Costa", "Ivanov", "Bauer"]
COMPANIES = ["Northwind Supplies", "Blue Harbor Software", "Kleinschmidt GmbH", "Alpenlicht Energie", "Tidewater Cloud", "Farbwerk Druck", "Lumen Stationery", "Rheinbogen Versicherung"]
PRODUCTS_EN = ["cloud hosting", "office chairs", "printer paper", "design software", "web domain renewal", "training course"]
PRODUCTS_DE = ["Cloud-Hosting", "Bürostühle", "Druckerpapier", "Designsoftware", "Domainverlängerung", "Schulung"]
DAYS_EN = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"]
DAYS_DE = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag"]
TIMES = ["9:30", "10:00", "11:15", "14:00", "15:30", "16:45"]
TOPICS_EN = ["the budget", "the launch plan", "the Berlin trip", "the new website", "the contract draft", "the team offsite"]
TOPICS_DE = ["das Budget", "den Launch-Plan", "die Berlin-Reise", "die neue Website", "den Vertragsentwurf", "den Team-Ausflug"]

def pick(r, xs): return xs[r.randrange(len(xs))]
def person(r, lang):
    f = pick(r, DE_FIRST if lang == "de" else EN_FIRST); l = pick(r, LAST)
    return f, f"{f} {l}", f"{f.lower()}.{l.lower()}@example.org"
def amount(r): return f"{r.randrange(12, 4800)},{r.randrange(0, 100):02d}"
def invno(r): return f"{pick(r, ['RE', 'INV', 'R'])}-{r.randrange(2024, 2027)}-{r.randrange(100, 99999)}"

SIGN_EN = ["Best regards", "Kind regards", "Thanks", "Cheers", "Regards"]
SIGN_DE = ["Viele Grüße", "Beste Grüße", "Danke und Gruß", "Schöne Grüße", "Mit freundlichen Grüßen"]
LEGAL_EN = "This message and any attachment is confidential and intended only for the addressee."
LEGAL_DE = "Diese E-Mail und ihre Anhänge sind vertraulich und nur für den Adressaten bestimmt."

def quoted(r, lang, topic):
    who = person(r, lang)[1]
    if lang == "de":
        return f"\n\nAm {pick(r, DAYS_DE)} schrieb {who}:\n> Ich habe {topic} noch einmal durchgesehen.\n> Alles Weitere besprechen wir in Ruhe."
    return f"\n\nOn {pick(r, DAYS_EN)}, {who} wrote:\n> I looked at {topic} again.\n> We can discuss the rest calmly."

def sign(r, lang, name):
    return f"\n\n{pick(r, SIGN_DE if lang == 'de' else SIGN_EN)}\n{name}"

def mk(r, i, lang, family, kind, from_name, from_addr, subject, body, labels, **headers):
    h = dict(list_unsubscribe=False, list_id=False, precedence="", auto_submitted=False, calendar_part=False)
    h.update(headers)
    return dict(id=f"m{i:04d}", lang=lang, kind=kind, family=family, from_name=from_name, from_addr=from_addr,
                subject=subject, body=body.strip(), headers=h, labels=sorted(labels))

def f_invoice(r, i, lang, hard):
    co = pick(r, COMPANIES); no = invno(r); amt = amount(r); first, name, _ = person(r, lang)
    prod = pick(r, PRODUCTS_DE if lang == "de" else PRODUCTS_EN)
    ask = hard and r.random() < 0.6
    if lang == "de":
        subj = pick(r, [f"Rechnung {no}", f"Ihre Rechnung {no} über {amt} EUR", f"Zahlungserinnerung zu {no}", f"Beleg {no}"])
        body = f"Guten Tag {first},\n\nanbei erhalten Sie die Rechnung {no} für {prod} über {amt} EUR. Der Betrag ist bis zum {r.randrange(1, 28)}.{r.randrange(1, 13)}. fällig."
        if ask: body += " Bitte bestätigen Sie uns kurz den Eingang dieser Rechnung per Antwort."
        body += f"\n\nMit freundlichen Grüßen\nBuchhaltung {co}\n{LEGAL_DE}"
    else:
        subj = pick(r, [f"Invoice {no}", f"Your invoice {no} for EUR {amt}", f"Payment reminder for {no}", f"Receipt {no}"])
        body = f"Hello {first},\n\nplease find attached invoice {no} for {prod}, EUR {amt}. Payment is due within {r.choice([7, 14, 30])} days."
        if ask: body += " Please reply to confirm that you received this invoice."
        body += f"\n\nBest regards\nAccounts, {co}\n{LEGAL_EN}"
    labels = {"invoice"} | ({"needs_reply"} if ask else set())
    return mk(r, i, lang, "invoice" + ("_ask" if ask else ""), "hard" if ask else "easy", f"{co} Buchhaltung" if lang == "de" else f"{co} Accounts",
              "billing@" + co.split()[0].lower() + ".example", subj, body, labels, auto_submitted=not ask)

def f_newsletter(r, i, lang, hard):
    co = pick(r, COMPANIES)
    about_invoice = hard and r.random() < 0.5
    about_meeting = hard and not about_invoice
    if lang == "de":
        topic = "Rechnungen schreiben: 5 Tipps" if about_invoice else ("Webinar am Dienstag: Jetzt anmelden" if about_meeting else f"Neu bei {co}: {pick(r, PRODUCTS_DE)}")
        subj = pick(r, [f"{co} Newsletter: {topic}", f"{topic}", f"Ihr Monatsüberblick von {co}"])
        body = f"Liebe Leserinnen und Leser,\n\n{topic}. Außerdem im Heft: drei Neuigkeiten, ein Interview und unsere Angebote der Woche mit 20 Prozent Rabatt.\n\nSie erhalten diese E-Mail, weil Sie sich für unseren Newsletter angemeldet haben. Abmelden: https://example.org/unsubscribe"
    else:
        topic = "Writing invoices: 5 tips" if about_invoice else ("Join our webinar on Tuesday" if about_meeting else f"New from {co}: {pick(r, PRODUCTS_EN)}")
        subj = pick(r, [f"{co} newsletter: {topic}", f"{topic}", f"Your monthly digest from {co}"])
        body = f"Dear reader,\n\n{topic}. Also in this issue: three product updates, an interview and this week's offers with 20 percent off.\n\nYou are receiving this email because you subscribed to our newsletter. Unsubscribe: https://example.org/unsubscribe"
    return mk(r, i, lang, "newsletter" + ("_invoice" if about_invoice else "_webinar" if about_meeting else ""), "hard" if hard else "easy", f"{co}", "news@" + co.split()[0].lower() + ".example",
              subj, body, {"newsletter"}, list_unsubscribe=True, list_id=r.random() < 0.7, precedence="bulk")

def f_personal(r, i, lang, hard):
    first, name, addr = person(r, lang); me = person(r, lang)[0]
    topic = pick(r, TOPICS_DE if lang == "de" else TOPICS_EN)
    ask = r.random() < 0.55
    mention = hard and r.random() < 0.6
    if lang == "de":
        subj = pick(r, [f"Kurze Frage zu {topic}", f"Re: {topic}", f"{topic}", "Gestern Abend"])
        body = f"Hallo {me},\n\n"
        if ask: body += f"kannst du mir bis {pick(r, DAYS_DE)} die Unterlagen zu {topic} schicken? Sag mir bitte kurz Bescheid, ob das klappt."
        else: body += f"danke noch mal für gestern. {topic[0].upper() + topic[1:]} sieht jetzt gut aus, da ist nichts mehr zu tun."
        if mention: body += " Die Rechnung vom Hotel habe ich übrigens zu Hause vergessen, und das Meeting letzte Woche war ziemlich lang."
        body += sign(r, lang, first)
    else:
        subj = pick(r, [f"Quick question about {topic}", f"Re: {topic}", f"{topic}", "Last night"])
        body = f"Hi {me},\n\n"
        if ask: body += f"could you send me the files for {topic} by {pick(r, DAYS_EN)}? Let me know if that works for you."
        else: body += f"thanks again for yesterday. {topic[0].upper() + topic[1:]} looks good now, nothing left to do."
        if mention: body += " By the way, I left the hotel invoice at home, and last week's meeting ran very long."
        body += sign(r, lang, first)
    if r.random() < 0.3: body += quoted(r, lang, topic)
    labels = {"personal"} | ({"needs_reply"} if ask else set())
    return mk(r, i, lang, "personal" + ("_ask" if ask else "") + ("_mention" if mention else ""), "hard" if mention else "easy", name, addr, subj, body, labels)

def f_meeting(r, i, lang, hard):
    first, name, addr = person(r, lang); me = person(r, lang)[0]
    day = pick(r, DAYS_DE if lang == "de" else DAYS_EN); t = pick(r, TIMES); topic = pick(r, TOPICS_DE if lang == "de" else TOPICS_EN)
    machine = hard and r.random() < 0.5
    if machine:
        if lang == "de":
            subj = f"Einladung: Projektbesprechung am {day}, {t}"
            body = f"{name} hat Sie zu einem Termin eingeladen.\n\nWas: Projektbesprechung\nWann: {day}, {t} Uhr\nWo: Videokonferenz\n\nAntworten: Zusagen / Absagen / Vielleicht"
        else:
            subj = f"Invitation: Project sync @ {day} {t}"
            body = f"{name} has invited you to an event.\n\nWhat: Project sync\nWhen: {day} {t}\nWhere: video call\n\nReply: Yes / No / Maybe"
        return mk(r, i, lang, "meeting_machine", "hard", name, "calendar@example.org", subj, body, {"meeting", "needs_reply"}, calendar_part=True, auto_submitted=True)
    if lang == "de":
        subj = pick(r, [f"Treffen zu {topic}?", f"Termin am {day}", f"Können wir telefonieren? ({topic})"])
        body = f"Hallo {me},\n\nhast du am {day} um {t} Zeit für ein kurzes Gespräch über {topic}? Wenn nicht, schlag mir gern einen anderen Termin vor." + sign(r, lang, first)
    else:
        subj = pick(r, [f"Meeting about {topic}?", f"Call on {day}", f"Can we talk? ({topic})"])
        body = f"Hi {me},\n\nare you free on {day} at {t} for a short call about {topic}? If not, please suggest another time." + sign(r, lang, first)
    return mk(r, i, lang, "meeting_person", "easy", name, addr, subj, body, {"meeting", "needs_reply", "personal"})

def f_notice(r, i, lang, hard):
    co = pick(r, COMPANIES)
    if lang == "de":
        subj = pick(r, ["Ihre Bestellung wurde versendet", "Neue Anmeldung in Ihrem Konto", "Ihr Paket kommt morgen"])
        body = f"Guten Tag,\n\n{subj.lower()}. Sendungsnummer {r.randrange(10**9, 10**10)}. Diese Nachricht wurde automatisch erstellt. Bitte antworten Sie nicht auf diese E-Mail.\n\n{co}"
    else:
        subj = pick(r, ["Your order has shipped", "New sign-in to your account", "Your parcel arrives tomorrow"])
        body = f"Hello,\n\n{subj.lower()}. Tracking number {r.randrange(10**9, 10**10)}. This message was created automatically. Please do not reply to this email.\n\n{co}"
    return mk(r, i, lang, "notice", "easy", co, "noreply@" + co.split()[0].lower() + ".example", subj, body, set(), auto_submitted=True)

def f_fyi(r, i, lang, hard):
    first, name, addr = person(r, lang); topic = pick(r, TOPICS_DE if lang == "de" else TOPICS_EN)
    if lang == "de":
        subj = f"FYI: Protokoll zu {topic}"
        body = f"Hallo zusammen,\n\nzur Info: das Protokoll zu {topic} liegt im Laufwerk. Es gibt keine offenen Punkte für euch." + sign(r, lang, first)
    else:
        subj = f"FYI: minutes for {topic}"
        body = f"Hi all,\n\nfor your information: the minutes for {topic} are in the drive. There are no open items for you." + sign(r, lang, first)
    return mk(r, i, lang, "fyi", "easy", name, addr, subj, body, {"personal"})

FAMILIES = [(f_invoice, 3), (f_newsletter, 3), (f_personal, 4), (f_meeting, 2), (f_notice, 2), (f_fyi, 1)]

def main():
    count, seed, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    r = random.Random(seed)
    pool = [f for f, w in FAMILIES for _ in range(w)]
    with open(out, "w") as fh:
        for i in range(count):
            lang = "de" if r.random() < 0.35 else "en"
            hard = r.random() < 0.4
            fh.write(json.dumps(pick(r, pool)(r, i, lang, hard), ensure_ascii=False) + "\n")

main()
