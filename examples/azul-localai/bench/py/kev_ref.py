#!/usr/bin/env python3
"""kev_ref.py <mails.jsonl> <rules.json> <onnx-model-dir> <merged-dir> <n> <out.json>: the reference numbers of Kev for the candle runtime.

For the first <n> mails (each with the five rules as five questions, one packed sequence) it writes the ids and the scores of every
option end from two independent implementations:
  onnx   the published graph (onnx-community/kev-0.6b-ONNX, 4-bit weights) on onnxruntime, the number the owner asked parity with
  torch  Hugging Face Qwen3Model with the merged fp32 weights of kev_convert.py, the block-causal mask and the positions of the
         original training code (model.py of the Kev repository), and the pointer head applied by hand: no quantization at all
`torch_raw` is the head's score before the temperature, `torch` after it.
With the argument `f64` it also runs the f16-rounded weights in float64, rotary tables included: `torch_f64w_raw`, the number that
float32 arithmetic has to be measured against (what the arithmetic of Hugging Face and of the candle runtime each get wrong).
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


def load_f32(merged_dir):
    """The merged model with its weights as float32. The config of the base model says `torch_dtype: bfloat16`, and newer versions of
    transformers load a checkpoint in the dtype of its config: the merged float32 matrices would become bfloat16 (relative error 2e-3) and
    the whole 'reference' would compute in bfloat16. So the dtype is asked for, and checked."""
    from transformers import Qwen3Model
    last = None
    for kwargs in ({"dtype": torch.float32}, {"torch_dtype": torch.float32}):
        model = Qwen3Model.from_pretrained(merged_dir, attn_implementation="eager", **kwargs)
        kinds = {str(p.dtype) for p in model.parameters()}
        if kinds == {"torch.float32"}:
            return model
        last = kinds
    raise SystemExit(f"the merged model did not load as float32: {sorted(last)}")


def rounded_to_f16(model):
    """The model with every matrix (2-D tensor, the embedding too) rounded to float16 and back, as kev_convert.py writes them into the f16
    file; norms stay float32. What the candle runtime reads from that file, in torch: the difference to it is the runtime's, not the rounding's."""
    for p in model.parameters():
        if p.dim() == 2:
            p.data = p.data.to(torch.float16).to(torch.float32)
    return model


def exact_rope(model):
    """Rotary tables in float64 (Hugging Face builds them in float32, with an angle error of about 1e-5 rad at position 200)."""
    cfg = model.config
    base = getattr(cfg, "rope_theta", None)
    if base is None:
        base = cfg.rope_parameters["rope_theta"]
    dim = getattr(cfg, "head_dim", None) or cfg.hidden_size // cfg.num_attention_heads
    inv = 1.0 / (float(base) ** (torch.arange(0, dim, 2, dtype=torch.float64) / dim))

    def forward(x, position_ids):
        freqs = position_ids[:, :, None].to(torch.float64) * inv[None, None, :]
        emb = torch.cat((freqs, freqs), dim=-1)
        return emb.cos().to(x.dtype), emb.sin().to(x.dtype)
    model.rotary_emb.forward = forward
    return model


def main(mails_path, rules_path, onnx_dir, merged_dir, n, out, tok_dir=None, with_f64=None):
    """`onnx_dir` "-": no onnxruntime (the tokenizer of `tok_dir` lays the prompts out); the keys `onnx` hold zeros then.
    `with_f64` "f64": the float64 run of the f16-rounded weights too."""
    from transformers import Qwen3Model
    mails = [json.loads(l) for l in open(mails_path)][: int(n)]
    rules = json.load(open(rules_path))["rules"]
    questions = [rules[k]["question"] for k in rules]
    k = kev_lib.Kev(onnx_dir, "q4", 4) if onnx_dir != "-" else kev_lib.Kev(tok_dir, None)
    model = load_f32(merged_dir)
    model.eval()
    model16 = rounded_to_f16(load_f32(merged_dir)).eval()
    head = torch.load(os.path.join(merged_dir, "head.pt"), weights_only=True)
    temperature, scale = float(head["temperature"]), float(head["scale"])
    model64 = exact_rope(rounded_to_f16(load_f32(merged_dir)).double()).eval() if with_f64 == "f64" else None
    head64 = {key: head[key].double() for key in ("q.weight", "q.bias", "k.weight", "k.bias")}
    prompts = []
    for i, m in enumerate(mails):
        state = f"From: {m['from_name']} <{m['from_addr']}>\nSubject: {m['subject']}\n\n{m['body']}"
        ids, groups = k.layout(state, questions)
        onnx = k.logits(ids) if k.sess is not None else np.zeros(len(ids), dtype="float32")
        seg, pos = layout(ids)

        def scores_of(m, dt=torch.float32, hd=head):
            with torch.no_grad():
                h = m(input_ids=torch.tensor([ids]), position_ids=torch.tensor([pos]), attention_mask=mask(seg, dt)).last_hidden_state[0].to(dt)
                raw = []
                for g in groups:
                    assert ids[g[1] + 1] == DECIDE, "the <decide> token does not follow the second option"
                    q = hd["q.weight"] @ h[g[1] + 1] + hd["q.bias"]
                    z = [float((hd["k.weight"] @ h[e] + hd["k.bias"]) @ q) * scale for e in g]
                    raw.append(z)
            return raw

        raw = scores_of(model)
        raw16 = scores_of(model16)
        extra = dict(torch_f64w_raw=scores_of(model64, torch.float64, head64)) if model64 is not None else {}
        prompts.append(dict(**extra, name=f"mail{i}", state=state, questions=questions, ids=ids, groups=groups,
                            onnx=[[float(onnx[e]) for e in g] for g in groups], torch_raw=raw, torch=[[z / temperature for z in r] for r in raw],
                            torch_f16w_raw=raw16, torch_f16w=[[z / temperature for z in r] for r in raw16]))
        if i % 10 == 0:
            print("reference", i, "of", len(mails), "tokens", len(ids), flush=True)
    json.dump(dict(temperature=temperature, scale=scale, prompts=prompts), open(out, "w"))

    def diff(a, b):
        d = [abs(x - y) for p in prompts for ra, rb in zip(p[a], p[b]) for x, y in zip(ra, rb)]
        return dict(max=round(max(d), 5), mean=round(sum(d) / len(d), 6), over_0_05=sum(x > 0.05 for x in d), n=len(d))
    report = dict(onnx_vs_torch_raw=diff("onnx", "torch_raw"), onnx_vs_torch_with_temperature=diff("onnx", "torch"),
                  torch_fp32_vs_torch_f16_weights=diff("torch_raw", "torch_f16w_raw"), temperature=temperature)
    if model64 is not None:
        report["torch_f16w_f32_vs_f64"] = diff("torch_f16w_raw", "torch_f64w_raw")
    print(json.dumps(report))


if __name__ == "__main__":
    main(*sys.argv[1:9])
