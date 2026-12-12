#!/usr/bin/env python3
"""meet_eval.py --meetings DIR --server BIN --gguf FILE|none --count N --out out.json

For each AMI meeting: (1) the extractive baseline (patterns for decisions, actions and open questions), (2) the model's hierarchical summary
(chunks of about 1800 words cut at turn edges, notes per chunk, one merge pass). Scored against the annotators' decisions, actions, problems and abstract
with a written rubric that is computed, not judged:
  faithfulness: numbers and capitalised words (not at a sentence start, not headings) in the summary that do not occur in the transcript;
  coverage: share of reference decisions / actions / problems whose content words are found in the summary (loose: 50 percent, strict: 70 percent);
  ROUGE-1 and ROUGE-2 F1 against the reference abstract plus decisions, actions and problems.
"""
import argparse, collections, json, os, re, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

STOP = set("a an the and or but if of to in on at for with by from as is are was were be been being it its this that these those there here we you i he she they them our your my his her their me us do does did done have has had will would can could should may might shall not no yes so then than also just very really about into over after before up down out more most some any all each both other such only own same too s t don doesn didn won isn aren weren what which who whom whose when where why how".split())
HEADINGS = {"summary", "decisions", "action", "actions", "items", "open", "questions", "none", "speaker"}

def stem(w):
    for suf in ("ing", "ed", "es", "s"):
        if w.endswith(suf) and len(w) - len(suf) >= 3: return w[: -len(suf)]
    return w

def content(text):
    return [stem(w) for w in re.findall(r"[a-z0-9']+", text.lower()) if w not in STOP and len(w) > 1]

def fmt_turn(t):
    s = t["t0_us"] // 1_000_000
    return f"[{s // 60}:{s % 60:02d}] {t['speaker']}: {t['text']}"

TURN_COST = 8  # the label of a turn (time, name, colon, line break), in words: same rule as summary.rs

def split_long(turns, max_words):
    out = []
    for t in turns:
        w = t["text"].split()
        if len(w) <= max_words:
            out.append(t); continue
        for i in range(0, len(w), max_words):
            out.append(dict(t, text=" ".join(w[i:i + max_words])))
    return out

def chunks(turns, words_per_chunk=1800):
    out, cur, n = [], [], 0
    for t in turns:
        w = len(t["text"].split())
        if cur and n + w + TURN_COST > words_per_chunk: out.append(cur); cur, n = [], 0
        cur.append(t); n += w + TURN_COST
    if cur: out.append(cur)
    return out

DEC = re.compile(r"\b(we (will|'ll|should|decided|agreed|are going to|go with)|let's|decided|agreed|the decision|we('ve| have) to)\b", re.I)
ACT = re.compile(r"\b(i('ll| will)|you('ll| will)|will (do|send|work|look|take|make|check)|by (monday|tuesday|wednesday|thursday|friday|tomorrow|next|the end)|action|to do|take care of|look into|work on|going to (do|send|write|make))\b", re.I)
OPEN = re.compile(r"(\?\s*$|not sure|we need to (find|decide|check|figure)|open question|don't know|unclear|haven't decided|still have to)", re.I)

def extractive(turns, cap=3):
    out = collections.defaultdict(list)
    for t in turns:
        text = t["text"]
        if len(text.split()) < 6: continue
        for k, rx in (("Decisions", DEC), ("Action items", ACT), ("Open questions", OPEN)):
            if rx.search(text) and len(out[k]) < cap: out[k].append(f"{t['speaker']}: " + " ".join(text.split()[:35]))
    return "Summary: (no summary: the baseline only picks sentences)\n" + "\n".join(f"{k}:\n" + "\n".join("- " + x for x in out[k]) for k in ("Decisions", "Action items", "Open questions"))

def invented(summary, transcript_text):
    vocab = set(re.findall(r"[a-z0-9']+", transcript_text.lower()))
    nums = set(re.findall(r"\d[\d.,]*", transcript_text))
    bad_num = [n for n in re.findall(r"\d[\d.,]*", summary) if n.strip(".,") not in {x.strip(".,") for x in nums}]
    bad_names = []
    for line in summary.splitlines():
        words = re.findall(r"[A-Za-z][A-Za-z'-]*", line)
        for i, w in enumerate(words):
            if i == 0 or not w[0].isupper() or w.lower() in HEADINGS or w in ("I", "A", "B", "C", "D"): continue
            if w.lower() not in vocab: bad_names.append(w)
    return bad_num, bad_names

def coverage(ref_items, summary):
    s = set(content(summary)); loose = strict = 0
    for item in ref_items:
        c = content(item)
        if not c: continue
        r = sum(w in s for w in c) / len(c)
        loose += r >= 0.5; strict += r >= 0.7
    n = len(ref_items)
    return dict(n=n, loose=round(loose / n, 3) if n else None, strict=round(strict / n, 3) if n else None)

def rouge(ref, hyp, n):
    def grams(t): w = re.findall(r"[a-z0-9']+", t.lower()); return collections.Counter(tuple(w[i:i + n]) for i in range(len(w) - n + 1))
    r, h = grams(ref), grams(hyp); ov = sum((r & h).values())
    if not ov: return 0.0
    p, rc = ov / sum(h.values()), ov / sum(r.values()); return round(2 * p * rc / (p + rc), 4)

def score(summary, transcript_text, ref):
    bad_num, bad_names = invented(summary, transcript_text)
    refall = " ".join(ref.get("abstract", []) + ref.get("decisions", []) + ref.get("actions", []) + ref.get("problems", []))
    return dict(words=len(summary.split()), invented_numbers=len(bad_num), invented_names=len(bad_names), invented_examples=(bad_num + bad_names)[:6],
                decisions=coverage(ref.get("decisions", []), summary), actions=coverage(ref.get("actions", []), summary), problems=coverage(ref.get("problems", []), summary),
                rouge1=rouge(refall, summary, 1), rouge2=rouge(refall, summary, 2))

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("--meetings"); ap.add_argument("--server"); ap.add_argument("--gguf"); ap.add_argument("--count", type=int, default=12)
    ap.add_argument("--out"); ap.add_argument("--prompts", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "prompts")); a = ap.parse_args()
    ids = json.load(open(f"{a.meetings}/picked.json"))[: a.count]
    chunk_p = open(f"{a.prompts}/chunk_notes.txt").read(); merge_p = open(f"{a.prompts}/merge_notes.txt").read()
    L = None
    if a.gguf != "none":
        import llm_lib; L = llm_lib.Llama(a.server, a.gguf, 4, 8192)
    sysmsg = "You write accurate meeting notes from transcripts."
    res = dict(model=a.gguf, meetings={})
    for mid in ids:
        turns = [json.loads(l) for l in open(f"{a.meetings}/{mid}.transcript.jsonl")]
        ref = json.load(open(f"{a.meetings}/{mid}.ref.json"))
        full = "\n".join(fmt_turn(t) for t in turns)
        row = dict(transcript_words=len(full.split()), reference_counts={k: len(v) for k, v in ref.items()})
        ext = extractive(turns); row["extractive"] = dict(text=ext, **score(ext, full, ref))
        if L:
            t0 = time.time(); notes = []; cs = chunks(split_long(turns, 900)); toks = 0
            try:
                for i, c in enumerate(cs, 1):
                    txt, tm, _ = L.generate(sysmsg, chunk_p.format(i=i, n=len(cs), text="\n".join(fmt_turn(t) for t in c)), 350)
                    notes.append(f"Part {i}:\n{txt}"); toks += tm.get("prompt_n", 0) + tm.get("predicted_n", 0)
                final, tm, _ = L.generate(sysmsg, merge_p.format(notes="\n\n".join(notes)), 450)
                row["model"] = dict(text=final, notes=notes, chunks=len(cs), seconds=round(time.time() - t0, 1), **score(final, full, ref))
            except Exception as e:  # one failed meeting is a result, not the end of the run
                row["model_error"] = f"{type(e).__name__}: {e}"; print(mid, "FAILED", row["model_error"], flush=True)
        res["meetings"][mid] = row
        json.dump(res, open(a.out, "w"), indent=1)
        print(mid, {k: (row[k]["seconds"] if k == "model" else None) for k in row if k == "model"}, flush=True)
    for kind in ("extractive", "model"):
        rows = [r[kind] for r in res["meetings"].values() if kind in r]
        if not rows: continue
        avg = lambda f: round(sum(f(r) for r in rows) / len(rows), 3)
        res[f"mean_{kind}"] = dict(words=avg(lambda r: r["words"]), invented_numbers=avg(lambda r: r["invented_numbers"]), invented_names=avg(lambda r: r["invented_names"]),
            decisions_loose=avg(lambda r: r["decisions"]["loose"] or 0), actions_loose=avg(lambda r: r["actions"]["loose"] or 0), problems_loose=avg(lambda r: r["problems"]["loose"] or 0),
            decisions_strict=avg(lambda r: r["decisions"]["strict"] or 0), actions_strict=avg(lambda r: r["actions"]["strict"] or 0), rouge1=avg(lambda r: r["rouge1"]), rouge2=avg(lambda r: r["rouge2"]),
            seconds=avg(lambda r: r.get("seconds", 0)))
    json.dump(res, open(a.out, "w"), indent=1)
    print(json.dumps({k: v for k, v in res.items() if k.startswith("mean")}, indent=1))
    if L: L.close()

main()
