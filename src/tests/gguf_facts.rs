// SPDX-License-Identifier: MIT
use super::*;
use crate::test_support::*;

/// Metadata values a header carries.
enum Value<'a> {
    Text(&'a str),
    U32(u32),
    Flags(&'a [bool]),
    U32s(&'a [u32]),
    Strings(usize),
}

/// A GGUF header (never a weight): `meta`, then `tensors` as (name, shape,
/// GGML type).
fn gguf(meta: &[(&str, Value)], tensors: &[(String, Vec<u64>, u32)]) -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend((tensors.len() as u64).to_le_bytes());
    bytes.extend((meta.len() as u64).to_le_bytes());
    let string = |bytes: &mut Vec<u8>, text: &str| {
        bytes.extend((text.len() as u64).to_le_bytes());
        bytes.extend(text.as_bytes());
    };
    for (key, value) in meta {
        string(&mut bytes, key);
        match value {
            Value::Text(text) => {
                bytes.extend(8_u32.to_le_bytes());
                string(&mut bytes, text);
            }
            Value::U32(n) => {
                bytes.extend(4_u32.to_le_bytes());
                bytes.extend(n.to_le_bytes());
            }
            Value::Flags(flags) => {
                bytes.extend(9_u32.to_le_bytes());
                bytes.extend(7_u32.to_le_bytes());
                bytes.extend((flags.len() as u64).to_le_bytes());
                bytes.extend(flags.iter().map(|flag| u8::from(*flag)));
            }
            Value::U32s(numbers) => {
                bytes.extend(9_u32.to_le_bytes());
                bytes.extend(4_u32.to_le_bytes());
                bytes.extend((numbers.len() as u64).to_le_bytes());
                for n in *numbers {
                    bytes.extend(n.to_le_bytes());
                }
            }
            // A tokenizer's list: longer than any fact needs.
            Value::Strings(count) => {
                bytes.extend(9_u32.to_le_bytes());
                bytes.extend(8_u32.to_le_bytes());
                bytes.extend((*count as u64).to_le_bytes());
                for _ in 0..*count {
                    string(&mut bytes, "tok");
                }
            }
        }
    }
    for (name, shape, kind) in tensors {
        string(&mut bytes, name);
        bytes.extend((shape.len() as u32).to_le_bytes());
        for extent in shape {
            bytes.extend(extent.to_le_bytes());
        }
        bytes.extend(kind.to_le_bytes());
        bytes.extend(0_u64.to_le_bytes());
    }
    bytes
}

const F32: u32 = 0;
const Q8_0: u32 = 8;
const Q4_K: u32 = 12;
const Q5_K: u32 = 13;
const Q6_K: u32 = 14;
const IQ4_NL: u32 = 20;

/// Qwen4-35B-A3B UD-Q4_K_XL as its header lists it, the tensors a pass
/// reads with their real shapes and types: 40 decoder blocks (3 recurrent
/// to 1 attention) and the MTP block 40, 256 experts of which 8 a token,
/// the n-gram table in the second file.
fn qwen4() -> (Vec<u8>, Vec<u8>) {
    let recurrent: Vec<bool> = (0..41).map(|layer| layer % 4 != 3 && layer != 40).collect();
    let ratios: Vec<u32> = (0..41)
        .map(|layer| if layer % 4 == 3 || layer == 40 { 4 } else { 0 })
        .collect();
    let meta = [
        ("general.architecture", Value::Text("qwen4exp")),
        ("qwen4exp.block_count", Value::U32(41)),
        ("qwen4exp.nextn_predict_layers", Value::U32(1)),
        ("qwen4exp.expert_count", Value::U32(256)),
        ("qwen4exp.expert_used_count", Value::U32(8)),
        ("qwen4exp.context_length", Value::U32(1_048_576)),
        ("qwen4exp.embedding_length", Value::U32(2048)),
        ("qwen4exp.attention.head_count", Value::U32(16)),
        ("qwen4exp.attention.head_count_kv", Value::U32(2)),
        ("qwen4exp.attention.key_length", Value::U32(256)),
        ("qwen4exp.attention.value_length", Value::U32(256)),
        (
            "qwen4exp.attention.recurrent_layers",
            Value::Flags(&recurrent),
        ),
        ("qwen4exp.attention.compress_ratios", Value::U32s(&ratios)),
        ("tokenizer.ggml.tokens", Value::Strings(5000)),
    ];
    let mut tensors = Vec::new();
    let mut add =
        |name: String, shape: &[u64], kind: u32| tensors.push((name, shape.to_vec(), kind));
    add("token_embd.weight".into(), &[2048, 248_320], IQ4_NL);
    add("output.weight".into(), &[2048, 248_320], Q6_K);
    add("output_hc_down.weight".into(), &[8192, 256], Q8_0);
    add("output_hc_up.weight".into(), &[256, 8192], Q8_0);
    add("output_hc_norm.weight".into(), &[8192], F32);
    for layer in 0..41_u64 {
        let blk = |part: &str| format!("blk.{layer}.{part}");
        // unsloth's dynamic quant: the experts of 17 layers at 5 bits.
        let (gate_up, down) = if layer < 17 {
            (Q5_K, Q5_K)
        } else {
            (Q4_K, Q6_K)
        };
        add(blk("ffn_gate_exps.weight"), &[2048, 512, 256], gate_up);
        add(blk("ffn_up_exps.weight"), &[2048, 512, 256], gate_up);
        add(blk("ffn_down_exps.weight"), &[512, 2048, 256], down);
        for part in ["ffn_gate_shexp.weight", "ffn_up_shexp.weight"] {
            add(blk(part), &[2048, 512], Q8_0);
        }
        add(blk("ffn_down_shexp.weight"), &[512, 2048], Q8_0);
        add(blk("ffn_gate_inp.weight"), &[2048, 256], F32);
        for part in ["hc_attn_down_inject.weight", "hc_ffn_down_inject.weight"] {
            add(blk(part), &[8192, 260], Q8_0);
        }
        for part in ["hc_attn_up.weight", "hc_ffn_up.weight"] {
            add(blk(part), &[256, 8192], Q8_0);
        }
        if layer % 4 == 3 || layer == 40 {
            add(blk("attn_q.weight"), &[2048, 8192], Q8_0);
            add(blk("attn_k.weight"), &[2048, 512], Q8_0);
            add(blk("attn_v.weight"), &[2048, 512], Q8_0);
            add(blk("attn_output.weight"), &[4096, 2048], Q8_0);
            add(blk("indexer.q_proj.weight"), &[2048, 512], 30);
        } else {
            add(blk("attn_qkv_gate.weight"), &[2048, 12288], Q8_0);
            add(blk("ssm_out.weight"), &[4096, 2048], Q8_0);
            add(blk("ssm_conv1d.weight"), &[4, 8192], F32);
        }
    }
    add("blk.40.nextn.eh_proj.weight".into(), &[4096, 2048], Q5_K);
    let first = gguf(&meta, &tensors);
    let second = gguf(
        &[
            ("general.architecture", Value::Text("qwen4exp")),
            ("qwen4exp.ple.ngram_size", Value::U32(3)),
        ],
        &[(
            "per_layer_token_embd.weight".into(),
            vec![128, 160_003_584],
            Q8_0,
        )],
    );
    (first, second)
}

#[test]
fn qwen4s_pass_reads_its_routed_experts_and_not_its_lookups_or_mtp_layer() {
    let (first, second) = qwen4();
    let mut header = parse(&first).unwrap();
    header.tensors.extend(parse(&second).unwrap().tensors);
    let facts = facts(&header).unwrap();
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    // The server's file, every tensor counted: 2.89 GiB, 3.32B active. This
    // header leaves out a few small tensors, so a little less.
    let pass = facts.bytes_per_pass.unwrap();
    assert!((2.6..2.95).contains(&gib(pass)), "{}", gib(pass));
    let active = facts.active_parameters.unwrap() as f64 / 1e9;
    assert!((2.9..3.35).contains(&active), "{active}");
    // The table alone is 20.48B of the 56.38B; without it a pass would be
    // 20 GiB more.
    let total = facts.parameters.unwrap() as f64 / 1e9;
    assert!((54.0..56.5).contains(&total), "{total}");
    let bits = facts.bits_per_weight.unwrap();
    assert!((7.0..8.0).contains(&bits), "{bits}");
    assert_eq!(
        (facts.experts, facts.experts_per_token),
        (Some(256), Some(8))
    );
    assert!(gib(facts.expert_bytes.unwrap()) > 19.0);
    // The attention layers keep their keys compressed ×4: a token's KV is
    // the runtime's to say.
    assert_eq!(facts.kv_layers, None);
    assert_eq!((facts.kv_heads, facts.head_dim), (Some(2), Some(256)));
    assert_eq!(facts.context_trained, Some(1_048_576));
    // Its SSM layers keep recurrent state.
    assert_eq!(facts.recurrent, Some(true));
}

#[test]
fn a_split_model_is_read_from_every_file_and_a_missing_one_says_nothing() {
    let (first, second) = qwen4();
    let one = "/m/Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf";
    let two = "/m/Qwen4-35B-A3B-UD-Q4_K_XL-00002-of-00002.gguf";
    let host = FakeHost::default().blob(one, &first).blob(two, &second);
    let facts = read(&host, Path::new(one)).unwrap();
    assert!(facts.parameters.unwrap() > 54_000_000_000);
    assert_eq!(
        facts.engram.as_ref().and_then(|engram| engram.bytes),
        Some(21_760_487_424)
    );
    // The table's type from the same header: no second read for it.
    assert_eq!(
        facts
            .engram
            .as_ref()
            .and_then(|engram| engram.table_type.as_deref()),
        Some("Q8_0")
    );
    // Without its table's file, what a pass reads is not known.
    let host = FakeHost::default().blob(one, &first);
    assert_eq!(read(&host, Path::new(one)), Some(ModelFacts::default()));
    assert_eq!(read(&FakeHost::default(), Path::new(one)), None);
}

#[test]
fn a_dense_model_with_a_tied_head_reads_its_embedding_and_keeps_kv_in_every_layer() {
    let meta = [
        ("general.architecture", Value::Text("llama")),
        ("llama.block_count", Value::U32(2)),
        ("llama.context_length", Value::U32(8192)),
        ("llama.embedding_length", Value::U32(256)),
        ("llama.attention.head_count", Value::U32(8)),
        ("llama.attention.head_count_kv", Value::U32(2)),
    ];
    let mut tensors = vec![("token_embd.weight".to_owned(), vec![256, 1000], F32)];
    for layer in 0..2 {
        for part in ["attn_q", "attn_k", "attn_v", "attn_output", "ffn_up"] {
            tensors.push((format!("blk.{layer}.{part}.weight"), vec![256, 256], F32));
        }
    }
    let facts = facts(&parse(&gguf(&meta, &tensors)).unwrap()).unwrap();
    // No output.weight: the embedding is the head, read every pass.
    assert_eq!(
        facts.bytes_per_pass,
        Some((256 * 1000 + 10 * 256 * 256) * 4)
    );
    assert_eq!(facts.bits_per_weight, Some(32.0));
    assert_eq!((facts.experts, facts.expert_bytes), (None, None));
    assert_eq!(
        (facts.kv_layers, facts.kv_heads, facts.head_dim),
        (Some(2), Some(2), Some(32))
    );
    assert_eq!(facts.recurrent, Some(false));
}

#[test]
fn an_older_mixtral_with_a_tensor_per_expert_reads_the_experts_a_token_routes_to() {
    let meta = [
        ("general.architecture", Value::Text("llama")),
        ("llama.block_count", Value::U32(1)),
        ("llama.expert_count", Value::U32(8)),
        ("llama.expert_used_count", Value::U32(2)),
        ("llama.embedding_length", Value::U32(256)),
        ("llama.attention.head_count", Value::U32(8)),
    ];
    let mut tensors = vec![
        ("output.weight".to_owned(), vec![256, 1000], F32),
        ("blk.0.attn_k.weight".to_owned(), vec![256, 256], F32),
    ];
    for expert in 0..8 {
        for part in ["ffn_gate", "ffn_up", "ffn_down"] {
            tensors.push((format!("blk.0.{part}.{expert}.weight"), vec![256, 512], F32));
        }
    }
    let facts = facts(&parse(&gguf(&meta, &tensors)).unwrap()).unwrap();
    // Two of the eight experts' three tensors, not all of them.
    assert_eq!(
        facts.bytes_per_pass,
        Some((256 * 1000 + 256 * 256 + 2 * 3 * 256 * 512) * 4)
    );
    assert_eq!((facts.experts, facts.experts_per_token), (Some(8), Some(2)));
    assert_eq!(facts.expert_bytes, Some(8 * 3 * 256 * 512 * 4));
}

#[test]
fn a_corrupt_header_gives_no_facts_and_never_panics() {
    let meta = |blocks: u32| {
        [
            ("general.architecture", Value::Text("llama")),
            ("llama.block_count", Value::U32(blocks)),
        ]
    };
    let layer = vec![("blk.0.attn_k.weight".to_owned(), vec![256, 256], F32)];
    // A block count past the layers its tensors name: as many as they name.
    let facts = facts(&parse(&gguf(&meta(u32::MAX), &layer)).unwrap()).unwrap();
    assert_eq!(facts.kv_layers, Some(1));
    // A tensor whose size does not fit 64 bits: its bytes are unknown.
    let huge = vec![("blk.0.attn_k.weight".to_owned(), vec![1 << 62, 2], F32)];
    let header = parse(&gguf(&meta(1), &huge)).unwrap();
    assert_eq!(header.tensors[0].bytes, None);
    assert_eq!(super::facts(&header).unwrap().bytes_per_pass, None);
    // Parameters past 64 bits: no facts.
    let many = vec![
        ("blk.0.attn_k.weight".to_owned(), vec![1 << 62, 3], F32),
        ("blk.0.attn_q.weight".to_owned(), vec![1 << 62, 3], F32),
    ];
    assert_eq!(super::facts(&parse(&gguf(&meta(1), &many)).unwrap()), None);
}

#[test]
fn a_header_cut_short_or_not_a_gguf_is_not_read() {
    let (first, _) = qwen4();
    assert_eq!(parse(&first[..first.len() - 5]), Err(Unread::Truncated));
    assert_eq!(parse(b"GG"), Err(Unread::Truncated));
    assert_eq!(parse(b"PK\x03\x04 zip"), Err(Unread::Invalid));
}
