#!/usr/bin/env python3
"""cmp_truth.py <llama-ref.json> <candle-forced.json> <torch-truth.json> [tie_nats]

llama.cpp and the candle runtime, each against the fp32 forward pass of the same weights (gguf_torch_ref.py), on the tokens llama.cpp wrote.
Both runtimes round differently from fp32 (activations in 8 bits, caches in f16 or not): the question is which of them is closer to
what the weights say. Exit 1 when the candle runtime is clearly further from the truth than llama.cpp is.
"""
import json, math, sys

ref = {r["name"]: r for r in json.load(open(sys.argv[1], encoding="utf-8"))["results"]}
cand = {r["name"]: r for r in json.load(open(sys.argv[2], encoding="utf-8"))["results"]}
truth = {r["name"]: r for r in json.load(open(sys.argv[3], encoding="utf-8"))["results"]}
tie = float(sys.argv[4]) if len(sys.argv) > 4 else 0.25


def llama_steps(r):
    out = []
    for p in r.get("probs") or []:
        top = sorted(((x["id"], x["logprob"]) for x in (p.get("top_logprobs") or [])), key=lambda x: -x[1])
        out.append({"top": [list(x) for x in top], "given": p.get("logprob")})
    return out


def judge(label, steps_of):
    n = agree = ties = hard = 0
    d, worst = [], []
    for name, tr in truth.items():
        mine = steps_of(name)
        for t, (a, b) in enumerate(zip(mine, tr["steps"])):
            if not a["top"] or a["given"] is None or not math.isfinite(a["given"]):
                continue
            n += 1
            d.append(abs(a["given"] - b["given"]))
            mine_top, truth_top = a["top"][0][0], b["top"][0][0]
            if mine_top == truth_top:
                agree += 1
                continue
            lp = {i: v for i, v in b["top"]}
            gap = b["top"][0][1] - lp[mine_top] if mine_top in lp else float("inf")
            if gap <= tie:
                ties += 1
            else:
                hard += 1
                worst.append((name, t, truth_top, mine_top, round(gap, 3) if math.isfinite(gap) else "outside the truth's top 5"))
    d.sort()
    q = lambda p: round(d[min(len(d) - 1, int(p * len(d)))], 4)
    print(f"TRUTH {label}: {n} positions, same best token as the weights at {agree} ({100 * agree / n:.2f} %), {ties} ties (within {tie} nats of the weights' own numbers), "
          f"{hard} differ; |log probability - weights|: mean {sum(d) / len(d):.4f} median {q(0.5)} p90 {q(0.9)} p99 {q(0.99)} max {q(1.0)}")
    for w in worst[:8]:
        print("    differs:", w)
    return sum(d) / len(d), hard


m_llama, h_llama = judge("llama.cpp ", lambda name: llama_steps(ref[name]))
m_candle, h_candle = judge("candle    ", lambda name: cand[name]["steps"])
print(f"TRUTH verdict: mean distance to the weights: llama.cpp {m_llama:.4f}, candle {m_candle:.4f}; hard disagreements: llama.cpp {h_llama}, candle {h_candle}")
sys.exit(1 if (m_candle > 1.5 * m_llama + 0.01 or h_candle > 2 * h_llama + 3) else 0)
