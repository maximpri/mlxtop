// SPDX-License-Identifier: MIT
//! A GGUF model's facts from its header alone: what one forward pass reads,
//! its parameters and the share a token uses, its experts, the layers that
//! keep KV and the context it was trained for. Only the header is read (its
//! metadata and the tensor list); never a weight.
//!
//! A pass reads the decoder layers and the output head, and of each layer's
//! routed experts (`*_exps`) the share a token routes to. It does not read
//! the embedding lookups (`token_embd`, an n-gram table's
//! `per_layer_token_embd`), a few rows a token, nor the MTP layers a model
//! keeps for drafting (`nextn_predict_layers`, the last blocks), nor a
//! vision or audio tower.
use crate::host::Host;
use crate::model_facts::{bits_per_weight, ModelFacts};
use crate::model_variant::{ggml_block, ggml_type_name, split_files, HEADER_FIRST, HEADER_MOST};
use std::collections::BTreeMap;
use std::path::Path;

/// A metadata value, as far as facts need one: numbers, flags, text and
/// short lists of them. A long list (the tokenizer's) is passed over.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Meta {
    Number(f64),
    Flag(bool),
    Text(String),
    List(Vec<Meta>),
}

impl Meta {
    fn number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Flag(flag) => Some(f64::from(u8::from(*flag))),
            _ => None,
        }
    }
}

/// One tensor: its name, its values and its bytes on disk (unknown for a
/// type this build does not size).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tensor {
    pub(crate) name: String,
    pub(crate) values: u64,
    pub(crate) bytes: Option<u64>,
    /// Its GGML type.
    pub(crate) kind: u32,
}

/// A GGUF file's header.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Header {
    pub(crate) meta: BTreeMap<String, Meta>,
    pub(crate) tensors: Vec<Tensor>,
}

/// Lists longer than this are passed over: no fact needs one.
const LIST_MOST: u64 = 4096;

/// Why a header could not be read.
#[derive(Debug, PartialEq)]
pub(crate) enum Unread {
    /// The header goes on past the bytes given.
    Truncated,
    /// Not a GGUF header this build reads.
    Invalid,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: u64) -> Result<&[u8], Unread> {
        let n = usize::try_from(n).map_err(|_| Unread::Invalid)?;
        let end = self.at.checked_add(n).ok_or(Unread::Invalid)?;
        let taken = self.bytes.get(self.at..end).ok_or(Unread::Truncated)?;
        self.at = end;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Unread> {
        self.take(N as u64)?.try_into().map_err(|_| Unread::Invalid)
    }

    fn u32(&mut self) -> Result<u32, Unread> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, Unread> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn text(&mut self) -> Result<String, Unread> {
        let length = self.u64()?;
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }

    /// One value of GGUF type `kind`; `None` for a list passed over.
    fn value(&mut self, kind: u32) -> Result<Option<Meta>, Unread> {
        let number = |n: f64| Ok(Some(Meta::Number(n)));
        match kind {
            0 => number(f64::from(self.array::<1>()?[0])),
            1 => number(f64::from(i8::from_le_bytes(self.array()?))),
            2 => number(f64::from(u16::from_le_bytes(self.array()?))),
            3 => number(f64::from(i16::from_le_bytes(self.array()?))),
            4 => number(f64::from(self.u32()?)),
            5 => number(f64::from(i32::from_le_bytes(self.array()?))),
            6 => number(f64::from(f32::from_le_bytes(self.array()?))),
            7 => Ok(Some(Meta::Flag(self.array::<1>()?[0] != 0))),
            8 => Ok(Some(Meta::Text(self.text()?))),
            9 => {
                let element = self.u32()?;
                let count = self.u64()?;
                if element == 9 {
                    return Err(Unread::Invalid);
                }
                let mut items = Vec::new();
                for _ in 0..count {
                    let item = self.value(element)?;
                    if count <= LIST_MOST {
                        items.extend(item);
                    }
                }
                Ok((count <= LIST_MOST).then_some(Meta::List(items)))
            }
            10 => number(self.u64()? as f64),
            11 => number(i64::from_le_bytes(self.array()?) as f64),
            12 => number(f64::from_le_bytes(self.array()?)),
            _ => Err(Unread::Invalid),
        }
    }
}

/// Reads a GGUF header from the start of `bytes`.
pub(crate) fn parse(bytes: &[u8]) -> Result<Header, Unread> {
    if !bytes.starts_with(b"GGUF") {
        return Err(if b"GGUF".starts_with(bytes) {
            Unread::Truncated
        } else {
            Unread::Invalid
        });
    }
    let mut reader = Reader { bytes, at: 4 };
    let version = reader.u32()?;
    let (tensors, values) = (reader.u64()?, reader.u64()?);
    if !(2..=3).contains(&version) || tensors > 1 << 24 || values > 1 << 20 {
        return Err(Unread::Invalid);
    }
    let mut header = Header::default();
    for _ in 0..values {
        let key = reader.text()?;
        let kind = reader.u32()?;
        if let Some(value) = reader.value(kind)? {
            header.meta.insert(key, value);
        }
    }
    for _ in 0..tensors {
        let name = reader.text()?;
        let dimensions = reader.u32()?;
        if dimensions > 8 {
            return Err(Unread::Invalid);
        }
        let mut values = Some(1_u64);
        for _ in 0..dimensions {
            let extent = reader.u64()?;
            values = values.and_then(|product| product.checked_mul(extent));
        }
        let kind = reader.u32()?;
        let _offset = reader.u64()?;
        let values = values.ok_or(Unread::Invalid)?;
        // A size past u64 is no tensor a file holds: its bytes are unknown.
        let bytes = ggml_block(kind).and_then(|(block, size)| {
            (values % block == 0)
                .then(|| (values / block).checked_mul(size))
                .flatten()
        });
        header.tensors.push(Tensor {
            name,
            values,
            bytes,
            kind,
        });
    }
    Ok(header)
}

/// The header of the GGUF at `path`: a megabyte first, then twice as much
/// each time the tokenizer makes it longer, so what is read stays within a
/// few times the header (up to the end of its tensor list), and never past
/// `HEADER_MOST`.
fn read_header(host: &dyn Host, path: &Path) -> Option<Header> {
    let mut limit = HEADER_FIRST;
    loop {
        let bytes = host.read_prefix(path, limit)?;
        match parse(&bytes) {
            Ok(header) => return Some(header),
            Err(Unread::Truncated) if (bytes.len() as u64) == limit && limit < HEADER_MOST => {
                limit = (limit * 2).min(HEADER_MOST);
            }
            Err(_) => return None,
        }
    }
}

/// The facts of the GGUF model at `path`, all its split files read; `None`
/// when a file is missing or a header can't be read.
pub(crate) fn read(host: &dyn Host, path: &Path) -> Option<ModelFacts> {
    let mut whole = Header::default();
    let mut complete = true;
    for file in split_files(path) {
        match read_header(host, &file) {
            Some(header) => {
                whole.meta.extend(header.meta);
                whole.tensors.extend(header.tensors);
            }
            None => complete = false,
        }
    }
    if whole.meta.is_empty() {
        return None;
    }
    // A file of the split unread: what a pass reads is not known, though
    // the n-gram table the others hold is.
    let engram = engram(&whole);
    if !complete {
        return Some(ModelFacts {
            engram,
            ..ModelFacts::default()
        });
    }
    Some(facts(&whole).unwrap_or(ModelFacts {
        engram,
        ..ModelFacts::default()
    }))
}

/// The model's n-gram table (Engram): the metadata names its n-gram size.
/// Another model's per-layer embeddings (Gemma 3n's) are no n-gram table.
fn engram(header: &Header) -> Option<crate::model_variant::Engram> {
    header
        .meta
        .keys()
        .any(|key| key.ends_with(".ple.ngram_size"))
        .then_some(())?;
    let table = header
        .tensors
        .iter()
        .find(|tensor| tensor.name == crate::model_variant::ENGRAM_TENSOR)?;
    Some(crate::model_variant::Engram {
        tensor: table.name.clone(),
        table_type: ggml_type_name(table.kind).map(str::to_owned),
        bytes: table.bytes,
        ..Default::default()
    })
}

/// Whether `name` is an embedding lookup: a few rows a token, not read
/// whole by a pass.
fn lookup(name: &str) -> bool {
    matches!(name, "token_embd.weight" | "per_layer_token_embd.weight")
}

/// Whether `name` is a vision or audio tower's, or a projector's.
fn tower(name: &str) -> bool {
    ["v.", "mm.", "a.", "mmproj."]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The block a tensor belongs to: `blk.12.attn_k.weight` is block 12.
fn block(name: &str) -> Option<u32> {
    name.strip_prefix("blk.")?.split('.').next()?.parse().ok()
}

/// Whether `name` is a routed expert's: all of a layer's in one tensor
/// (`blk.3.ffn_up_exps.weight`), or one expert a tensor as older Mixtral
/// files have them (`blk.3.ffn_up.7.weight`).
fn expert(name: &str) -> bool {
    if name.contains("_exps.") {
        return true;
    }
    let parts: Vec<&str> = name.split('.').collect();
    matches!(parts.as_slice(), ["blk", _, ffn, number, "weight"]
        if ffn.starts_with("ffn_") && number.parse::<u32>().is_ok())
}

/// A model's facts from its header.
pub(crate) fn facts(header: &Header) -> Option<ModelFacts> {
    let architecture = match header.meta.get("general.architecture") {
        Some(Meta::Text(architecture)) if !architecture.is_empty() => architecture.clone(),
        _ => return None,
    };
    let own = |key: &str| header.meta.get(&format!("{architecture}.{key}"));
    let whole = |key: &str| {
        own(key)
            .and_then(Meta::number)
            .filter(|n| n.is_finite() && *n > 0.0 && n.fract() == 0.0)
            .map(|n| n as u64)
    };
    let small = |key: &str| whole(key).and_then(|n| u32::try_from(n).ok());
    let blocks = small("block_count")?;
    let drafting = small("nextn_predict_layers").unwrap_or(0).min(blocks);
    // The MTP layers are the last ones. No more layers than the tensors
    // name, whatever the metadata says.
    let named = header
        .tensors
        .iter()
        .filter_map(|tensor| block(&tensor.name))
        .max()
        .map_or(0, |last| last.saturating_add(1));
    let decoder = (blocks - drafting).min(named);
    let (experts, used) = (small("expert_count"), small("expert_used_count"));
    let routed = experts.zip(used).filter(|(experts, used)| used <= experts);
    let tied = !header
        .tensors
        .iter()
        .any(|tensor| tensor.name == "output.weight");

    // Sums past u64 are no model's: its facts are unknown.
    let mut parameters = 0_u64;
    let mut pass_bytes = Some(0_u64);
    let mut pass_parameters = 0_u64;
    let mut expert_bytes = Some(0_u64);
    let mut has_experts = false;
    let add = |sum: Option<u64>, n: Option<u64>| sum?.checked_add(n?);
    for tensor in &header.tensors {
        if tower(&tensor.name) {
            continue;
        }
        parameters = parameters.checked_add(tensor.values)?;
        // The embedding table is read whole as the head of a model that
        // ties the two.
        let head = tied && tensor.name == "token_embd.weight";
        if (lookup(&tensor.name) && !head)
            || block(&tensor.name).is_some_and(|block| block >= decoder)
        {
            continue;
        }
        if expert(&tensor.name) {
            has_experts = true;
            let Some((experts, used)) = routed.filter(|(experts, _)| *experts > 0) else {
                pass_bytes = None;
                continue;
            };
            // A token uses `used` of `experts`: as much of each expert tensor.
            let share =
                |n: u64| u64::try_from(u128::from(n) * u128::from(used) / u128::from(experts)).ok();
            pass_parameters = pass_parameters.checked_add(share(tensor.values)?)?;
            pass_bytes = add(pass_bytes, tensor.bytes.and_then(share));
            expert_bytes = add(expert_bytes, tensor.bytes);
        } else {
            pass_parameters = pass_parameters.checked_add(tensor.values)?;
            pass_bytes = add(pass_bytes, tensor.bytes);
        }
    }
    let pass_bytes = pass_bytes.filter(|bytes| *bytes > 0);

    // The layers that keep keys and values: those with attention keys and
    // no recurrent (SSM) state.
    let mut keeps = vec![false; decoder as usize];
    let mut recurrent = vec![false; decoder as usize];
    for tensor in &header.tensors {
        let Some(index) = block(&tensor.name).filter(|block| *block < decoder) else {
            continue;
        };
        let part = tensor.name.splitn(3, '.').nth(2).unwrap_or_default();
        if part.starts_with("ssm_") {
            recurrent[index as usize] = true;
        }
        if [
            "attn_k.weight",
            "attn_qkv.weight",
            "attn_k_b.weight",
            "attn_kv_a_mqa.weight",
        ]
        .contains(&part)
        {
            keeps[index as usize] = true;
        }
    }
    let kv_layers = keeps
        .iter()
        .zip(&recurrent)
        .filter(|(keeps, recurrent)| **keeps && !**recurrent)
        .count() as u32;
    // Keys kept compressed (a ratio above 1 on a layer that keeps them) or
    // latent attention (MLA): what a token costs is the runtime's own.
    let compressed = match own("attention.compress_ratios") {
        Some(Meta::List(ratios)) => {
            ratios
                .iter()
                .take(decoder as usize)
                .enumerate()
                .any(|(layer, ratio)| {
                    keeps.get(layer).copied().unwrap_or(false)
                        && !recurrent.get(layer).copied().unwrap_or(false)
                        && ratio.number().is_some_and(|ratio| ratio > 1.0)
                })
        }
        Some(_) => true,
        None => false,
    };
    let latent = own("attention.kv_lora_rank").is_some();
    let head_dim = match (
        small("attention.key_length"),
        small("attention.value_length"),
    ) {
        (Some(key), value) if value.is_none_or(|value| value == key) => Some(key),
        (None, None) => small("attention.head_count")
            .zip(small("embedding_length"))
            .and_then(|(heads, width)| (width % heads == 0).then_some(width / heads)),
        _ => None,
    };
    let known = !latent && kv_layers > 0;
    Some(ModelFacts {
        bytes_per_pass: pass_bytes,
        parameters: Some(parameters).filter(|n| *n > 0),
        active_parameters: pass_bytes.is_some().then_some(pass_parameters),
        bits_per_weight: pass_bytes.and_then(|bytes| bits_per_weight(bytes, pass_parameters)),
        experts: experts.filter(|_| has_experts),
        experts_per_token: used.filter(|_| has_experts),
        expert_bytes: expert_bytes.filter(|bytes| has_experts && *bytes > 0),
        kv_layers: (known && !compressed).then_some(kv_layers),
        // One number of KV heads for every layer, or unknown.
        kv_heads: small("attention.head_count_kv").filter(|_| known),
        head_dim: head_dim.filter(|_| known),
        context_trained: whole("context_length"),
        // Layers with SSM state: recurrent, which runs forward only.
        recurrent: (decoder > 0).then(|| recurrent.iter().any(|layer| *layer)),
        engram: engram(header),
        ..ModelFacts::default()
    })
}

#[cfg(test)]
#[path = "tests/gguf_facts.rs"]
mod tests;
