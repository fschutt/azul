"""Kev-0.6B (onnx-community/kev-0.6b-ONNX): the sequence layout of vianney's kev-core.js, in Python, for the evaluation.

The graph is NOT a text generator: it has no language-model head. One state and typed questions go in as one
sequence; the answer to an option is the value of `logits` at that option's end token; a yes/no question is the
softmax over its two options ("no", "yes"). Delimiters, limits (384 state tokens, 1024 total) are those of config.json.
"""
import math, re, time

DELIM = dict(state=151659, question=151660, option_start=151648, option_end=151649, decide=151661)
MAX_STATE, MAX_LEN = 384, 1024

def escape(text):
    return re.sub(r"<\|([A-Za-z0-9_]+)\|>", r"<¦\1¦>", text)

class Kev:
    def __init__(self, model_dir, variant="q4", threads=4):
        """`variant` None: only the tokenizer is read (no onnxruntime session): the layout of a prompt, no logits."""
        from tokenizers import Tokenizer
        self.tok = Tokenizer.from_file(f"{model_dir}/tokenizer.json")
        self.sess = None
        if variant is not None:
            import onnxruntime as ort
            so = ort.SessionOptions()
            so.intra_op_num_threads = threads
            self.sess = ort.InferenceSession(f"{model_dir}/onnx/model_{variant}.onnx", so, providers=["CPUExecutionProvider"])
        self.no, self.yes = self.enc("no"), self.enc("yes")

    def enc(self, text):
        return self.tok.encode(escape(text), add_special_tokens=False).ids

    def layout(self, state, questions):
        """-> (input_ids, groups): groups[i] = [index of </opt> of "no", index of </opt> of "yes"]."""
        branches = []
        for q in questions:
            b, ends = [DELIM["question"], *self.enc(q)], []
            for opt in (self.no, self.yes):
                b += [DELIM["option_start"], *opt, DELIM["option_end"]]
                ends.append(len(b) - 1)
            b.append(DELIM["decide"])
            branches.append((b, ends))
        longest = max(len(b) for b, _ in branches)
        budget = MAX_LEN - 1 - longest
        st = self.enc(state)[: min(MAX_STATE, budget)]
        ids, groups = [DELIM["state"], *st], []
        for b, ends in branches:
            base = len(ids)
            ids += b
            groups.append([base + e for e in ends])
        return ids, groups

    def logits(self, ids):
        import numpy as np
        x = np.array([ids], dtype=np.int64)
        out = self.sess.run(None, {"input_ids": x, "attention_mask": np.ones_like(x)})[0]
        return out.reshape(-1).astype("float32")

    def ask(self, state, questions):
        """p(yes) per question, one forward pass."""
        ids, groups = self.layout(state, questions)
        lg = self.logits(ids)
        res = []
        for g in groups:
            a, b = float(lg[g[0]]), float(lg[g[1]])
            m = max(a, b)
            res.append(math.exp(b - m) / (math.exp(a - m) + math.exp(b - m)))
        return res
