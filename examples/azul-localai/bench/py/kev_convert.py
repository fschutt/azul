#!/usr/bin/env python3
"""kev_convert.py <adapter-dir> <base-dir> <out-dir>: Kev-0.6B as a GGUF file, made on a runner and kept there.

Reads `jaredpalmer/kev-0.6b` (a LoRA adapter, r=16 alpha=32 on every attention and MLP projection, and `head.pt`, the pointer head)
and `Qwen/Qwen3-0.6B-Base`. Merges the adapter into the base weights in fp32 (W + alpha / r * B @ A), and writes

  <out>/kev-f16.gguf      the Qwen3 tensors in llama.cpp's names (matrices f16, norms f32) and the head (f32), with the metadata
                          the candle runtime reads (qwen3.* and kev.*); `parity_gen kev-pack` makes the 8-bit and 4-bit files
  <out>/kev-f32.gguf      the same with f32 matrices: the merged model as it is, the reference of the runtime's forward pass
  <out>/merged/           the merged weights in fp32 as a Hugging Face Qwen3Model (for the reference of `kev_ref.py`)
  <out>/convert.json      what was found and done: the keys of head.pt, the temperature, counts, sizes, SHA-256 of the outputs

The file is NEVER uploaded or published (decision of the owner, ledger row LAI-14): the runner job converts, tests, logs the size and the
SHA-384 and ends. The tokenizer is not in the file: the runtime reads the `tokenizer.json` of the Kev repository.
"""
import hashlib, json, math, os, re, shutil, sys

import numpy as np
import torch
from safetensors.torch import load_file, save_file
import gguf

DELIMITERS = dict(state=151659, question=151660, option_start=151648, option_end=151649, decide=151661)
LORA = re.compile(r"layers\.(\d+)\.(self_attn|mlp)\.(q_proj|k_proj|v_proj|o_proj|gate_proj|up_proj|down_proj)\.lora_([AB])(?:\.default)?\.weight$")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def flatten(obj, prefix=""):
    """head.pt may be a state dict or a dict that holds one: {dotted key: tensor or number}."""
    out = {}
    if isinstance(obj, dict):
        for k, v in obj.items():
            out.update(flatten(v, f"{prefix}{k}." if isinstance(v, dict) else f"{prefix}{k}"))
    else:
        out[prefix.rstrip(".")] = obj
    return out


def find(flat, suffix):
    hits = [k for k in flat if k == suffix or k.endswith("." + suffix)]
    if len(hits) != 1:
        raise SystemExit(f"head.pt: expected exactly one key ending in {suffix!r}, found {hits}; keys: {sorted(flat)}")
    return flat[hits[0]]


def main(adapter_dir, base_dir, out_dir):
    os.makedirs(out_dir, exist_ok=True)
    report = dict(delimiters=DELIMITERS)
    cfg = json.load(open(os.path.join(base_dir, "config.json")))
    acfg = json.load(open(os.path.join(adapter_dir, "adapter_config.json")))
    r, alpha = acfg["r"], acfg["lora_alpha"]
    if acfg.get("use_rslora") or acfg.get("use_dora"):
        raise SystemExit("the adapter uses rsLoRA or DoRA: the merge below is the plain one")
    scale = alpha / r
    report.update(lora_r=r, lora_alpha=alpha, lora_scale=scale, base_config={k: cfg.get(k) for k in ("hidden_size", "num_hidden_layers", "num_attention_heads", "num_key_value_heads", "head_dim", "intermediate_size", "rms_norm_eps", "rope_theta", "vocab_size", "tie_word_embeddings", "max_position_embeddings")})

    base = {}
    for name in sorted(os.listdir(base_dir)):
        if name.endswith(".safetensors"):
            base.update(load_file(os.path.join(base_dir, name)))
    base = {(k[len("model."):] if k.startswith("model.") else k): v for k, v in base.items()}
    base.pop("lm_head.weight", None)  # tied to the embedding
    report["base_tensors"] = len(base)

    adapter = load_file(os.path.join(adapter_dir, "adapter_model.safetensors"))
    pairs = {}
    for k, v in adapter.items():
        m = LORA.search(k)
        if not m:
            raise SystemExit(f"adapter key not understood: {k} {tuple(v.shape)}")
        layer, block, proj, ab = m.groups()
        pairs.setdefault(f"layers.{layer}.{block}.{proj}.weight", {})[ab] = v.float()
    merged = 0
    for name, ab in pairs.items():
        if name not in base or set(ab) != {"A", "B"}:
            raise SystemExit(f"adapter pair without a base tensor or a half: {name} {sorted(ab)}")
        w = base[name].float()
        delta = (ab["B"] @ ab["A"]) * scale
        if delta.shape != w.shape:
            raise SystemExit(f"{name}: delta {tuple(delta.shape)} and weight {tuple(w.shape)} differ")
        base[name] = w + delta
        merged += 1
    report["merged_matrices"] = merged
    print("merged", merged, "matrices (28 layers x 7 projections = 196 expected)")

    head_raw = torch.load(os.path.join(adapter_dir, "head.pt"), map_location="cpu", weights_only=True)
    flat = flatten(head_raw)
    report["head_keys"] = {k: (list(v.shape) if hasattr(v, "shape") else repr(v)) for k, v in flat.items()}
    print("head.pt:", json.dumps(report["head_keys"]))
    q_w, q_b, k_w, k_b = (find(flat, s).float() for s in ("q.weight", "q.bias", "k.weight", "k.bias"))
    temperature = 1.0
    for k, v in flat.items():
        if k == "temperature" or k.endswith(".temperature"):
            temperature = float(v)
    dp = q_w.shape[0]
    hidden = cfg["hidden_size"]
    if q_w.shape != (dp, hidden) or k_w.shape != (dp, hidden) or q_b.shape != (dp,) or k_b.shape != (dp,):
        raise SystemExit(f"head shapes: q {tuple(q_w.shape)} {tuple(q_b.shape)} k {tuple(k_w.shape)} {tuple(k_b.shape)}, hidden {hidden}")
    scale_head = 1.0 / math.sqrt(dp)
    report.update(head_dim=dp, head_scale=scale_head, temperature=temperature)
    print(f"head: dp={dp} scale={scale_head} temperature={temperature}")

    # the merged weights as a Hugging Face Qwen3Model, for the reference
    merged_dir = os.path.join(out_dir, "merged")
    os.makedirs(merged_dir, exist_ok=True)
    save_file({k: v.float().contiguous() for k, v in base.items()}, os.path.join(merged_dir, "model.safetensors"), metadata={"format": "pt"})
    shutil.copy(os.path.join(base_dir, "config.json"), os.path.join(merged_dir, "config.json"))
    torch.save({"q.weight": q_w, "q.bias": q_b, "k.weight": k_w, "k.bias": k_b, "temperature": temperature, "scale": scale_head}, os.path.join(merged_dir, "head.pt"))

    # the GGUF files: f16 matrices (the source of the packed files) and f32 (the exact merged model, the reference of the runtime)
    names = {"self_attn.q_proj": "attn_q", "self_attn.k_proj": "attn_k", "self_attn.v_proj": "attn_v", "self_attn.o_proj": "attn_output",
             "self_attn.q_norm": "attn_q_norm", "self_attn.k_norm": "attn_k_norm", "input_layernorm": "attn_norm", "post_attention_layernorm": "ffn_norm",
             "mlp.gate_proj": "ffn_gate", "mlp.up_proj": "ffn_up", "mlp.down_proj": "ffn_down"}
    for label, dtype, file_type in (("f16", np.float16, gguf.LlamaFileType.MOSTLY_F16), ("f32", np.float32, gguf.LlamaFileType.ALL_F32)):
        path = os.path.join(out_dir, f"kev-{label}.gguf")
        w = gguf.GGUFWriter(path, "qwen3")
        w.add_name("kev-0.6b (merged)")
        w.add_context_length(cfg["max_position_embeddings"])
        w.add_embedding_length(hidden)
        w.add_block_count(cfg["num_hidden_layers"])
        w.add_feed_forward_length(cfg["intermediate_size"])
        w.add_head_count(cfg["num_attention_heads"])
        w.add_head_count_kv(cfg["num_key_value_heads"])
        w.add_key_length(cfg["head_dim"])
        w.add_value_length(cfg["head_dim"])
        w.add_layer_norm_rms_eps(cfg["rms_norm_eps"])
        w.add_rope_freq_base(float(cfg["rope_theta"]))
        w.add_file_type(file_type)
        w.add_uint32("kev.head_dim", dp)
        w.add_float32("kev.scale", scale_head)
        w.add_float32("kev.temperature", temperature)
        for key, value in DELIMITERS.items():
            w.add_uint32(f"kev.token.{key}", value)
        written = 0
        for name, t in sorted(base.items()):
            if name == "embed_tokens.weight":
                gname, matrix = "token_embd.weight", True
            elif name == "norm.weight":
                gname, matrix = "output_norm.weight", False
            else:
                m = re.fullmatch(r"layers\.(\d+)\.(.+)\.weight", name)
                if not m or m.group(2) not in names:
                    raise SystemExit(f"base tensor not understood: {name}")
                gname = f"blk.{m.group(1)}.{names[m.group(2)]}.weight"
                matrix = t.dim() == 2
            arr = t.float().numpy()
            w.add_tensor(gname, arr.astype(dtype) if matrix else arr.astype(np.float32))
            written += 1
        for gname, t in (("kev.head_q.weight", q_w), ("kev.head_q.bias", q_b), ("kev.head_k.weight", k_w), ("kev.head_k.bias", k_b)):
            w.add_tensor(gname, t.float().numpy().astype(np.float32))
            written += 1
        w.write_header_to_file()
        w.write_kv_data_to_file()
        w.write_tensors_to_file()
        w.close()
        report[f"gguf_{label}"] = dict(tensors=written, bytes=os.path.getsize(path), sha256=sha256(path))
    json.dump(report, open(os.path.join(out_dir, "convert.json"), "w"), indent=1)
    print(json.dumps({k: v for k, v in report.items() if k not in ("head_keys", "base_config")}))


if __name__ == "__main__":
    main(*sys.argv[1:4])
