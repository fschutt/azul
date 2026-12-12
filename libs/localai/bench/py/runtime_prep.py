#!/usr/bin/env python3
"""runtime_prep.py kev <kev-model-dir> <variant> <out.json> | qwen <tokenizer.json> <out.json>

kev:  builds three Kev cases (state of about 100, 300 and 384 tokens, five questions), runs onnxruntime (CPU, 4 threads)
      on them and writes ids, groups, p(yes) and the onnxruntime timing: the Rust benches read the same file.
qwen: builds a ChatML prompt of about 300 tokens (a synthetic mail and a yes/no question) and writes its token ids.
"""
import json, os, resource, statistics, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

MAIL = ("From: Dana Ruiz <dana.ruiz@example.org>\nSubject: Re: the launch plan\n\nHi Alex,\n\ncould you send me the files for the launch plan by Thursday? "
        "Let me know if that works for you. I also looked at the budget again and the numbers for the Berlin trip are still open, so please check the hotel invoice "
        "and tell me which of the two offers you prefer. The meeting with the printer is on Tuesday at 14:00 and the team offsite needs a decision this week. ")
QUESTIONS = ["Is this email an invoice, a bill, a receipt or a payment reminder?", "Is this email a newsletter or a marketing mailing sent to many people?",
             "Does the sender expect the recipient to write back?", "Does this email invite the recipient to a meeting or a call, or ask to arrange one?",
             "Is this email a personal message written by a real person to the recipient?"]

def kev(model_dir, variant, out):
    import kev_lib
    t = time.time(); k = kev_lib.Kev(model_dir, variant, 4); load = time.time() - t
    cases = []
    for want in (100, 300, 384):
        text = MAIL
        while len(k.enc(text)) < want: text += MAIL
        ids_state = k.enc(text)[:want]
        state = k.tok.decode(ids_state)
        ids, groups = k.layout(state, QUESTIONS)
        k.logits(ids)
        times = []
        for _ in range(5):
            t = time.time(); lg = k.logits(ids); times.append(time.time() - t)
        p = []
        import math
        for g in groups:
            a, b = float(lg[g[0]]), float(lg[g[1]]); m = max(a, b)
            p.append(math.exp(b - m) / (math.exp(a - m) + math.exp(b - m)))
        cases.append(dict(name=f"state{want}", tokens=len(ids), input_ids=ids, groups=groups, ort_p=p, ort_ms_median=round(statistics.median(times) * 1000, 1), ort_ms_all=[round(x * 1000, 1) for x in times]))
    json.dump(dict(model=model_dir, variant=variant, ort_load_s=round(load, 2), ort_peak_rss_mb=round(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024), cases=cases), open(out, "w"))
    for c in cases: print(c["name"], c["tokens"], "tokens: onnxruntime", c["ort_ms_median"], "ms, p(yes)", [round(x, 3) for x in c["ort_p"]])
    print("onnxruntime load", round(load, 2), "s, peak RSS", round(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024), "MB")

def qwen(tok_path, out):
    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(tok_path)
    import llm_lib
    body = MAIL
    while len(tok.encode(body).ids) < 230: body += MAIL
    prompt = llm_lib.Llama.chatml("You sort email. Answer with one word: yes or no.", f"Email:\n{body}\n\nQuestion: {QUESTIONS[2]}\nAnswer yes or no.")
    ids = tok.encode(prompt, add_special_tokens=False).ids
    json.dump(dict(prompt=prompt, input_ids=ids), open(out, "w"))
    print("qwen prompt tokens:", len(ids))

if sys.argv[1] == "kev": kev(sys.argv[2], sys.argv[3], sys.argv[4])
else: qwen(sys.argv[2], sys.argv[3])
