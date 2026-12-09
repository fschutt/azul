#!/usr/bin/env python3
"""kev_ref.py <mails.jsonl> <rules.json> <onnx-model-dir> <merged-dir> <n> <out.json>: the reference numbers of Kev for the candle runtime.

For the first <n> mails (each with the five rules as five questions, one packed sequence) it writes the ids and the scores of every
option end from two independent implementations:
  onnx   the published graph (onnx-community/kev-0.6b-ONNX, 4-bit weights) on onnxruntime, the number the owner asked parity with
  torch  Hugging Face Qwen3Model with the merged fp32 weights of kev_convert.py, the block-causal mask and the positions of the
         original training code (model.py of the Kev repository), and the pointer head applied by hand: no quantization at all
`torch_raw` is the head's score before the temperature, `torch` after it.
"""
import json, math, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
import torch
import kev_lib

Q, DECIDE = kev_lib.DELIM["question"], kev_lib.DELIM["decide"]


def layout(ids):
    """The segment and the position of every token, from the delimiters, as the published graph derives them."""
    state_len = ids.index(Q) if Q in ids else len(ids)
    seg, pos, s, start = [], [], 0, 0
    for i, t in enumerate(ids):
        if t == Q:
            s += 1
            start = i
        seg.append(s)
        pos.append(i if s == 0 else state_len + i - start)
    return seg, pos


def mask(seg, dtype=torch.float32):
    L = len(seg)
    s = torch.tensor(seg)
    causal = torch.tril(torch.ones(L, L, dtype=torch.bool))
    same = (s[None, :] == s[:, None]) | (s[None, :] == 0)
    allow = (causal & same) | torch.eye(L, dtype=torch.bool)
    return torch.zeros(L, L, dtype=dtype).masked_fill(~allow, torch.finfo(dtype).min)[None, None]


def main(mails_path, rules_path, onnx_dir, merged_dir, n, out):
    from transformers import Qwen3Model
    mails = [json.loads(l) for l in open(mails_path)][: int(n)]
    rules = json.load(open(rules_path))["rules"]
    questions = [rules[k]["question"] for k in rules]
    k = kev_lib.Kev(onnx_dir, "q4", 4)
    model = Qwen3Model.from_pretrained(merged_dir, attn_implementation="eager")
    model.eval()
    head = torch.load(os.path.join(merged_dir, "head.pt"), weights_only=True)
    temperature, scale = float(head["temperature"]), float(head["scale"])
    prompts = []
    for i, m in enumerate(mails):
        state = f"From: {m['from_name']} <{m['from_addr']}>\nSubject: {m['subject']}\n\n{m['body']}"
        ids, groups = k.layout(state, questions)
        onnx = k.logits(ids)
        seg, pos = layout(ids)
        with torch.no_grad():
            h = model(input_ids=torch.tensor([ids]), position_ids=torch.tensor([pos]), attention_mask=mask(seg)).last_hidden_state[0].float()
            raw = []
            for g in groups:
                assert ids[g[1] + 1] == DECIDE, "the <decide> token does not follow the second option"
                q = head["q.weight"] @ h[g[1] + 1] + head["q.bias"]
                z = [float((head["k.weight"] @ h[e] + head["k.bias"]) @ q) * scale for e in g]
                raw.append(z)
        prompts.append(dict(name=f"mail{i}", state=state, questions=questions, ids=ids, groups=groups,
                            onnx=[[float(onnx[e]) for e in g] for g in groups], torch_raw=raw, torch=[[z / temperature for z in r] for r in raw]))
        if i % 10 == 0:
            print("reference", i, "of", len(mails), "tokens", len(ids), flush=True)
    json.dump(dict(temperature=temperature, scale=scale, prompts=prompts), open(out, "w"))

    def diff(a, b):
        d = [abs(x - y) for p in prompts for ra, rb in zip(p[a], p[b]) for x, y in zip(ra, rb)]
        return dict(max=round(max(d), 5), mean=round(sum(d) / len(d), 6), over_0_05=sum(x > 0.05 for x in d), n=len(d))
    print(json.dumps(dict(onnx_vs_torch_raw=diff("onnx", "torch_raw"), onnx_vs_torch_with_temperature=diff("onnx", "torch"), temperature=temperature)))


if __name__ == "__main__":
    main(*sys.argv[1:7])
