#!/usr/bin/env python3
"""kev_cmp.py scores <ref.json> <cand.json> <label> | auc <mails.jsonl> <rules.json> <cand-probs.json> <onnx-eval.json> <label>

scores: the logits of the candle runtime against the references of kev_ref.py. Exit 1 when the tokenization differs or the logits are
        further than 0.05 from onnxruntime on any option.
fp32:   what a file costs: the candle logits against the merged model in float32 (printed, no bar).
exact:  the logits of the candle runtime against a float64 run of the same weights, next to the float32 run of Hugging Face (see exact()).
auc:    the AUC per rule of the candle runtime on the synthetic mails against the numbers of the onnxruntime run (mail_eval.py), to the
        third digit. Exit 1 when one rule differs.
"""
import json, math, sys


def auc(pos, neg):
    if not pos or not neg:
        return None
    return sum((p > n) + 0.5 * (p == n) for p in pos for n in neg) / (len(pos) * len(neg))


def p_yes(no, yes):
    m = max(no, yes)
    a, b = math.exp(no - m), math.exp(yes - m)
    return b / (a + b)


def scores(ref_path, cand_path, label):
    ref = json.load(open(ref_path))
    cand = json.load(open(cand_path))
    by_name = {p["name"]: p for p in ref["prompts"]}
    bad_ids = [r["name"] for r in cand["results"] if not (r["ids_equal"] and r["groups_equal"])]
    out = dict(label=label, prompts=len(cand["results"]), tokenization_differs=bad_ids, load_s=round(cand["load_s"], 2), peak_mb=cand["peak_mb"],
               seconds_per_prompt=round(sum(r["seconds"] for r in cand["results"]) / len(cand["results"]), 3), temperature=cand["temperature"])
    ok = not bad_ids
    for kind in ("onnx", "torch", "torch_raw"):
        d, flips, pd = [], 0, []
        for r in cand["results"]:
            theirs = by_name[r["name"]][kind]
            mine = r["raw"] if kind == "torch_raw" else r["z"]
            for a, b in zip(mine, theirs):
                d += [abs(a[0] - b[0]), abs(a[1] - b[1])]
                pa, pb = p_yes(*a), p_yes(*b)
                pd.append(abs(pa - pb))
                flips += (pa >= 0.5) != (pb >= 0.5)
        out[f"vs_{kind}"] = dict(max=round(max(d), 5), mean=round(sum(d) / len(d), 6), over_0_05=sum(x > 0.05 for x in d), n=len(d), p_yes_max=round(max(pd), 5), decision_flips=flips)
    if out["vs_onnx"]["max"] > 0.05:
        ok = False
    print(json.dumps(out))
    sys.exit(0 if ok else 1)


def exact(ref_path, cand_path, label, max_bar=1e-3, mean_bar=1e-4):
    """The candle forward pass against a float64 run of the SAME weights (the f16 file's matrices, the rotary tables in float64): what is
    left is the error of float32 arithmetic. Hugging Face's float32 run is printed next to it (it has an error of its own, and a
    different order of sums). Bars, set before the first run that could meet them: no score further than `max_bar` from the float64
    number, a mean under `mean_bar`, and no decision that flips. The f16 rounding of the weights moves a score by about 0.04, so the
    bars are 40 and 400 times smaller than the effect of the file format."""
    ref = json.load(open(ref_path))
    cand = json.load(open(cand_path))
    by_name = {p["name"]: p for p in ref["prompts"]}
    bad_ids = [r["name"] for r in cand["results"] if not (r["ids_equal"] and r["groups_equal"])]
    errs = {"candle_vs_f64": [], "torch_f32_vs_f64": [], "candle_vs_torch_f32": []}
    flips = {k: 0 for k in errs}
    for r in cand["results"]:
        p = by_name[r["name"]]
        for kind, ours, theirs in (("candle_vs_f64", r["raw"], p["torch_f64w_raw"]), ("torch_f32_vs_f64", p["torch_f16w_raw"], p["torch_f64w_raw"]),
                                   ("candle_vs_torch_f32", r["raw"], p["torch_f16w_raw"])):
            for a, b in zip(ours, theirs):
                errs[kind] += [abs(a[0] - b[0]), abs(a[1] - b[1])]
                flips[kind] += (p_yes(*a) >= 0.5) != (p_yes(*b) >= 0.5)
    out = dict(label=label, prompts=len(cand["results"]), tokenization_differs=bad_ids, max_bar=max_bar, mean_bar=mean_bar)
    for kind, d in errs.items():
        out[kind] = dict(max=round(max(d), 7), mean=round(sum(d) / len(d), 8), n=len(d), decision_flips=flips[kind])
    c = out["candle_vs_f64"]
    out["ok"] = bool(not bad_ids and c["max"] <= max_bar and c["mean"] <= mean_bar and c["decision_flips"] == 0)
    print(json.dumps(out))
    sys.exit(0 if out["ok"] else 1)


def against_fp32(ref_path, cand_path, label):
    """What a file costs in accuracy: the candle logits against the merged model in float32 (`torch_raw`, float32 weights, float32 arithmetic).
    Printed, no bar: which file ships is a decision, this gives it the numbers."""
    ref = json.load(open(ref_path))
    cand = json.load(open(cand_path))
    by_name = {p["name"]: p for p in ref["prompts"]}
    d, flips = [], 0
    for r in cand["results"]:
        for a, b in zip(r["raw"], by_name[r["name"]]["torch_raw"]):
            d += [abs(a[0] - b[0]), abs(a[1] - b[1])]
            flips += (p_yes(*a) >= 0.5) != (p_yes(*b) >= 0.5)
    d.sort()
    print(json.dumps(dict(label=label, prompts=len(cand["results"]), n=len(d), max=round(d[-1], 5), mean=round(sum(d) / len(d), 6), median=round(d[len(d) // 2], 6),
                          decision_flips=flips, seconds_per_prompt=round(sum(r["seconds"] for r in cand["results"]) / len(cand["results"]), 3), peak_mb=cand["peak_mb"])))


def aucs(mails_path, rules_path, cand_path, onnx_path, label):
    mails = [json.loads(l) for l in open(mails_path)]
    names = list(json.load(open(rules_path))["rules"])
    cand = json.load(open(cand_path))
    onnx = json.load(open(onnx_path))
    n = cand["mails"]
    res, ok = dict(label=label, mails=n, seconds_per_mail=round(cand["seconds_per_mail"], 3), load_s=round(cand["load_s"], 2), peak_mb=cand["peak_mb"], rules={}), True
    for name in names:
        gold = [name in m["labels"] for m in mails[:n]]
        p = [0.5 if x is None else x for x in cand["probs"][name]]
        mine = auc([x for x, g in zip(p, gold) if g], [x for x, g in zip(p, gold) if not g])
        theirs = onnx["rules"][name]["model_auc"] if n == len(mails) else auc(
            [x for x, g in zip(onnx["probs"][name][:n], gold) if g], [x for x, g in zip(onnx["probs"][name][:n], gold) if not g])
        d = max(abs(a - b) for a, b in zip(p, onnx["probs"][name][:n]))
        same = round(mine, 3) == round(theirs, 3)
        ok &= same
        res["rules"][name] = dict(candle_auc=round(mine, 4), onnx_auc=round(theirs, 4), equal_to_3_digits=same, max_p_diff_to_onnx=round(d, 4))
    print(json.dumps(res))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    if sys.argv[1] == "scores":
        scores(*sys.argv[2:5])
    elif sys.argv[1] == "exact":
        exact(*sys.argv[2:5])
    elif sys.argv[1] == "fp32":
        against_fp32(*sys.argv[2:5])
    else:
        aucs(*sys.argv[2:7])
