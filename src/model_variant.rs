// SPDX-License-Identifier: MIT
//! What makes one serving of a model differ from another: the quant it was
//! downloaded as, the type its Engram table is stored as, and a loop
//! adapter.
//!
//! A GGUF's quant is the one its file (or its folder) is named for,
//! `Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf`: the header's file type
//! calls unsloth's UD-Q4_K_XL plain Q4_K_M.
//!
//! An Engram table (Qwen4's per-layer n-gram embedding,
//! `per_layer_token_embd.weight`) is looked up a few rows a token, not read
//! whole, so a runtime may stream it from disk; its rows may be stored as
//! BF16, Q8_0, Q5_1 or IQ4_NL whatever the model's own quant, and swapping
//! the table swaps that type. Its type is read from the GGUF header of the
//! file that holds it (one of a split model's files), never its data.
//!
//! A loop adapter (Looped-Qwen4's `loop_adapter_mlx.json` and its
//! safetensors) runs a span of the model's layers more than once a token.
//! Splash takes it as `--loop-adapter DIRECTORY`; its manifest says how
//! many passes and over which layers.
use crate::host::Host;
use crate::model_facts::ModelFacts;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The tensor an Engram table is, where the runtime does not name it.
pub(crate) const ENGRAM_TENSOR: &str = "per_layer_token_embd.weight";

/// A model's Engram table.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Engram {
    /// The tensor that holds it.
    pub(crate) tensor: String,
    /// How its rows are stored, as GGUF names the type: `Q8_0`, `IQ4_NL`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) table_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bytes: Option<u64>,
    /// Streamed from disk: the bytes of it kept in memory, and the share of
    /// the rows answers looked up that were there, since the engine started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) answer_hit_rate: Option<f64>,
    /// The bytes the runtime has read of it from disk since it started, where
    /// it counts them (Splash's `streamed_table.read_bytes`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) read_bytes: Option<u64>,
    /// The reads it made of it, a row each (Splash's `read_ms.samples`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reads: Option<u64>,
}

/// A loop adapter: the passes a token makes over the layers it loops.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct LoopAdapter {
    pub(crate) passes: u32,
    /// The first and last layer each pass runs, counted from 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) layers: Option<(u32, u32)>,
}

/// The variant's words for the identity line: `UD-Q4_K_XL`, `engram
/// Q8_0`, `loop ×3`. The quant only of a GGUF named for one: an MLX model's
/// `4-bit` says less than its name.
pub(crate) fn labels(facts: &ModelFacts) -> Vec<String> {
    let quant = facts.weights_file.as_ref().and(facts.quantization.clone());
    let engram = facts
        .engram
        .as_ref()
        .and_then(|engram| engram.table_type.as_deref())
        .map(|kind| format!("engram {kind}"));
    let looped = facts
        .loop_adapter
        .as_ref()
        .map(|adapter| format!("loop ×{}", adapter.passes));
    quant.into_iter().chain(engram).chain(looped).collect()
}

/// The quant a GGUF is named for: the last part of its file name (less a
/// split's numbering), else of its folder's, that names one, with unsloth's
/// `UD-` before it: `UD-Q4_K_XL`, `Q4_K_M`, `BF16`.
pub(crate) fn gguf_quant(path: &Path) -> Option<String> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".gguf")?;
    let stem = match stem.rsplit_once("-of-") {
        Some((head, _)) => head.rsplit_once('-').map_or(head, |(base, _)| base),
        None => stem,
    };
    let folder = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    [stem, folder].into_iter().find_map(|name| {
        let parts: Vec<&str> = name.split(['-', '.']).collect();
        let at = parts.iter().rposition(|part| is_quant(part))?;
        let quant = parts[at].to_ascii_uppercase();
        Some(match at.checked_sub(1).map(|before| parts[before]) {
            Some(ud) if ud.eq_ignore_ascii_case("UD") => format!("UD-{quant}"),
            _ => quant,
        })
    })
}

/// Whether a part of a file name is a GGUF quant: `Q4_K_XL`, `IQ4_NL`,
/// `Q8_0`, `BF16`.
fn is_quant(part: &str) -> bool {
    let part = part.to_ascii_uppercase();
    if matches!(
        part.as_str(),
        "BF16" | "F16" | "F32" | "MXFP4" | "TQ1_0" | "TQ2_0"
    ) {
        return true;
    }
    let Some(rest) = part.strip_prefix("IQ").or_else(|| part.strip_prefix('Q')) else {
        return false;
    };
    let mut pieces = rest.split('_');
    let bits = pieces.next().unwrap_or_default();
    matches!(bits.as_bytes(), [b'1'..=b'8'])
        && pieces.all(|piece| !piece.is_empty() && piece.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// What Diagnostics says of the variant, each line only when known.
pub(crate) fn lines(facts: &ModelFacts) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(engram) = &facts.engram {
        let mut parts = vec![match &engram.table_type {
            Some(kind) => format!("{kind} n-gram table"),
            None => "n-gram table".to_owned(),
        }];
        if let Some(bytes) = engram.bytes {
            parts[0].push_str(&format!(", {}", crate::formatting::bytes(bytes)));
        }
        if let Some(cache) = engram.cache_bytes {
            let hits = engram
                .answer_hit_rate
                .map(|rate| format!(", {:.0}% of answer lookups hit", rate * 100.0))
                .unwrap_or_default();
            parts.push(format!(
                "streamed from disk, {} cached{hits}",
                crate::formatting::bytes(cache)
            ));
        }
        lines.push(format!("Engram: {}", parts.join(" · ")));
    }
    if let Some(adapter) = &facts.loop_adapter {
        let over = adapter
            .layers
            .map(|(first, last)| format!(" over layers {first}–{last}"))
            .unwrap_or_default();
        let passes = if adapter.passes == 1 {
            "pass"
        } else {
            "passes"
        };
        lines.push(format!("Loop adapter: {} {passes}{over}", adapter.passes));
    }
    lines
}

/// A tensor as a GGUF header describes it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GgufTensor {
    pub(crate) type_name: String,
    /// Its bytes, worked out from its shape and type; unknown for a type
    /// this build does not size.
    pub(crate) bytes: Option<u64>,
}

/// What a header read so far says of a tensor.
enum Found {
    Tensor(GgufTensor),
    Absent,
    /// The header goes on past the bytes read.
    Truncated,
}

/// How much of a GGUF file is read at first, and at most: a file that
/// holds only a table has a header of a few kilobytes, one with the
/// tokenizer a few megabytes.
pub(crate) const HEADER_FIRST: u64 = 1 << 20;
pub(crate) const HEADER_MOST: u64 = 64 << 20;

/// Tensor `name` in the GGUF at `path`, or in another file of its split
/// (`…-00001-of-00002.gguf`): the last files first, since a split model
/// keeps its Engram table in its last.
pub(crate) fn gguf_tensor(host: &dyn Host, path: &Path, name: &str) -> Option<GgufTensor> {
    split_files(path)
        .iter()
        .find_map(|file| gguf_tensor_in(host, file, name))
}

/// The files of the split `path` belongs to, the last first; `path` alone
/// when it is not split.
pub(crate) fn split_files(path: &Path) -> Vec<PathBuf> {
    let split = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| {
            let stem = name.strip_suffix(".gguf")?;
            let (head, count) = stem.rsplit_once("-of-")?;
            let (base, _) = head.rsplit_once('-')?;
            let count: u32 = count
                .parse()
                .ok()
                .filter(|count| (1..=999).contains(count))?;
            Some((base.to_owned(), count, count.to_string().len().max(5)))
        });
    match split {
        Some((base, count, width)) => (1..=count)
            .rev()
            .map(|n| path.with_file_name(format!("{base}-{n:0width$}-of-{count:0width$}.gguf")))
            .collect(),
        None => vec![path.to_owned()],
    }
}

fn gguf_tensor_in(host: &dyn Host, path: &Path, name: &str) -> Option<GgufTensor> {
    for limit in [HEADER_FIRST, HEADER_MOST] {
        let bytes = host.read_prefix(path, limit)?;
        match find_tensor(&bytes, name) {
            Found::Tensor(tensor) => return Some(tensor),
            Found::Absent => return None,
            // A file shorter than the bytes asked for was read whole.
            Found::Truncated if (bytes.len() as u64) < limit => return None,
            Found::Truncated => {}
        }
    }
    None
}

/// Reads a GGUF header from its start.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: u64) -> Option<&[u8]> {
        let end = self.at.checked_add(usize::try_from(n).ok()?)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<&[u8]> {
        let length = self.u64()?;
        self.take(length)
    }
}

/// The fixed size of a GGUF metadata value type; `None` for a string or
/// an array, which say their own length.
fn value_size(kind: u32) -> Option<u64> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

/// Past one metadata value of type `kind`; `None` past the bytes read, an
/// `Err` for a type GGUF does not have.
fn skip_value(reader: &mut Reader, kind: u32) -> Result<Option<()>, ()> {
    if let Some(size) = value_size(kind) {
        return Ok(reader.take(size).map(|_| ()));
    }
    match kind {
        8 => Ok(reader.string().map(|_| ())),
        9 => {
            let Some(element) = reader.u32() else {
                return Ok(None);
            };
            let Some(count) = reader.u64() else {
                return Ok(None);
            };
            if let Some(size) = value_size(element) {
                return Ok(count
                    .checked_mul(size)
                    .and_then(|n| reader.take(n))
                    .map(|_| ()));
            }
            if element != 8 {
                return Err(());
            }
            for _ in 0..count {
                if reader.string().is_none() {
                    return Ok(None);
                }
            }
            Ok(Some(()))
        }
        _ => Err(()),
    }
}

fn find_tensor(bytes: &[u8], name: &str) -> Found {
    if !bytes.starts_with(b"GGUF") {
        return if b"GGUF".starts_with(bytes) {
            Found::Truncated
        } else {
            Found::Absent
        };
    }
    let mut reader = Reader { bytes, at: 4 };
    let header = (|| Some((reader.u32()?, reader.u64()?, reader.u64()?)))();
    let Some((version, tensors, values)) = header else {
        return Found::Truncated;
    };
    if !(2..=3).contains(&version) || tensors > 1 << 24 || values > 1 << 20 {
        return Found::Absent;
    }
    for _ in 0..values {
        let Some(kind) = reader.string().map(|_| ()).and_then(|()| reader.u32()) else {
            return Found::Truncated;
        };
        match skip_value(&mut reader, kind) {
            Ok(Some(())) => {}
            Ok(None) => return Found::Truncated,
            Err(()) => return Found::Absent,
        }
    }
    for _ in 0..tensors {
        let Some(tensor) = reader.string().map(<[u8]>::to_vec) else {
            return Found::Truncated;
        };
        let Some(dimensions) = reader.u32() else {
            return Found::Truncated;
        };
        if dimensions > 8 {
            return Found::Absent;
        }
        let mut shape = Vec::new();
        for _ in 0..dimensions {
            let Some(extent) = reader.u64() else {
                return Found::Truncated;
            };
            shape.push(extent);
        }
        let (Some(kind), Some(_offset)) = (reader.u32(), reader.u64()) else {
            return Found::Truncated;
        };
        if tensor == name.as_bytes() {
            let Some(type_name) = ggml_type_name(kind) else {
                return Found::Absent;
            };
            let values = shape
                .iter()
                .try_fold(1_u64, |product, extent| product.checked_mul(*extent));
            let bytes = values
                .zip(ggml_block(kind))
                .and_then(|(values, (block, size))| {
                    (values % block == 0).then(|| values / block * size)
                });
            return Found::Tensor(GgufTensor {
                type_name: type_name.to_owned(),
                bytes,
            });
        }
    }
    Found::Absent
}

/// GGML's name for tensor type `kind`.
pub(crate) fn ggml_type_name(kind: u32) -> Option<&'static str> {
    Some(match kind {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        6 => "Q5_0",
        7 => "Q5_1",
        8 => "Q8_0",
        9 => "Q8_1",
        10 => "Q2_K",
        11 => "Q3_K",
        12 => "Q4_K",
        13 => "Q5_K",
        14 => "Q6_K",
        15 => "Q8_K",
        16 => "IQ2_XXS",
        17 => "IQ2_XS",
        18 => "IQ3_XXS",
        19 => "IQ1_S",
        20 => "IQ4_NL",
        21 => "IQ3_S",
        22 => "IQ2_S",
        23 => "IQ4_XS",
        24 => "I8",
        25 => "I16",
        26 => "I32",
        27 => "I64",
        28 => "F64",
        29 => "IQ1_M",
        30 => "BF16",
        34 => "TQ1_0",
        35 => "TQ2_0",
        39 => "MXFP4",
        _ => return None,
    })
}

/// Values a block of type `kind` holds, and its bytes.
pub(crate) fn ggml_block(kind: u32) -> Option<(u64, u64)> {
    Some(match kind {
        0 => (1, 4),
        1 | 30 => (1, 2),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        9 => (32, 36),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        15 => (256, 292),
        16 => (256, 66),
        17 => (256, 74),
        18 => (256, 98),
        19 => (256, 50),
        20 => (32, 18),
        21 => (256, 110),
        22 => (256, 82),
        23 => (256, 136),
        24 => (1, 1),
        25 => (1, 2),
        26 => (1, 4),
        27 | 28 => (1, 8),
        29 => (256, 56),
        34 => (256, 54),
        35 => (256, 66),
        39 => (32, 17),
        _ => return None,
    })
}

/// The GGUF a llama.cpp server was started with: `-m PATH`, `--model PATH`
/// or `--model=PATH`, an absolute path that names a `.gguf`.
pub(crate) fn model_file(command: &str) -> Option<PathBuf> {
    [" -m ", " --model ", " --model="].iter().find_map(|flag| {
        let (_, rest) = command.split_once(flag)?;
        // A path may hold spaces; the next option ends it.
        let value = rest.split(" -").next()?.trim();
        (value.starts_with('/') && value.ends_with(".gguf")).then(|| PathBuf::from(value))
    })
}

/// The model directory a local MLX or Splash server was started with:
/// `server.server PATH`, `serve-native PATH`, `--model-dir PATH` or an
/// absolute `--model PATH` that is not a `.gguf`.
pub(crate) fn model_dir(command: &str) -> Option<PathBuf> {
    if let Some((_, rest)) = command.split_once(" -m server.server ") {
        let value = rest.split(" --").next()?.trim();
        if value.starts_with('/') && !value.ends_with(".gguf") {
            return Some(PathBuf::from(value));
        }
    }
    if let Some((_, rest)) = command.split_once(" serve-native ") {
        let value = rest.split(" --").next()?.split(" auto").next()?.trim();
        if value.starts_with('/') && !value.ends_with(".gguf") {
            return Some(PathBuf::from(value));
        }
    }
    [" --model-dir ", " --model-dir=", " --model ", " --model="]
        .iter()
        .find_map(|flag| {
            let (_, rest) = command.split_once(flag)?;
            let value = rest.split(" -").next()?.trim();
            (value.starts_with('/') && !value.ends_with(".gguf")).then(|| PathBuf::from(value))
        })
}

/// The Engram n-gram table's quantization from an MLX / Splash `config.json`:
/// reads per-layer `quantization` overrides whose keys mention `ngram`,
/// `engram` or `per_layer_token_embd`, falling back to the top-level
/// `quantization` default or unquantized dtype (`BF16`/`FP16`).
pub(crate) fn config_engram_type(host: &dyn Host, dir: &Path) -> Option<String> {
    let text = host.read_file(&dir.join("config.json"))?;
    let config: Value = serde_json::from_str(&text).ok()?;
    let quant = config
        .get("quantization")
        .or_else(|| config.get("quantization_config"))
        .and_then(Value::as_object);
    if let Some(quant) = quant {
        let default_bits = quant.get("bits").and_then(Value::as_u64);
        let default_group = quant.get("group_size").and_then(Value::as_u64);
        let mut overrides: Vec<(u64, Option<u64>)> = quant
            .iter()
            .filter(|(key, value)| {
                value.is_object() && {
                    let lower = key.to_ascii_lowercase();
                    lower.contains("ngram")
                        || lower.contains("engram")
                        || lower.contains("per_layer_token_embd")
                }
            })
            .filter_map(|(_, value)| {
                let bits = value.get("bits").and_then(Value::as_u64).or(default_bits)?;
                let group = value
                    .get("group_size")
                    .and_then(Value::as_u64)
                    .or(default_group);
                Some((bits, group))
            })
            .collect();
        overrides.sort_unstable();
        overrides.dedup();
        let format_bits = |bits: u64, group: Option<u64>| match group {
            Some(group) if group > 0 => format!("{bits}-bit g{group}"),
            _ => format!("{bits}-bit"),
        };
        if let [(bits, group)] = overrides.as_slice() {
            return Some(format_bits(*bits, *group));
        }
        if !overrides.is_empty() {
            let bits: Vec<u64> = overrides.iter().map(|(b, _)| *b).collect();
            if bits.iter().all(|b| *b == bits[0]) {
                return Some(format!("{}-bit", bits[0]));
            }
        }
        if let Some(bits) = default_bits {
            return Some(format_bits(bits, default_group));
        }
    }
    let dtype = config
        .get("torch_dtype")
        .or_else(|| config.get("dtype"))
        .and_then(Value::as_str)?;
    match dtype.to_ascii_lowercase().as_str() {
        "bfloat16" | "bf16" => Some("BF16".into()),
        "float16" | "fp16" | "f16" => Some("FP16".into()),
        _ => None,
    }
}

/// The directory a process was given with `--loop-adapter`: what follows
/// the flag up to the next option, so a path with spaces is whole.
pub(crate) fn loop_adapter_dir(command: &str) -> Option<PathBuf> {
    let (_, rest) = command.split_once(" --loop-adapter")?;
    let rest = rest.strip_prefix('=').or_else(|| rest.strip_prefix(' '))?;
    let value = rest.split(" --").next()?.trim();
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// The loop adapter whose manifest, `loop_adapter_mlx.json`, is in `dir`.
pub(crate) fn loop_adapter(host: &dyn Host, dir: &Path) -> Option<LoopAdapter> {
    let manifest: Value =
        serde_json::from_str(&host.read_file(&dir.join("loop_adapter_mlx.json"))?).ok()?;
    let number = |field: &str| {
        manifest
            .get(field)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let passes = number("num_passes").filter(|passes| *passes > 0)?;
    // `core_end` is the first layer after the span.
    let layers = number("core_start")
        .zip(number("core_end"))
        .filter(|(start, end)| start < end)
        .map(|(start, end)| (start, end - 1));
    Some(LoopAdapter { passes, layers })
}

/// A lookup's answer, with when its files last changed: looked up again
/// only when one of them changes.
type Read<K, T> = (K, Vec<Option<SystemTime>>, Option<T>);

/// The variants found, each looked up again only when its files change: a
/// monitor polls every second.
#[derive(Debug, Default)]
pub(crate) struct Variants {
    tables: Vec<Read<(PathBuf, String), GgufTensor>>,
    config_tables: Vec<Read<PathBuf, String>>,
    adapters: Vec<Read<PathBuf, LoopAdapter>>,
    headers: Vec<Read<PathBuf, ModelFacts>>,
}

/// Lookups remembered at once: the model serving and a switch.
const REMEMBERED: usize = 4;

fn remember<K: PartialEq + Clone, T: Clone>(
    reads: &mut Vec<Read<K, T>>,
    key: &K,
    stamp: Vec<Option<SystemTime>>,
    read: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if let Some((_, _, value)) = reads
        .iter()
        .find(|(known, at, _)| known == key && *at == stamp)
    {
        return value.clone();
    }
    let value = read();
    reads.retain(|(known, _, _)| known != key);
    reads.push((key.clone(), stamp, value.clone()));
    if reads.len() > REMEMBERED {
        reads.remove(0);
    }
    value
}

impl Variants {
    /// Complete `facts` of a model a local Splash serves: the type and size
    /// of its Engram table from the GGUF that holds it, and the loop adapter
    /// one of `commands` (its engine's) was started with.
    pub(crate) fn complete(&mut self, facts: &mut ModelFacts, commands: &[&str], host: &dyn Host) {
        if let Some(file) = facts.weights_file.clone() {
            if facts.quantization.is_none() {
                facts.quantization = gguf_quant(&file);
            }
            // What a pass reads and the rest of the model's shape, from
            // its header.
            let stamp = split_files(&file)
                .iter()
                .map(|file| host.modified(file))
                .collect();
            if let Some(read) = remember(&mut self.headers, &file, stamp, || {
                crate::gguf_facts::read(host, &file)
            }) {
                merge_gguf(facts, read);
            }
            // The type of an n-gram table the runtime or the header names,
            // read again only when the header read above did not give it.
            if let Some(tensor) = facts
                .engram
                .as_ref()
                .filter(|engram| engram.table_type.is_none())
                .map(|engram| engram.tensor.clone())
            {
                // A table swapped by hand changes the split's last file only.
                let stamp = split_files(&file)
                    .iter()
                    .map(|file| host.modified(file))
                    .collect();
                let key = (file, tensor);
                let found = remember(&mut self.tables, &key, stamp, || {
                    gguf_tensor(host, &key.0, &key.1)
                });
                if let (Some(found), Some(engram)) = (found, facts.engram.as_mut()) {
                    engram.table_type = Some(found.type_name);
                    engram.bytes = engram.bytes.or(found.bytes);
                }
            }
        }
        if facts
            .engram
            .as_ref()
            .is_some_and(|engram| engram.table_type.is_none())
        {
            for dir in commands.iter().filter_map(|command| model_dir(command)) {
                let stamp = vec![host.modified(&dir.join("config.json"))];
                if let Some(kind) = remember(&mut self.config_tables, &dir, stamp, || {
                    config_engram_type(host, &dir)
                }) {
                    if let Some(engram) = facts.engram.as_mut() {
                        engram.table_type = Some(kind);
                    }
                    break;
                }
            }
        }
        if let Some(dir) = commands
            .iter()
            .find_map(|command| loop_adapter_dir(command))
        {
            let stamp = vec![host.modified(&dir.join("loop_adapter_mlx.json"))];
            facts.loop_adapter =
                remember(&mut self.adapters, &dir, stamp, || loop_adapter(host, &dir));
        }
    }
}

/// A GGUF header's facts into a runtime's: what a pass reads, the share of
/// the parameters it uses and its bits per weight come from the header,
/// which counts the experts a token routes to and leaves the lookups out;
/// the rest fills only what the runtime left unknown.
fn merge_gguf(facts: &mut ModelFacts, read: ModelFacts) {
    if read.bytes_per_pass.is_some() {
        facts.bytes_per_pass = read.bytes_per_pass;
        facts.active_parameters = read.active_parameters;
        facts.bits_per_weight = read.bits_per_weight;
    }
    facts.parameters = facts.parameters.or(read.parameters);
    facts.experts = facts.experts.or(read.experts);
    facts.experts_per_token = facts.experts_per_token.or(read.experts_per_token);
    facts.expert_bytes = facts.expert_bytes.or(read.expert_bytes);
    facts.kv_layers = facts.kv_layers.or(read.kv_layers);
    facts.kv_heads = facts.kv_heads.or(read.kv_heads);
    facts.head_dim = facts.head_dim.or(read.head_dim);
    facts.context_trained = facts.context_trained.or(read.context_trained);
    facts.recurrent = facts.recurrent.or(read.recurrent);
    match (facts.engram.as_mut(), read.engram) {
        (None, read) => facts.engram = read,
        // The table the runtime names: its type and size from the header.
        (Some(engram), Some(read)) if engram.tensor == read.tensor => {
            engram.table_type = engram.table_type.take().or(read.table_type);
            engram.bytes = engram.bytes.or(read.bytes);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "tests/model_variant.rs"]
mod tests;
