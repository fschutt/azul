#!/usr/bin/env python3
"""gen_ref.py prompts <tokenizer.json> <mails.jsonl> <ami dir or ""> <out prompts.json>
   gen_ref.py llama <prompts.json> <llama-server> <model.gguf> <n_new> <out ref.json>

prompts: 20 ChatML prompts (10 summaries of synthetic mails, 10 meeting-notes requests over AMI transcript chunks; mail text when there is no AMI),
         with the ids of the reference tokenizer. The candle runtime reads the same file (`parity_gen parity`).
llama:   greedy decoding of each prompt's ids with llama.cpp (the measuring instrument): the ids it writes.
"""
import json, os, sys, glob
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

def build(tok_path, mails_path, ami_dir, out):
    from tokenizers import Tokenizer
    import llm_lib
    tok = Tokenizer.from_file(tok_path)
    mails = [json.loads(l) for l in open(mails_path, encoding="utf-8")]
    items = []
    for k in range(10):
        m = mails[k * 36 % len(mails)]
        user = f"Summarize this email in two sentences.\n\nSubject: {m['subject']}\n\n{m['body']}"
        items.append((f"mail-{k}-{m['lang']}", "You are a helpful assistant.", user))
    chunks = []
    if ami_dir and os.path.isdir(ami_dir):
        for path in sorted(glob.glob(os.path.join(ami_dir, "*.transcript.jsonl")))[:10]:
            turns = [json.loads(l) for l in open(path, encoding="utf-8") if l.strip()]
            words, text = 0, []
            for t in turns[40:]:
                line = f"{t['speaker']}: {t['text']}"
                text.append(line)
                words += len(line.split())
                if words >= 300 + 70 * len(chunks):
                    break
            chunks.append("\n".join(text))
    while len(chunks) < 10:
        j = len(chunks)
        chunks.append("\n\n".join(f"Subject: {m['subject']}\n{m['body']}" for m in mails[j * 7: j * 7 + 3 + j]))
    for k, c in enumerate(chunks):
        items.append((f"meeting-{k}", "You write accurate meeting notes from transcripts.", f"Write the decisions, action items and open questions of this meeting.\n\n{c}"))
    prompts = []
    for name, system, user in items:
        text = llm_lib.Llama.chatml(system, user)
        prompts.append(dict(name=name, text=text, ids=tok.encode(text, add_special_tokens=False).ids))
    json.dump(dict(prompts=prompts), open(out, "w", encoding="utf-8"), ensure_ascii=False)
    print("prompts:", len(prompts), "tokens:", [len(p["ids"]) for p in prompts])

def llama(prompts_path, server, gguf, n_new, out, *extra):
    import llm_lib
    prompts = json.load(open(prompts_path, encoding="utf-8"))["prompts"]
    srv = llm_lib.Llama(server, gguf, threads=4, ctx=8192, port=8086 if extra else 8085, extra=extra)
    results = []
    try:
        for p in prompts:
            body = {"prompt": p["ids"], "n_predict": int(n_new), "temperature": 0, "top_k": 1, "repeat_penalty": 1.0, "cache_prompt": False, "return_tokens": True, "n_probs": 5, "seed": 1}
            r = srv._post(body)
            toks = r.get("tokens")
            if toks is None:
                print("response keys:", sorted(r.keys()))
                raise SystemExit("llama-server returned no tokens (return_tokens)")
            results.append(dict(name=p["name"], ids=toks, content=r.get("content", ""), stop_type=r.get("stop_type"), tokens_predicted=r.get("tokens_predicted"), probs=r.get("completion_probabilities")))
    finally:
        srv.close()
    json.dump(dict(model=gguf, extra=list(extra), n_new=int(n_new), results=results), open(out, "w", encoding="utf-8"), ensure_ascii=False)
    print("llama reference:", len(results), "prompts")

if sys.argv[1] == "prompts":
    build(*sys.argv[2:6])
else:
    llama(*sys.argv[2:])
