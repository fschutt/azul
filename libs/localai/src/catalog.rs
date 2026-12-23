//! The models the apps know: what each is for, where it comes from and what its files must be.
//!
//! Every entry is pinned to a commit of its source repository, so the bytes behind a URL never change, and carries the
//! size and the SHA-384 pin of every file. A model is never fetched by name alone. The sizes are shown to the person before
//! anything is downloaded.

/// What a model is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Answers yes or no questions about a text with a probability (mail sorting). One forward pass, no text out.
    Classifier,
    /// Writes text (meeting notes and summaries).
    Generator,
}

/// How the files are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Kev-0.6B as an ONNX graph with 4-bit weights: the graph builds its own mask; input_ids and attention_mask in, one number per token out.
    KevOnnx,
    /// A Qwen3 language model as a GGUF file (4-bit k-quants).
    GgufQwen3,
    /// Kev-0.6B as a GGUF file: the merged Qwen3 tensors and the pointer head (`kev.head_q`, `kev.head_k`), for the candle runtime.
    KevGguf,
}

/// One file of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSpec {
    /// The path inside the model's folder (forward slashes), for example `onnx/model_q4.onnx`.
    pub name: &'static str,
    /// Where it is fetched from, pinned to a commit.
    pub url: &'static str,
    /// The size in bytes. A server that sends more is refused.
    pub bytes: u64,
    /// The pin: `33:` and the 96 lowercase hex digits of the SHA-384 of the file (the number is that of the algorithm, see
    /// [`crate::digest`]). A pin is made by `bench/py/pins.py`, which also checks the file against `upstream_sha256`.
    pub pin: &'static str,
    /// The SHA-256 the hosting service states for the file. SHA-256 is here for that one compatibility reason: the pin tool
    /// compares it once, when a pin is made. Nothing at run time reads it.
    pub upstream_sha256: &'static str,
}

/// One model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    /// The id used in folders and settings: lowercase letters, digits, `-` and `.`.
    pub id: &'static str,
    /// The l10n key of its name, spoken by the app.
    pub name_key: &'static str,
    pub role: Role,
    pub format: Format,
    /// The part of the version that changes when the answers can change: a cached verdict names it.
    pub version: &'static str,
    /// Parameters, millions.
    pub params_millions: u32,
    /// The licence of the weights as the model card names it.
    pub licence: &'static str,
    /// The repository the files come from.
    pub repo: &'static str,
    /// The commit of the repository the files are pinned to (40 hex digits).
    pub commit: &'static str,
    /// The commits this model had before, in full: their files go once the ones of `commit` are here. Every other folder stays: a newer
    /// version of another app may have made it, and the models folder belongs to all of them.
    pub superseded: &'static [&'static str],
    /// BCP 47 language codes the model was trained on, as far as its card says.
    pub languages: &'static [&'static str],
    /// The memory the model needs free while it is loaded, megabytes: the measured peak of the process at the longest prompt the app
    /// sends, plus 10 percent, rounded up to 100. A device with less free memory gets a warning on the page and nothing is hidden.
    pub ram_mb: u32,
    pub files: &'static [FileSpec],
}

impl ModelSpec {
    /// The bytes of every file together: the number shown before the download.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The folder name of this commit inside the model's folder.
    #[must_use]
    pub fn commit_dir(&self) -> &'static str {
        &self.commit[..12]
    }
}

/// Kev-0.6B (Qwen3-0.6B-Base with a merged LoRA and a pointer head), 4-bit weights, for a CPU.
/// English only. Not a text generator.
///
/// Not in [`CATALOG`]: no runtime of the apps reads the ONNX file. Earlier versions offered it, so a device may have it: the page shows it
/// there with Delete and nothing else ([`crate::page::rows`]).
pub static KEV_0_6B: ModelSpec = ModelSpec {
    id: "kev-0.6b",
    name_key: "ai-model-kev-0-6b",
    role: Role::Classifier,
    format: Format::KevOnnx,
    version: "kev-0.6b-q4@5a827091b3d5",
    params_millions: 600,
    licence: "Apache-2.0",
    repo: "onnx-community/kev-0.6b-ONNX",
    commit: "5a827091b3d58fe4fdfc02a5a5b2ce364047d678",
    superseded: &[],
    languages: &["en"],
    // Measured on onnxruntime: 559 MB at the longest test sequence, 499 tokens (the text of a mail is cut at 384 tokens, and a
    // question is added). 559 + 10 percent = 615, rounded up to 100.
    ram_mb: 700,
    files: &[
        FileSpec {
            name: "onnx/model_q4.onnx",
            url: "https://huggingface.co/onnx-community/kev-0.6b-ONNX/resolve/5a827091b3d58fe4fdfc02a5a5b2ce364047d678/onnx/model_q4.onnx",
            bytes: 1_245_327,
            pin: "33:994716cd512a185a07a7f7f706dd099f1e67f4960e3ad94aa611d06b834c1488e8050545430b6f6bc5e6db04652d5108",
            upstream_sha256: "db4657bb2f14f073cb4d289260dfc50af31adc1260a04cb2fe17c4f03da0881a",
        },
        FileSpec {
            name: "onnx/model_q4.onnx_data",
            url: "https://huggingface.co/onnx-community/kev-0.6b-ONNX/resolve/5a827091b3d58fe4fdfc02a5a5b2ce364047d678/onnx/model_q4.onnx_data",
            bytes: 374_822_912,
            pin: "33:c3dd02e9845320e2466e0c4866c7d3b3a284bcce9386809739b2e0243163b51fcd7c57e39abe2dea702c8af838e3620c",
            upstream_sha256: "20668ed757f5de294c254cab111910fbc37fb11addca8189e3f58b3c695f90f1",
        },
        FileSpec {
            name: "tokenizer.json",
            url: "https://huggingface.co/onnx-community/kev-0.6b-ONNX/resolve/5a827091b3d58fe4fdfc02a5a5b2ce364047d678/tokenizer.json",
            bytes: 7_031_645,
            pin: "33:9792b90a906d6f2c01e654c7cacb9eb16a8269d38fd0fa8833909a2d834f9f6c69040df4439a40811a382f52b61230cc",
            upstream_sha256: "c0382117ea329cdf097041132f6d735924b697924d6f6fc3945713e96ce87539",
        },
        FileSpec {
            name: "config.json",
            url: "https://huggingface.co/onnx-community/kev-0.6b-ONNX/resolve/5a827091b3d58fe4fdfc02a5a5b2ce364047d678/config.json",
            bytes: 2_267,
            pin: "33:95f094d5d06a7d245118051f0c69a0c667867a9e9a5e7d718f692302c540453c4be05ec353327ce09acbf0505a5d3da4",
            upstream_sha256: "40ce1c875acf016ab7742ecdc45d3bad0fe8c51d3ead0ca2263ec5eb4e96f42d",
        },
    ],
};

/// Where the Kev GGUF is: the `https://` address of the file `kev-0.6b-q4k.gguf` that `scripts/publish_model.sh` made.
///
/// OWNER INPUT: EMPTY until the file is uploaded. While it is empty the settings page does not name Kev, and mail is sorted by its rules
/// and words alone. With an address the page offers the model; the download takes only the bytes of the pin, wherever they come from.
pub const KEV_GGUF_URL: &str = "";

/// Kev-0.6B as one GGUF file with 4-bit k-quants, for the candle runtime (no ONNX, no C++). Made by `bench/py/kev_convert.py` and
/// `parity_gen kev-pack` from the published adapter, the same way every time: the file is fixed by its size and its pin.
///
/// In [`CATALOG`] as soon as [`KEV_GGUF_URL`] names where the file is; `scripts/publish_model.sh` makes the file, compares it with the size
/// and the pin below and says what to upload. The `commit` is the start of the pin of the file: the folder name changes when the bytes
/// change.
///
/// `ram_mb`: the candle runtime peaked at 849 MB on mails of about 205 tokens with five questions. The longest sequence the app sends is
/// about 500 tokens (the text of a mail is cut at 384 tokens, and a question is added). That is 295 tokens more, and the peak of the
/// Qwen3 0.6B writer on the same runtime grows by 0.25 MB a token (909 MB at 365 tokens, 1,580 MB at 3,000), so about 75 MB more: 924 MB.
/// Plus 10 percent is 1,016, rounded up to 100. The 75 MB are carried over from the writer, not measured on Kev. Not verified on a
/// request of the largest size the limits allow (1,024 tokens, 32 questions).
pub static KEV_0_6B_GGUF: ModelSpec = ModelSpec {
    id: "kev-0.6b-gguf",
    name_key: "ai-model-kev-0-6b",
    role: Role::Classifier,
    format: Format::KevGguf,
    version: "kev-0.6b-q4k-gguf@b5b1f6eae8e4",
    params_millions: 600,
    licence: "Apache-2.0",
    repo: "jaredpalmer/kev-0.6b, merged into Qwen/Qwen3-0.6B-Base and packed as GGUF",
    commit: "b5b1f6eae8e4bebffe8c5bcaa064716a09b57370",
    superseded: &[],
    languages: &["en"],
    ram_mb: 1100,
    files: &[
        FileSpec {
            name: "kev-0.6b-q4k.gguf",
            url: KEV_GGUF_URL,
            bytes: 367_899_488,
            pin: "33:b5b1f6eae8e4bebffe8c5bcaa064716a09b5737069632159172d52da0f5f354c39ba14f8ca8ad15381d47e0b701b8011",
            upstream_sha256: "2bdfc0005049621179bd71acbf4dd2dedc57e59910ad1a522bdef7b7de23ac15",
        },
        FileSpec {
            name: "tokenizer.json",
            url: "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/c1899de289a04d12100db370d81485cdf75e47ca/tokenizer.json",
            bytes: 11_422_654,
            pin: "33:6c1729d62ada398f0ede525714a0e34a545ba85676c1b497d4732c72eab895b8f86cef98c81b76b517fa2a3f3e871170",
            upstream_sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
        },
    ],
};

/// Qwen3-0.6B (post-trained), 4-bit k-quant GGUF: the small writer, also answers yes or no when asked in words. 100+ languages.
pub static QWEN3_0_6B: ModelSpec = ModelSpec {
    id: "qwen3-0.6b",
    name_key: "ai-model-qwen3-0-6b",
    role: Role::Generator,
    format: Format::GgufQwen3,
    version: "qwen3-0.6b-q4km@50968a446845",
    params_millions: 600,
    licence: "Apache-2.0",
    repo: "unsloth/Qwen3-0.6B-GGUF",
    commit: "50968a4468ef4233ed78cd7c3de230dd1d61a56b",
    superseded: &[],
    languages: &["en", "de", "fr", "es", "it", "pt", "nl", "pl", "ru", "ja", "zh"],
    // Measured on the candle runtime: 1,580 MB at a prompt of 3,000 tokens, the size of a chunk of 1,800 words. 1,580 + 10 percent
    // = 1,738, rounded up to 100.
    ram_mb: 1800,
    files: &[
        FileSpec {
            name: "Qwen3-0.6B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/50968a4468ef4233ed78cd7c3de230dd1d61a56b/Qwen3-0.6B-Q4_K_M.gguf",
            bytes: 396_705_472,
            pin: "33:0e297ccd50631f155247bfe22b314f92a70cef7a6773723db3131cc50b1af02a363994ff8def8002c6200b2ca0c866f5",
            upstream_sha256: "ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a",
        },
        FileSpec {
            name: "tokenizer.json",
            url: "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/c1899de289a04d12100db370d81485cdf75e47ca/tokenizer.json",
            bytes: 11_422_654,
            pin: "33:6c1729d62ada398f0ede525714a0e34a545ba85676c1b497d4732c72eab895b8f86cef98c81b76b517fa2a3f3e871170",
            upstream_sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
        },
    ],
};

/// Qwen3-1.7B, 4-bit k-quant GGUF: the optional larger writer.
pub static QWEN3_1_7B: ModelSpec = ModelSpec {
    id: "qwen3-1.7b",
    name_key: "ai-model-qwen3-1-7b",
    role: Role::Generator,
    format: Format::GgufQwen3,
    version: "qwen3-1.7b-q4km@d7f544eead69",
    params_millions: 1700,
    licence: "Apache-2.0",
    repo: "unsloth/Qwen3-1.7B-GGUF",
    commit: "d7f544eead698dbd1f15126ef60b45a1e1933222",
    superseded: &[],
    languages: &["en", "de", "fr", "es", "it", "pt", "nl", "pl", "ru", "ja", "zh"],
    // Measured on the candle runtime: 3,059 MB at a prompt of 3,000 tokens. 3,059 + 10 percent = 3,365, rounded up to 100.
    ram_mb: 3400,
    files: &[
        FileSpec {
            name: "Qwen3-1.7B-Q4_K_M.gguf",
            url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/d7f544eead698dbd1f15126ef60b45a1e1933222/Qwen3-1.7B-Q4_K_M.gguf",
            bytes: 1_107_409_472,
            pin: "33:830c680d0dd6a27b19885021d9263947a853981f70598ea7c7c0c665d70897ea282113a36ae09bd3d3e4a78d0848622a",
            upstream_sha256: "b139949c5bd74937ad8ed8c8cf3d9ffb1e99c866c823204dc42c0d91fa181897",
        },
        FileSpec {
            name: "tokenizer.json",
            url: "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/c1899de289a04d12100db370d81485cdf75e47ca/tokenizer.json",
            bytes: 11_422_654,
            pin: "33:6c1729d62ada398f0ede525714a0e34a545ba85676c1b497d4732c72eab895b8f86cef98c81b76b517fa2a3f3e871170",
            upstream_sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
        },
    ],
};

/// Qwen3-4B, 4-bit k-quant GGUF: the optional large writer, "better, slower" (a desktop with 8 GB or more).
///
/// `ram_mb` is measured on the candle runtime: 6,484 MB at a prompt of 3,000 tokens. 6,484 + 10 percent = 7,133, rounded up to 100. The
/// runtime keeps a repacked copy of every weight matrix and f32 caches, so the peak is more than twice the file. The page shows the
/// model on every computer, with a warning where less memory is free.
pub static QWEN3_4B: ModelSpec = ModelSpec {
    id: "qwen3-4b",
    name_key: "ai-model-qwen3-4b",
    role: Role::Generator,
    format: Format::GgufQwen3,
    version: "qwen3-4b-q4km@bc640142c66e",
    params_millions: 4000,
    licence: "Apache-2.0",
    repo: "Qwen/Qwen3-4B-GGUF",
    commit: "bc640142c66e1fdd12af0bd68f40445458f3869b",
    superseded: &[],
    languages: &["en", "de", "fr", "es", "it", "pt", "nl", "pl", "ru", "ja", "zh"],
    ram_mb: 7200,
    files: &[
        FileSpec {
            name: "Qwen3-4B-Q4_K_M.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
            bytes: 2_497_280_256,
            pin: "33:4374d55cee37831fccfa3a1f449b88ac1ba34ee52eb163a334d591c638b0fa1cdaad3f4052cd5596ea7ec2615dd54a04",
            upstream_sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
        },
        FileSpec {
            name: "tokenizer.json",
            url: "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/c1899de289a04d12100db370d81485cdf75e47ca/tokenizer.json",
            bytes: 11_422_654,
            pin: "33:6c1729d62ada398f0ede525714a0e34a545ba85676c1b497d4732c72eab895b8f86cef98c81b76b517fa2a3f3e871170",
            upstream_sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
        },
    ],
};

/// The writers, the smallest first.
static WRITERS: [&ModelSpec; 3] = [&QWEN3_0_6B, &QWEN3_1_7B, &QWEN3_4B];
/// The sorter and the writers.
static WITH_KEV: [&ModelSpec; 4] = [&KEV_0_6B_GGUF, &QWEN3_0_6B, &QWEN3_1_7B, &QWEN3_4B];

/// The models to offer when the Kev file is at `kev_url` (empty: nowhere yet).
#[must_use]
pub(crate) const fn offered(kev_url: &str) -> &'static [&'static ModelSpec] {
    if kev_url.is_empty() {
        &WRITERS
    } else {
        &WITH_KEV
    }
}

/// Every model the apps offer, in the order the settings page lists them. A model that cannot be downloaded or cannot be read is not one.
pub static CATALOG: &[&ModelSpec] = offered(KEV_GGUF_URL);

/// The model with this id.
#[must_use]
pub fn find(id: &str) -> Option<&'static ModelSpec> {
    CATALOG.iter().copied().find(|m| m.id == id)
}

/// The model of a row of the page: one of the catalog, or the one an earlier version offered ([`KEV_0_6B`]), which the page shows as
/// long as its files are there.
#[must_use]
pub fn known(id: &str) -> Option<&'static ModelSpec> {
    find(id).or_else(|| (id == KEV_0_6B.id).then_some(&KEV_0_6B))
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
