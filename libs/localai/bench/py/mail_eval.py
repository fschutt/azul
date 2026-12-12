#!/usr/bin/env python3
"""mail_eval.py: accuracy of the mail sorting on the synthetic set, per rule: words alone, model alone, the cascade.

  mail_eval.py --mails data/mail_synth.jsonl --rules data/mail_rules.json --engine kev --model-dir D --out out.json
  mail_eval.py ... --engine llama --server BIN --gguf FILE --out out.json
Reads every number it reports from what it computed; nothing is hand-edited.
"""
import argparse, json, re, sys, time

def lexicon(rule_name, rule, m):
    """The deterministic stage: 'yes', 'no' or 'ask' (the model decides). Same shape as the planned Rust stage."""
    h = m["headers"]; subj = m["subject"].lower(); text = (m["subject"] + "\n" + m["body"]).lower()
    automated = h["auto_submitted"] or h["list_unsubscribe"] or h["list_id"] or m["from_addr"].split("@")[0] in ("noreply", "billing", "news", "calendar")
    words = [w for w in rule.get("words", []) if w in text]
    if rule_name == "invoice":
        if any(w in subj for w in rule["subject_yes"]) and re.search(r"\d", m["body"]): return "yes"
        return "ask" if words else "no"
    if rule_name == "newsletter":
        if h["list_unsubscribe"] or h["list_id"]: return "yes"
        return "ask" if words else "no"
    if rule_name == "needs_reply":
        if automated: return "no"
        return "ask" if words else "no"
    if rule_name == "meeting":
        if h["calendar_part"] or any(subj.startswith(w) for w in rule["subject_yes"]): return "yes"
        return "ask" if words else "no"
    if rule_name == "personal":
        return "no" if automated else "ask"
    return "ask"

def auc(pos, neg):
    if not pos or not neg: return None
    s = sum((p > n) + 0.5 * (p == n) for p in pos for n in neg)
    return s / (len(pos) * len(neg))

def prf(pred, gold):
    tp = sum(p and g for p, g in zip(pred, gold)); fp = sum(p and not g for p, g in zip(pred, gold)); fn = sum((not p) and g for p, g in zip(pred, gold))
    pr = tp / (tp + fp) if tp + fp else 0.0; rc = tp / (tp + fn) if tp + fn else 0.0
    return dict(precision=round(pr, 3), recall=round(rc, 3), f1=round(2 * pr * rc / (pr + rc), 3) if pr + rc else 0.0, tp=tp, fp=fp, fn=fn)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mails"); ap.add_argument("--rules"); ap.add_argument("--engine", choices=["kev", "llama", "none"], default="none")
    ap.add_argument("--model-dir"); ap.add_argument("--variant", default="q4"); ap.add_argument("--server"); ap.add_argument("--gguf")
    ap.add_argument("--threads", type=int, default=4); ap.add_argument("--out"); ap.add_argument("--limit", type=int, default=0)
    a = ap.parse_args()
    mails = [json.loads(l) for l in open(a.mails)]
    if a.limit: mails = mails[: a.limit]
    rules = json.load(open(a.rules))["rules"]
    names = list(rules)
    probs = {n: [] for n in names}
    t0 = time.time(); load_s = 0.0
    if a.engine == "kev":
        sys.path.insert(0, __file__.rsplit("/", 1)[0]); import kev_lib
        tl = time.time(); k = kev_lib.Kev(a.model_dir, a.variant, a.threads); load_s = time.time() - tl; t0 = time.time()
        qs = [rules[n]["question"] for n in names]
        for m in mails:
            state = f"From: {m['from_name']} <{m['from_addr']}>\nSubject: {m['subject']}\n\n{m['body']}"
            for n, p in zip(names, k.ask(state, qs)): probs[n].append(p)
    elif a.engine == "llama":
        sys.path.insert(0, __file__.rsplit("/", 1)[0]); import llm_lib
        tl = time.time(); L = llm_lib.Llama(a.server, a.gguf, a.threads); load_s = time.time() - tl; t0 = time.time()
        for m in mails:
            prefix = f"Email:\nFrom: {m['from_name']} <{m['from_addr']}>\nSubject: {m['subject']}\n\n{m['body'][:2400]}"
            for n in names:
                p = L.yes_prob(prefix, rules[n]["question"])
                probs[n].append(0.5 if p is None else p)
        L.close()
    dt = time.time() - t0
    report = dict(engine=a.engine, model=a.gguf or a.model_dir, mails=len(mails), seconds=round(dt, 1), load_seconds=round(load_s, 1),
                  mails_per_second=round(len(mails) / dt, 3) if a.engine != "none" and dt else None, rules={})
    for n in names:
        gold = [n in m["labels"] for m in mails]
        lex = [lexicon(n, rules[n], m) for m in mails]
        r = dict(positives=sum(gold), asked_by_cascade=sum(x == "ask" for x in lex))
        lex_pred = [x == "yes" for x in lex]
        r["words_only"] = prf(lex_pred, gold)
        if a.engine != "none":
            p = probs[n]
            r["model_auc"] = auc([x for x, g in zip(p, gold) if g], [x for x, g in zip(p, gold) if not g])
            r["model_at_0.5"] = prf([x >= 0.5 for x in p], gold)
            best = max(((prf([x >= t / 20 for x in p], gold)["f1"], t / 20) for t in range(1, 20)), default=(0, 0.5))
            r["model_best_f1_threshold"] = dict(f1=best[0], threshold=best[1])
            casc = [(x == "yes") if x != "ask" else (pp >= 0.5) for x, pp in zip(lex, p)]
            r["cascade_at_0.5"] = prf(casc, gold)
            hard = [i for i, m in enumerate(mails) if m["kind"] == "hard"]
            r["hard_model_at_0.5"] = prf([p[i] >= 0.5 for i in hard], [gold[i] for i in hard])
            r["hard_cascade_at_0.5"] = prf([casc[i] for i in hard], [gold[i] for i in hard])
            de = [i for i, m in enumerate(mails) if m["lang"] == "de"]
            r["de_model_at_0.5"] = prf([p[i] >= 0.5 for i in de], [gold[i] for i in de])
            r["en_model_at_0.5"] = prf([p[i] >= 0.5 for i in range(len(mails)) if mails[i]["lang"] == "en"], [gold[i] for i in range(len(mails)) if mails[i]["lang"] == "en"])
        report["rules"][n] = r
    if a.engine != "none":
        report["probs"] = {n: [round(x, 4) for x in probs[n]] for n in names}
    json.dump(report, open(a.out, "w"), indent=1)
    print(json.dumps({k: v for k, v in report.items() if k != "probs"}, indent=1)[:6000])

main()
