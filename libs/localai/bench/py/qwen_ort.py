#!/usr/bin/env python3
"""qwen_ort.py <model.onnx> <prompt.json> <n_gen> <kv_heads> <head_dim> <out.json>: greedy decoding of a Qwen3 ONNX file in onnxruntime (CPU, 4 threads)."""
import json, resource, statistics, sys, time
import numpy as np, onnxruntime as ort
path, prompt_path, n_gen, heads, dim, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), sys.argv[6]
so = ort.SessionOptions(); so.intra_op_num_threads = 4
t = time.time(); sess = ort.InferenceSession(path, so, providers=["CPUExecutionProvider"]); load = time.time() - t
ins = {i.name: i for i in sess.get_inputs()}
kv_type = next((i.type for n, i in ins.items() if n.startswith("past_key_values")), "tensor(float)")
kv_np = np.float16 if "float16" in kv_type else np.float32
ids = json.load(open(prompt_path))["input_ids"]
past = {n: np.zeros((1, heads, 0, dim), dtype=kv_np) for n in ins if n.startswith("past_key_values")}
out_names = [o.name for o in sess.get_outputs()]
def step(tokens, total):
    feed = {"input_ids": np.array([tokens], dtype=np.int64), "attention_mask": np.ones((1, total), dtype=np.int64), **past}
    if "position_ids" in ins: feed["position_ids"] = np.arange(total - len(tokens), total, dtype=np.int64)[None]
    t = time.time(); res = sess.run(None, feed); ms = (time.time() - t) * 1000
    for n, v in zip(out_names, res):
        if n.startswith("present"): past["past_key_values" + n[len("present"):]] = v
    return int(np.argmax(res[out_names.index("logits")][0, -1])), ms
nxt, prefill = step(ids, len(ids)); gen = [nxt]; dec = []
for i in range(n_gen):
    nxt, ms = step([nxt], len(ids) + 1 + i); gen.append(nxt); dec.append(ms)
r = dict(bench="qwen_ort", model=path, load_s=round(load, 2), peak_mb=round(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024), prompt_tokens=len(ids),
         prefill_ms=round(prefill, 1), prefill_tokens_per_s=round(len(ids) / (prefill / 1000), 1), decode_ms_median=round(statistics.median(dec), 1),
         decode_tokens_per_s=round(1000 / statistics.median(dec), 1), generated_ids=gen)
json.dump(r, open(out, "w")); print(json.dumps({k: v for k, v in r.items() if k != "generated_ids"}))
