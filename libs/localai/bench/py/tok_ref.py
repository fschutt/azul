#!/usr/bin/env python3
"""tok_ref.py <tokenizer.json> <out.json> [--mails mail_synth.jsonl] [--ami <dir with *.transcript.jsonl>]: the reference ids of the
Hugging Face `tokenizers` library for the texts of the parity test (`tokenizer_parity_with_the_reference_is_complete`).

Groups: mail (the 360 synthetic mails, subject + body, and the body alone), ami (AMI transcript turns and runs of turns), edge (hand-made
cases: umlauts, emoji, CJK, decomposed letters, white-space runs, tabs, newlines, apostrophes, delimiters), fuzz (seeded random strings
over a mixed alphabet). `add_special_tokens=False`, as the Kev and the Qwen code paths use it.
"""
import argparse, glob, json, os, random

EDGE = [
    "", " ", "\n", "\t", "\r", "\r\n", "a", "Hello", "Hello world", "Hello, world!", "Grüße", "Ünïcödé", "Schöne Grüße aus Tübingen",
    "Straße, Fußball, Maßstab, ÄÖÜ äöü ß", "日本語のテキストです", "한국어 텍스트", "中文文本，带标点。", "😀", "👍🏽", "👨‍👩‍👧‍👦 family", "a😀😀b", "🇩🇪🇫🇷",
    "e\u0301", "A\u030a", "o\u0302\u0323", "\u212b", "\u1100\u1161\u11a8", "ﬁne ﬂow", "Ａｂｃ", "⅔ Ⅻ ½ ²",
    "   ", "a" + " " * 50 + "b", "\t\t\tx", "x \t y", "line1\r\nline2\r\n\r\nline3", "\n\n\n", "  \n  \n", "a \n b", "a\n  \n", "end.\nNext",
    "don't can't I'm we've they'll he'd you're it's", "DON'T I'LL WE'RE", "'ſ", "'S", "x'", "rock'n'roll", "'sx", "''s", "'", "d'accord l'été",
    "1234567890", "3.14159", "€ 12,50", "$$$ 5", "x=1.5;y=-2", "RE-2026-12345", "a1b2c3", "12.12.2026, 14:30 Uhr",
    "<html><body><p>Hi</p></body></html>", "a < b > c", "<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n", "<|endoftext|>", "<think>a</think>",
    "<tool_call>{}</tool_call>", "<|fim_prefix|>x<|fim_suffix|>y<|fim_middle|>", "<¦fim_prefix¦>", "<|box_start|>no<|box_end|>", "<|im_start|", "<|nope|>",
    "a\x00b", "\u200b", "\ufeff", "\u00a0x", "\u3000x", "x\u2028y", "x\u0085y", "\u0301", "\u0301a\u0301 \u0301", "a\u200dc", "\x7f\x1b[0m",
    "https://example.org/path?x=1&y=2#frag", "user.name+tag@example.org", "C:\\Users\\x\\file.txt", "def f(x):\n    return x*2\n",
    "Sehr geehrte Damen und Herren,\n\nanbei erhalten Sie die Rechnung RE-2026-1234 über 120,50 EUR.\n\nMit freundlichen Grüßen\nAnke Weber",
]

ALPHABET = (
    list("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ") * 3 + list("0123456789") * 2 + list(".,;:!?-_()[]{}<>/\\|@#$%^&*+=~`\"'") * 2
    + [" "] * 12 + ["\n"] * 3 + ["\t", "\r", "\r\n", "\u00a0", "\u3000", "\u2003"]
    + list("äöüßÄÖÜéèêàçñøåÆœ") + list("日本語中文한국어ひらがなカタカナ") + list("😀👍🔥✨🎉") + ["\u0301", "\u0308", "\u0323", "\u200d", "\u200b", "\ufeff"]
    + list("مرحباשלוםनमस्तेабвгдёαβγ") + list("½²³Ⅻ٣١") + ["'s", "'t", "'re", "'ll", "'d", "'m", "'ve", "'S", "'LL", "'ſ"]
)

def fuzz(n, seed):
    r = random.Random(seed)
    out = []
    for _ in range(n):
        out.append("".join(r.choice(ALPHABET) for _ in range(r.randrange(1, 120))))
    return out

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("tokenizer")
    ap.add_argument("out")
    ap.add_argument("--mails")
    ap.add_argument("--ami")
    a = ap.parse_args()
    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(a.tokenizer)
    texts, groups = [], []
    def add(group, items):
        for t in items:
            texts.append(t)
            groups.append(group)
    if a.mails and os.path.exists(a.mails):
        for line in open(a.mails, encoding="utf-8"):
            m = json.loads(line)
            add("mail", [m["subject"] + "\n\n" + m["body"], m["body"]])
    if a.ami and os.path.isdir(a.ami):
        for path in sorted(glob.glob(os.path.join(a.ami, "*.transcript.jsonl")))[:12]:
            turns = [json.loads(l)["text"] for l in open(path, encoding="utf-8") if l.strip()]
            add("ami", turns[:150])
            add("ami", [" ".join(turns[i:i + 20]) for i in range(0, min(len(turns), 400), 20)])
    add("edge", EDGE)
    add("fuzz", fuzz(3000, 20261209))
    ids = [e.ids for e in tok.encode_batch(texts, add_special_tokens=False)]
    json.dump({"texts": texts, "ids": ids, "groups": groups, "tokenizers_version": __import__("tokenizers").__version__}, open(a.out, "w", encoding="utf-8"), ensure_ascii=False)
    counts = {}
    for g in groups:
        counts[g] = counts.get(g, 0) + 1
    print("reference:", counts, "tokenizers", __import__("tokenizers").__version__)

main()
