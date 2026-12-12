#!/usr/bin/env python3
"""cmp_forced.py <llama ref.json> <candle forced.json> [tie_nats]: the candle runtime and llama.cpp on the same tokens.

llama.cpp wrote a text greedily (the reference, with the five best log probabilities of every step). The candle runtime read the same prompt and then
the same tokens one by one (teacher forcing) and said at every step what it would write next. So the two are compared at every position on the
same input, and a difference early in a text cannot spread.

At a step where candle would write another token than llama.cpp did, llama.cpp's own numbers say whether that is a tie: if llama.cpp gives
the token candle prefers a log probability within `tie_nats` (default 0.25) of the token it chose, the two are the same model within noise (llama.cpp
keeps the K and V caches in f16, candle in f32). Anything further apart is a difference. Exit 1 when there is one.
"""
import json, math, sys

END = {151645, 151643}
ref = json.load(open(sys.argv[1], encoding="utf-8"))
mine = json.load(open(sys.argv[2], encoding="utf-8"))
tie = float(sys.argv[3]) if len(sys.argv) > 3 else 0.25
by = {r["name"]: r for r in ref["results"]}

steps = agree = ties = hard = 0
diffs, first_diff_hard = [], []
for r in mine["results"]:
    probs = by[r["name"]].get("probs") or []
    given = r["given"]
    for t, st in enumerate(r["steps"]):
        if t >= len(probs):
            break
        lp_ref = {x["id"]: x["logprob"] for x in (probs[t].get("top_logprobs") or [])}
        chosen = given[t]
        lp_chosen_ref = probs[t].get("logprob", lp_ref.get(chosen))
        cand_top = st["top"][0][0]
        steps += 1
        if lp_chosen_ref is not None and math.isfinite(lp_chosen_ref) and math.isfinite(st["given"]):
            diffs.append(abs(st["given"] - lp_chosen_ref))
        if cand_top == chosen:
            agree += 1
            continue
        # candle prefers another token: how does llama.cpp itself rate the two?
        other = lp_ref.get(cand_top)
        gap = (lp_chosen_ref - other) if (other is not None and lp_chosen_ref is not None) else float("inf")
        if gap <= tie:
            ties += 1
        else:
            hard += 1
            llama_top = [(x["id"], round(x["logprob"], 2)) for x in (probs[t].get("top_logprobs") or [])[:3]]
            candle_top = [(i, round(v, 2)) for i, v in st["top"][:3]]
            first_diff_hard.append((r["name"], t, chosen, cand_top, round(gap, 3) if math.isfinite(gap) else "not in llama's top 5", "llama", llama_top, "candle", candle_top))
diffs.sort()
def q(p):
    return round(diffs[min(len(diffs) - 1, int(p * len(diffs)))], 4) if diffs else None
print(f"FORCED {mine['model'].split('/')[-1]}: {steps} positions, candle's best token = llama.cpp's choice at {agree} ({100 * agree / max(steps, 1):.2f} %), "
      f"{ties} other disagreements are ties (within {tie} nats in llama.cpp's own numbers), {hard} differ")
print(f"FORCED log probability of llama.cpp's token, |candle - llama.cpp|: median {q(0.5)}, p99 {q(0.99)}, max {q(1.0)}")
for h in first_diff_hard[:12]:
    print("   differs:", h)
sys.exit(1 if hard else 0)
