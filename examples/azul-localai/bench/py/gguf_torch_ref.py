#!/usr/bin/env python3
"""gguf_torch_ref.py <model.gguf> <prompts.json> <llama-ref.json> <out.json>

The truth for the parity check of the candle runtime: the weights of the GGUF file, dequantized to f32, in the plain fp32 torch model of Qwen3
(transformers, eager attention, no quantized activations, no f16 caches). It reads the same prompts and the tokens llama.cpp wrote, one forward
pass over the whole sequence (teacher forcing), and writes at every step the five best log probabilities and the log probability of llama.cpp's
token, in the format of `parity_gen forced`. So a difference to this file is a difference to what the weights say, and `cmp_truth.py` can tell
whether llama.cpp or the candle runtime is closer.
"""
import inspect, json, sys

import numpy as np
import torch
import gguf
from transformers import Qwen3Config, Qwen3ForCausalLM
from transformers.models.qwen3.modeling_qwen3 import Qwen3RotaryEmbedding

LAYER = {"attn_q": "self_attn.q_proj", "attn_k": "self_attn.k_proj", "attn_v": "self_attn.v_proj", "attn_output": "self_attn.o_proj",
         "attn_q_norm": "self_attn.q_norm", "attn_k_norm": "self_attn.k_norm", "attn_norm": "input_layernorm", "ffn_norm": "post_attention_layernorm",
         "ffn_gate": "mlp.gate_proj", "ffn_up": "mlp.up_proj", "ffn_down": "mlp.down_proj"}


def field(reader, key):
    f = reader.fields[key]
    try:
        v = f.contents()
    except AttributeError:
        v = f.parts[f.data[0]][0]
    return v.item() if hasattr(v, "item") else v


def main(path, prompts_path, ref_path, out_path):
    torch.set_num_threads(4)
    r = gguf.GGUFReader(path)
    a = "qwen3."
    sd, shapes = {}, {}
    for t in r.tensors:
        w = gguf.quants.dequantize(t.data, t.tensor_type) if t.tensor_type not in (gguf.GGMLQuantizationType.F32,) else np.asarray(t.data, dtype=np.float32)
        w = torch.from_numpy(np.array(w, dtype=np.float32, copy=True))
        name = t.name
        if name == "token_embd.weight":
            key = "model.embed_tokens.weight"
        elif name == "output_norm.weight":
            key = "model.norm.weight"
        elif name == "output.weight":
            key = "lm_head.weight"
        else:
            _, n, rest = name.split(".", 2)
            key = f"model.layers.{n}.{LAYER[rest.rsplit('.', 1)[0]]}.weight"
        sd[key] = w
        shapes[key] = tuple(w.shape)
    tied = "lm_head.weight" not in sd
    theta = field(r, a + "rope.freq_base")
    kw = dict(vocab_size=sd["model.embed_tokens.weight"].shape[0], hidden_size=field(r, a + "embedding_length"),
              intermediate_size=field(r, a + "feed_forward_length"), num_hidden_layers=field(r, a + "block_count"),
              num_attention_heads=field(r, a + "attention.head_count"), num_key_value_heads=field(r, a + "attention.head_count_kv"),
              head_dim=field(r, a + "attention.key_length"), rms_norm_eps=field(r, a + "attention.layer_norm_rms_epsilon"),
              max_position_embeddings=40960, tie_word_embeddings=tied, attention_bias=False)
    # newer versions of transformers keep the rope base in `rope_parameters`, older ones in `rope_theta`
    if "rope_parameters" in inspect.signature(Qwen3Config.__init__).parameters:
        kw["rope_parameters"] = {"rope_type": "default", "rope_theta": theta}
    else:
        kw["rope_theta"] = theta
    cfg = Qwen3Config(**kw)
    d = cfg.to_dict()
    seen = d.get("rope_theta") or (d.get("rope_parameters") or {}).get("rope_theta")
    if seen != theta:
        raise SystemExit(f"the rope base is {seen} in the config, the file says {theta}: {d}")
    try:
        cfg._attn_implementation = "eager"
    except Exception:
        pass
    print("config:", {k: d.get(k) for k in ("hidden_size", "num_hidden_layers", "num_attention_heads", "num_key_value_heads", "head_dim", "rms_norm_eps", "rope_theta", "rope_parameters", "tie_word_embeddings")}, flush=True)
    with torch.device("meta"):
        model = Qwen3ForCausalLM(cfg)
    if tied:
        sd["lm_head.weight"] = sd["model.embed_tokens.weight"]
    missing, unexpected = model.load_state_dict(sd, strict=False, assign=True)
    if missing or unexpected:
        raise SystemExit(f"state dict does not fit: missing {missing[:5]} unexpected {unexpected[:5]}")
    model.model.rotary_emb = Qwen3RotaryEmbedding(config=cfg)
    model.eval()
    prompts = {p["name"]: p["ids"] for p in json.load(open(prompts_path, encoding="utf-8"))["prompts"]}
    ref = json.load(open(ref_path, encoding="utf-8"))
    results = []
    with torch.no_grad():
        for item in ref["results"]:
            ids, given = prompts[item["name"]], item["ids"]
            seq = torch.tensor([ids + given[:-1]])
            logits = model(seq, use_cache=False).logits[0, len(ids) - 1:].float()
            lp = torch.log_softmax(logits, dim=-1)
            top = lp.topk(5, dim=-1)
            steps = []
            for t, g in enumerate(given):
                steps.append({"top": [[int(i), float(v)] for i, v in zip(top.indices[t].tolist(), top.values[t].tolist())], "given": float(lp[t, g])})
            results.append({"name": item["name"], "given": given, "steps": steps})
            print(item["name"], len(ids), "+", len(given), flush=True)
    json.dump({"model": path, "kind": "torch-fp32-dequantized", "results": results}, open(out_path, "w"))


main(*sys.argv[1:5])
