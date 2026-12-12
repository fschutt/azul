#!/usr/bin/env python3
"""kev_layers.py <merged-dir> <ref.json> <prompt-index> <trace.bin> <out.json>: where the candle forward pass of Kev leaves the exact numbers.

`trace.bin` is `parity_gen kev-trace`: the hidden states of one sequence after the embedding, after every layer and after the final norm,
little-endian f32 `[stages, tokens, n_embd]`. Hugging Face runs the same sequence with the same f16-rounded weights twice, in float32 and
in float64 (rotary tables in float64 too), and hooks keep the same stages. The float64 run is the yardstick: the table says, stage by
stage, how far each of the two float32 runs is from it (relative to the length of the stage and as the largest single value).
The stage where candle leaves the noise of float32 (the torch column) is where its forward pass differs.
"""
import json, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
import torch
import kev_ref


INNER = ["attn_norm", "q_proj", "k_proj", "v_proj", "q_norm", "k_norm", "ctx", "o_proj", "resid_attn", "ffn_norm", "gate", "up", "act", "ff", "down", "out"]


def stages_of(model, ids, pos, seg, dt, inner_layer=None):
    """The hidden states after the embedding, every layer and the final norm; and, for `inner_layer`, the steps inside that layer in the
    order of `INNER` (the order `parity_gen kev-trace-layer` writes them)."""
    got, inner = [], {}

    def keep(_module, _inputs, out):
        got.append((out[0] if isinstance(out, tuple) else out).detach()[0].to(torch.float64).numpy())

    def save(name, from_input=False):
        def hook(_module, inputs, out=None):
            t = inputs[0] if from_input else (out[0] if isinstance(out, tuple) else out)
            inner[name] = t.detach().reshape(-1).to(torch.float64).numpy()
        return hook
    hooks = [model.embed_tokens.register_forward_hook(keep), model.norm.register_forward_hook(keep)]
    hooks += [layer.register_forward_hook(keep) for layer in model.layers]
    if inner_layer is not None:
        L = model.layers[inner_layer]
        hooks += [L.input_layernorm.register_forward_hook(save("attn_norm")),
                  L.self_attn.q_proj.register_forward_hook(save("q_proj")), L.self_attn.k_proj.register_forward_hook(save("k_proj")),
                  L.self_attn.v_proj.register_forward_hook(save("v_proj")),
                  L.self_attn.q_norm.register_forward_hook(save("q_norm")), L.self_attn.k_norm.register_forward_hook(save("k_norm")),
                  L.self_attn.o_proj.register_forward_pre_hook(save("ctx", True)), L.self_attn.o_proj.register_forward_hook(save("o_proj")),
                  L.post_attention_layernorm.register_forward_pre_hook(save("resid_attn", True)),
                  L.post_attention_layernorm.register_forward_hook(save("ffn_norm")),
                  L.mlp.gate_proj.register_forward_hook(save("gate")), L.mlp.up_proj.register_forward_hook(save("up")),
                  L.mlp.act_fn.register_forward_hook(save("act")), L.mlp.down_proj.register_forward_pre_hook(save("ff", True)),
                  L.mlp.down_proj.register_forward_hook(save("down")), L.register_forward_hook(save("out"))]
    with torch.no_grad():
        model(input_ids=torch.tensor([ids]), position_ids=torch.tensor([pos]), attention_mask=kev_ref.mask(seg, dt))
    for h in hooks:
        h.remove()
    return got, inner  # got is in the order the model runs: embedding, layers 0..n-1, final norm


def where(v, truth, width):
    d = np.abs(v - truth)
    at = int(np.argmax(d))
    return dict(rel=float(np.linalg.norm(v - truth) / (np.linalg.norm(truth) or 1.0)), max=float(d.max()), token=at // width, dim=at % width,
                truth_there=float(truth[at]), got_there=float(v[at]))


def main(merged_dir, ref_path, index, trace_path, out, inner_layer=None, inner_path=None):
    inner_layer = None if inner_layer is None else int(inner_layer)
    p = json.load(open(ref_path))["prompts"][int(index)]
    ids = p["ids"]
    seg, pos = kev_ref.layout(ids)
    n = len(ids)
    m32 = kev_ref.rounded_to_f16(kev_ref.load_f32(merged_dir)).eval()
    hidden = m32.config.hidden_size
    layers = len(m32.layers)
    trace = np.fromfile(trace_path, dtype="<f4")
    stages = layers + 2
    assert trace.size == stages * n * hidden, f"trace has {trace.size} numbers, expected {stages} x {n} x {hidden}"
    candle = trace.reshape(stages, n, hidden).astype(np.float64)
    t32, i32 = stages_of(m32, ids, pos, seg, torch.float32, inner_layer)
    m64 = kev_ref.exact_rope(m32.double()).eval()
    t64, i64 = stages_of(m64, ids, pos, seg, torch.float64, inner_layer)
    assert len(t32) == stages and len(t64) == stages, f"{len(t32)} stages of torch, expected {stages}"
    rows = []
    for s in range(stages):
        truth = t64[s]
        norm = float(np.linalg.norm(truth)) or 1.0
        row = dict(stage="embedding" if s == 0 else ("final norm" if s == stages - 1 else f"layer {s - 1}"), norm=round(norm, 3))
        for name, v in (("candle", candle[s]), ("torch32", t32[s])):
            d = np.abs(v - truth)
            at = np.unravel_index(int(np.argmax(d)), d.shape)
            row[name] = dict(rel=float(np.linalg.norm(v - truth) / norm), max=float(d.max()), token=int(at[0]), dim=int(at[1]), truth_there=float(truth[at]), got_there=float(v[at]))
        rows.append(row)
        print(f"{row['stage']:>10}  norm {norm:12.3f}  candle rel {row['candle']['rel']:.3e} max {row['candle']['max']:.3e} at token {row['candle']['token']} dim {row['candle']['dim']} (truth {row['candle']['truth_there']:.5g})"
              f"   torch32 rel {row['torch32']['rel']:.3e} max {row['torch32']['max']:.3e}", flush=True)
    inner_rows = []
    if inner_layer is not None:
        flat = np.fromfile(inner_path, dtype="<f4").astype(np.float64)
        sizes = [i64[name].size for name in INNER]
        assert flat.size == sum(sizes), f"layer trace has {flat.size} numbers, expected {sum(sizes)}"
        at = 0
        print(f"inside layer {inner_layer}:")
        for name, size in zip(INNER, sizes):
            mine = flat[at:at + size]
            at += size
            width = size // n
            row = dict(step=name, candle=where(mine, i64[name], width), torch32=where(i32[name], i64[name], width))
            inner_rows.append(row)
            print(f"{name:>10}  candle rel {row['candle']['rel']:.3e} max {row['candle']['max']:.3e} at token {row['candle']['token']} ch {row['candle']['dim']} (truth {row['candle']['truth_there']:.5g}, got {row['candle']['got_there']:.5g})"
                  f"   torch32 rel {row['torch32']['rel']:.3e} max {row['torch32']['max']:.3e}", flush=True)
    json.dump(dict(prompt=p["name"], tokens=n, ids=ids, rows=rows, inner_layer=inner_layer, inner=inner_rows), open(out, "w"))


if __name__ == "__main__":
    main(*sys.argv[1:8])
