//! Re-packs a GGUF file into a smaller type: the matrices of the layers and the token embedding are quantized, everything else (the
//! norms, the Kev head) keeps its type. The converter of Kev writes f16, this makes the files the store ships.
//!
//! The quantizer is the one of candle, which follows the reference quantizer of ggml (`quantize_row_q8_0`, `quantize_row_q4_K`,
//! `quantize_row_q6_K`), without an importance matrix.

use std::{fs::File, path::Path};

use candle_core::{
    quantized::{
        gguf_file::{self, Content, Value},
        GgmlDType, QTensor,
    },
    Device, Result,
};

/// What the matrices become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// 8 bits per weight in blocks of 32 (about 8.5 bits per weight).
    Q8_0,
    /// 4-bit k-quants (Q4_K, about 4.5 bits per weight); `attn_v` and `ffn_down` get 6 bits (Q6_K). The layout idea of llama.cpp's
    /// `Q4_K_M`, applied to every layer.
    Q4K,
}

impl Scheme {
    /// Reads the name used on a command line.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "q8_0" => Some(Self::Q8_0),
            "q4k" => Some(Self::Q4K),
            _ => None,
        }
    }

    /// `general.file_type` of the GGUF format for this scheme.
    fn file_type(self) -> u32 {
        match self {
            Self::Q8_0 => 7,
            Self::Q4K => 15,
        }
    }
}

/// What a re-pack wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackReport {
    pub tensors: usize,
    pub quantized: usize,
    /// Bytes of all tensors in the new file (without the header).
    pub tensor_bytes: u64,
}

/// The type of a tensor after the re-pack, `None` when it keeps its own.
pub(crate) fn target(name: &str, dims: &[usize], scheme: Scheme) -> Option<GgmlDType> {
    let matrix = dims.len() == 2 && name.ends_with(".weight") && !name.starts_with("kev.");
    let named = name == "token_embd.weight" || (name.contains(".attn_") && !name.contains("_norm")) || (name.contains(".ffn_") && !name.contains("_norm"));
    if !(matrix && named) {
        return None;
    }
    let columns = dims[1];
    let wanted = match scheme {
        Scheme::Q8_0 => GgmlDType::Q8_0,
        Scheme::Q4K if name.contains(".attn_v.") || name.contains(".ffn_down.") => GgmlDType::Q6K,
        Scheme::Q4K => GgmlDType::Q4K,
    };
    // a k-quant block holds 256 weights of a row, a Q8_0 block 32
    if columns.is_multiple_of(wanted.block_size()) {
        Some(wanted)
    } else if columns.is_multiple_of(GgmlDType::Q8_0.block_size()) {
        Some(GgmlDType::Q8_0)
    } else {
        None
    }
}

/// Reads `input`, writes `output` with the matrices in `scheme`.
///
/// # Errors
///
/// A file cannot be read or written, or a tensor cannot be quantized.
pub fn pack(input: &Path, output: &Path, scheme: Scheme) -> Result<PackReport> {
    let mut file = File::open(input)?;
    let content = Content::read(&mut file)?;
    let device = Device::Cpu;
    let mut names: Vec<&String> = content.tensor_infos.keys().collect();
    names.sort();
    let mut tensors: Vec<(String, QTensor)> = Vec::with_capacity(names.len());
    let mut quantized = 0usize;
    for name in names {
        let tensor = content.tensor(&mut file, name, &device)?;
        let packed = match target(name, tensor.shape().dims(), scheme) {
            Some(dtype) if dtype != tensor.dtype() => {
                quantized += 1;
                QTensor::quantize(&tensor.dequantize(&device)?, dtype)?
            }
            _ => tensor,
        };
        tensors.push((name.clone(), packed));
    }
    let mut meta: Vec<(&str, Value)> = content.metadata.iter().filter(|(k, _)| k.as_str() != "general.file_type").map(|(k, v)| (k.as_str(), v.clone())).collect();
    meta.sort_by(|a, b| a.0.cmp(b.0));
    meta.push(("general.file_type", Value::U32(scheme.file_type())));
    let meta_refs: Vec<(&str, &Value)> = meta.iter().map(|(k, v)| (*k, v)).collect();
    let tensor_refs: Vec<(&str, &QTensor)> = tensors.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let mut out = std::io::BufWriter::new(File::create(output)?);
    gguf_file::write(&mut out, &meta_refs, &tensor_refs)?;
    let tensor_bytes = tensors.iter().map(|(_, t)| t.storage_size_in_bytes() as u64).sum();
    Ok(PackReport { tensors: tensors.len(), quantized, tensor_bytes })
}

#[cfg(test)]
#[path = "pack_test.rs"]
mod pack_test;
