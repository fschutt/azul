#!/usr/bin/env python3
"""corpus_eval.py prep <spam.tar.bz2> <ham.tar.bz2> <out.jsonl> <n-each> | eval <mails.jsonl> <kev-mail-probs.json>

LAI-10, the public part: the Apache SpamAssassin public corpus (https://spamassassin.apache.org/old/publiccorpus/) as real mail text.
The corpus labels mail as spam or ham, NOT as invoice, newsletter, meeting and so on, so it cannot score the five rules. What it
can say: how the rule "newsletter or marketing mailing sent to many people" ranks the spam of the corpus (mass mailings) against its
ham (mail of people and of public lists), and how often the other four rules fire on real text of 2002 to 2005. Read it as a sanity
check on real English mail, not as an accuracy.

The files are fetched on the runner, read here and never kept: the corpus says that the copyright of the text stays with the senders,
it must not be sent into a live mail system, and nothing of it is committed or published. Only counts and AUCs are printed.
"""
import email, email.policy, email.utils, json, re, sys, tarfile


def text_of(msg):
    part = msg.get_body(preferencelist=("plain", "html"))
    if part is None:
        return ""
    try:
        body = part.get_content()
    except Exception:
        return ""
    if part.get_content_type() == "text/html":
        body = re.sub(r"(?is)<(script|style).*?</\1>", " ", body)
        body = re.sub(r"<[^>]+>", " ", body)
    return re.sub(r"[ \t]+", " ", body).strip()[:4000]


def read_set(path, kind, n):
    out = []
    with tarfile.open(path, "r:bz2") as tar:
        members = sorted((m for m in tar.getmembers() if m.isfile() and not m.name.endswith("/cmds")), key=lambda m: m.name)
        for m in members:
            msg = email.message_from_bytes(tar.extractfile(m).read(), policy=email.policy.default)
            body = text_of(msg)
            if not body:
                continue
            name, addr = email.utils.parseaddr(str(msg.get("From", "")))
            out.append(dict(corpus=kind, from_name=name, from_addr=addr, subject=str(msg.get("Subject", "")), body=body))
            if len(out) >= n:
                break
    return out


def auc(pos, neg):
    if not pos or not neg:
        return None
    return sum((p > n) + 0.5 * (p == n) for p in pos for n in neg) / (len(pos) * len(neg))


def main():
    if sys.argv[1] == "prep":
        spam, ham, out, n = sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
        rows = read_set(spam, "spam", n) + read_set(ham, "ham", n)
        with open(out, "w") as f:
            for r in rows:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        print(json.dumps(dict(spam=sum(r["corpus"] == "spam" for r in rows), ham=sum(r["corpus"] == "ham" for r in rows))))
    elif sys.argv[1] == "eval":
        rows = [json.loads(l) for l in open(sys.argv[2]) if l.strip()]
        probs = json.load(open(sys.argv[3]))
        assert probs["mails"] == len(rows), (probs["mails"], len(rows))
        res = dict(mails=len(rows), seconds_per_mail=round(probs["seconds_per_mail"], 3), peak_mb=probs["peak_mb"], rules={})
        for rule, p in probs["probs"].items():
            p = [0.5 if x is None else x for x in p]
            spam = [x for x, r in zip(p, rows) if r["corpus"] == "spam"]
            ham = [x for x, r in zip(p, rows) if r["corpus"] == "ham"]
            res["rules"][rule] = dict(
                auc_spam_over_ham=round(auc(spam, ham), 4),
                fires_on_spam_at_0_5=round(sum(x >= 0.5 for x in spam) / len(spam), 3),
                fires_on_ham_at_0_5=round(sum(x >= 0.5 for x in ham) / len(ham), 3),
            )
        print(json.dumps(res, indent=1))


main()
