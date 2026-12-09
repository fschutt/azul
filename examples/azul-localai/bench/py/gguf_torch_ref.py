#!/usr/bin/env python3
"""gguf_torch_ref.py <model.gguf> <prompts.json> <llama-ref.json> <out.json>

The truth for the parity check of the candle runtime: the weights of the GGUF file, dequantized to f32, in the plain fp32 torch model of Qwen3
(transformers, eager attention, no quantized activations, no f16 caches). It reads the same prompts and the tokens llama.cpp wrote, one forward
pass over the whole sequence (teacher forcing), and writes at every step the five best log probabilities and the log probability of llama.cpp's
token, in the format of `parity_gen forced`. So a difference to this file is a difference to what the weights say, and `cmp_truth.py` can tell
whether llama.cpp or the candle runtime is closer.
"""
import json, sys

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
        w = torch.from_numpy(np.ascontiguousarray(w, dtype=np.float32))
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
    cfg = Qwen3Config(vocab_size=sd["model.embed_tokens.weight"].shape[0], hidden_size=field(r, a + "embedding_length"),
                      intermediate_size=field(r, a + "feed_forward_length"), num_hidden_layers=field(r, a + "block_count"),
                      num_attention_heads=field(r, a + "attention.head_count"), num_key_value_heads=field(r, a + "attention.head_count_kv"),
                      head_dim=field(r, a + "attention.key_length"), rms_norm_eps=field(r, a + "attention.layer_norm_rms_epsilon"),
                      rope_theta=field(r, a + "rope.freq_base"), max_position_embeddings=40960, tie_word_embeddings=tied, attention_bias=False)
    cfg._attn_implementation = "eager"
    print("config:", cfg.hidden_size, cfg.num_hidden_layers, cfg.num_attention_heads, cfg.num_key_value_heads, cfg.head_dim, cfg.rms_norm_eps, cfg.rope_theta, "tied" if tied else "output.weight", flush=True)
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
            logits = model(seq).logits[0, len(ids) - 1:].float()
            lp = torch.log_softmax(logits, dim=-1)
            top = lp.topk(5, dim=-1)
            steps = []
            for t, g in enumerate(given):
                steps.append({"top": [[int(i), float(v)] for i, v in zip(top.indices[t].tolist(), top.values[t].tolist())], "given": float(lp[t, g])})
            results.append({"name": item["name"], "given": given, "steps": steps})
            print(item["name"], len(ids), "+", len(given), flush=True)
    json.dump({"model": path, "kind": "torch-fp32-dequantized", "results": results}, open(out_path, "w"))


main(*sys.argv[1:5])
