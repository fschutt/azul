#!/usr/bin/env python3
"""meet_prep.py <ami_public_manual_1.6.2.zip> <count> <out-dir>: transcripts and reference summaries of AMI meetings.

The AMI Meeting Corpus and its annotations are CC BY 4.0 (https://groups.inf.ed.ac.uk/ami/corpus/license.shtml).
Per meeting: <id>.transcript.jsonl ({t0_us, t1_us, speaker, text}: the four speakers' words merged by time, turns split
at a speaker change or a pause over 2 s, fillers removed) and <id>.ref.json (the annotator's abstract, decisions, actions, problems).
Meetings are picked by a fixed rule (every k-th meeting with an abstractive annotation and 3500 to 9000 words), so the set is reproducible.
"""
import json, os, re, sys, zipfile
import xml.etree.ElementTree as ET

FILLERS = {"uh", "um", "mm", "hmm", "uh-huh", "mm-hmm", "mmm", "erm", "huh", "ah", "oh"}

def words_of(z, mid):
    out = []
    for sp in "ABCD":
        name = f"words/{mid}.{sp}.words.xml"
        if name not in z.namelist():
            continue
        root = ET.fromstring(z.read(name))
        for w in root.iter():
            if w.tag.endswith("}w") or w.tag == "w":
                t = (w.text or "").strip()
                if not t or w.get("starttime") is None:
                    continue
                out.append((float(w.get("starttime")), float(w.get("endtime") or w.get("starttime")), sp, t, w.get("punc") == "true"))
    out.sort(key=lambda x: (x[0], x[1]))
    return out

def turns(ws):
    res = []
    for st, en, sp, t, punc in ws:
        if t.lower() in FILLERS:
            continue
        if res and res[-1]["speaker"] == sp and st - res[-1]["_end"] < 2.0:
            res[-1]["text"] += ("" if punc else " ") + t; res[-1]["_end"] = max(res[-1]["_end"], en)
        else:
            res.append(dict(speaker=sp, text=t, _start=st, _end=en))
    return [dict(t0_us=int(r["_start"] * 1e6), t1_us=int(r["_end"] * 1e6), speaker=f"Speaker {r['speaker']}", text=r["text"].strip()) for r in res if r["text"].strip()]

def ref_of(z, mid):
    root = ET.fromstring(z.read(f"abstractive/{mid}.abssumm.xml"))
    ref = {}
    for el in root:
        kind = el.tag.split("}")[-1]
        ref.setdefault(kind, []).extend((s.text or "").strip() for s in el if (s.text or "").strip())
    return ref

def main():
    zpath, count, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    os.makedirs(out, exist_ok=True)
    z = zipfile.ZipFile(zpath)
    ids = sorted(n.split("/")[1].split(".")[0] for n in z.namelist() if n.startswith("abstractive/") and n.endswith(".abssumm.xml"))
    ok = []
    for mid in ids:
        ws = [w for w in words_of(z, mid) if not w[4]]
        if 3500 <= len(ws) <= 9000:
            ok.append((mid, len(ws)))
    stride = max(1, len(ok) // count)
    picked = ok[::stride][:count]
    for mid, n in picked:
        ts = turns(words_of(z, mid))
        with open(f"{out}/{mid}.transcript.jsonl", "w") as f:
            for t in ts: f.write(json.dumps(t) + "\n")
        json.dump(ref_of(z, mid), open(f"{out}/{mid}.ref.json", "w"), indent=1)
        print(mid, "words", n, "turns", len(ts))
    json.dump([m for m, _ in picked], open(f"{out}/picked.json", "w"))

main()
