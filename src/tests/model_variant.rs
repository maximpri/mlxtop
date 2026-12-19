// SPDX-License-Identifier: MIT
use super::*;
use crate::test_support::*;

/// A GGUF header: metadata of each kind a real one carries (a string, a
/// number, an array of strings as the tokenizer's, one of numbers), then
/// `tensors` as (name, shape, type).
fn gguf(tensors: &[(&str, &[u64], u32)]) -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend((tensors.len() as u64).to_le_bytes());
    bytes.extend(4_u64.to_le_bytes());
    let string = |bytes: &mut Vec<u8>, text: &str| {
        bytes.extend((text.len() as u64).to_le_bytes());
        bytes.extend(text.as_bytes());
    };
    string(&mut bytes, "general.architecture");
    bytes.extend(8_u32.to_le_bytes());
    string(&mut bytes, "qwen4exp");
    string(&mut bytes, "qwen4exp.ple.ngram_size");
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend(3_u32.to_le_bytes());
    string(&mut bytes, "tokenizer.ggml.tokens");
    bytes.extend(9_u32.to_le_bytes());
    bytes.extend(8_u32.to_le_bytes());
    bytes.extend(3_u64.to_le_bytes());
    for token in ["<s>", "New", " York"] {
        string(&mut bytes, token);
    }
    string(&mut bytes, "qwen4exp.ple.head_vocab_sizes");
    bytes.extend(9_u32.to_le_bytes());
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend(2_u64.to_le_bytes());
    bytes.extend(10_000_019_u32.to_le_bytes());
    bytes.extend(10_000_079_u32.to_le_bytes());
    for (name, shape, kind) in tensors {
        string(&mut bytes, name);
        bytes.extend((shape.len() as u32).to_le_bytes());
        for extent in *shape {
            bytes.extend(extent.to_le_bytes());
        }
        bytes.extend(kind.to_le_bytes());
        bytes.extend(0_u64.to_le_bytes());
    }
    bytes
}

/// Qwen4-35B-A3B's table: 128 values a row, 160,003,584 rows.
const TABLE: &[u64] = &[128, 160_003_584];

#[test]
fn a_gguf_header_names_the_tables_type_and_its_bytes_follow_from_its_shape() {
    let header = gguf(&[
        ("token_embd.weight", &[2048, 248_320], 12),
        (ENGRAM_TENSOR, TABLE, 8),
    ]);
    let Found::Tensor(table) = find_tensor(&header, ENGRAM_TENSOR) else {
        panic!("the table is in the header");
    };
    // The Q8_0 file unsloth ships: 21.76 GB.
    assert_eq!(table.type_name, "Q8_0");
    assert_eq!(table.bytes, Some(21_760_487_424));
    for (kind, name, bytes) in [
        (30, "BF16", 40_960_917_504_u64),
        (7, "Q5_1", 15_360_344_064),
        (20, "IQ4_NL", 11_520_258_048),
    ] {
        let Found::Tensor(table) =
            find_tensor(&gguf(&[(ENGRAM_TENSOR, TABLE, kind)]), ENGRAM_TENSOR)
        else {
            panic!("{name}");
        };
        assert_eq!((table.type_name.as_str(), table.bytes), (name, Some(bytes)));
    }
    assert!(matches!(
        find_tensor(&header, "output.weight"),
        Found::Absent
    ));
    assert!(matches!(
        find_tensor(&header[..header.len() - 3], ENGRAM_TENSOR),
        Found::Truncated
    ));
    assert!(matches!(
        find_tensor(b"PK\x03\x04 not a gguf", ENGRAM_TENSOR),
        Found::Absent
    ));
    // A type this build does not know names no type.
    assert!(matches!(
        find_tensor(&gguf(&[(ENGRAM_TENSOR, TABLE, 99)]), ENGRAM_TENSOR),
        Found::Absent
    ));
}

#[test]
fn a_split_models_table_is_looked_for_in_its_last_file_first() {
    let first = "/m/UD-Q4_K_XL/Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf";
    let last = "/m/UD-Q4_K_XL/Qwen4-35B-A3B-UD-Q4_K_XL-00002-of-00002.gguf";
    assert_eq!(
        split_files(Path::new(first)),
        [PathBuf::from(last), PathBuf::from(first)]
    );
    assert_eq!(
        split_files(Path::new("/m/model-Q8_0.gguf")),
        [PathBuf::from("/m/model-Q8_0.gguf")]
    );
    // The table file read whole, the first file never.
    let host = FakeHost::default()
        .blob(first, &gguf(&[("token_embd.weight", &[2048, 248_320], 12)]))
        .blob(last, &gguf(&[(ENGRAM_TENSOR, TABLE, 20)]));
    let table = gguf_tensor(&host, Path::new(first), ENGRAM_TENSOR).unwrap();
    assert_eq!(table.type_name, "IQ4_NL");
    assert!(
        host.calls().iter().all(|call| !call.contains("00001")),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        gguf_tensor(&host, Path::new("/m/gone.gguf"), ENGRAM_TENSOR),
        None
    );
}

#[test]
fn a_header_longer_than_the_first_read_is_read_again_further() {
    // A tokenizer of a few megabytes before the tensors.
    let mut header = b"GGUF".to_vec();
    header.extend(3_u32.to_le_bytes());
    header.extend(1_u64.to_le_bytes());
    header.extend(1_u64.to_le_bytes());
    let long = "x".repeat(2 << 20);
    header.extend(4_u64.to_le_bytes());
    header.extend(b"long");
    header.extend(8_u32.to_le_bytes());
    header.extend((long.len() as u64).to_le_bytes());
    header.extend(long.as_bytes());
    header.extend((ENGRAM_TENSOR.len() as u64).to_le_bytes());
    header.extend(ENGRAM_TENSOR.as_bytes());
    header.extend(2_u32.to_le_bytes());
    header.extend(128_u64.to_le_bytes());
    header.extend(160_003_584_u64.to_le_bytes());
    header.extend(8_u32.to_le_bytes());
    header.extend(0_u64.to_le_bytes());
    let host = FakeHost::default().blob("/m/one.gguf", &header);
    let table = gguf_tensor(&host, Path::new("/m/one.gguf"), ENGRAM_TENSOR).unwrap();
    assert_eq!(table.type_name, "Q8_0");
    assert_eq!(
        host.calls(),
        [
            format!("prefix /m/one.gguf {HEADER_FIRST}"),
            format!("prefix /m/one.gguf {HEADER_MOST}")
        ]
    );
}

/// The manifest Looped-Qwen4-35B-A3B ships for three passes.
const LOOPED_T3: &str = r#"{
  "format": "mlx_serve_looped_qwen4_exp_v1",
  "num_passes": 3,
  "core_start": 12,
  "core_end": 28,
  "hc_count": 4,
  "mixer_layers": [15, 19, 23, 27],
  "max_trained_passes": 3,
  "dtype": "bfloat16"
}"#;

#[test]
fn a_loop_adapter_is_the_folder_the_engine_was_given_and_its_manifest() {
    let engine = "/opt/homebrew/Cellar/splash/1.7.7/libexec/engine/splash serve-native \
        /Users/me/Library/Application Support/Splash/models/.resolved/9679 auto auto \
        --loop-adapter /Users/me/Looped Qwen4/mlx/default_t3 --verify-rows all";
    assert_eq!(
        loop_adapter_dir(engine),
        Some(PathBuf::from("/Users/me/Looped Qwen4/mlx/default_t3"))
    );
    assert_eq!(
        loop_adapter_dir("splash serve-native /m auto auto --loop-adapter=/a/t2"),
        Some(PathBuf::from("/a/t2"))
    );
    assert_eq!(loop_adapter_dir("splash serve-native /m auto auto"), None);
    assert_eq!(
        loop_adapter_dir("splash serve-native /m --loop-adapter "),
        None
    );
    let host = FakeHost::default().file("/a/t3/loop_adapter_mlx.json", LOOPED_T3);
    assert_eq!(
        loop_adapter(&host, Path::new("/a/t3")),
        Some(LoopAdapter {
            passes: 3,
            layers: Some((12, 27))
        })
    );
    let host = FakeHost::default().file("/a/t0/loop_adapter_mlx.json", r#"{"num_passes": 0}"#);
    assert_eq!(loop_adapter(&host, Path::new("/a/t0")), None);
}

#[test]
fn a_splash_model_gets_its_tables_type_and_its_loop_adapter_read_once() {
    let first = "/m/Q-UD-Q4_K_XL-00001-of-00002.gguf";
    let last = "/m/Q-UD-Q4_K_XL-00002-of-00002.gguf";
    let host = FakeHost::default()
        .blob(last, &gguf(&[(ENGRAM_TENSOR, TABLE, 8)]))
        .file("/a/t3/loop_adapter_mlx.json", LOOPED_T3);
    // What Splash's status says of the table it streams.
    let streamed = ModelFacts {
        engram: Some(Engram {
            tensor: ENGRAM_TENSOR.into(),
            bytes: Some(21_760_487_424),
            cache_bytes: Some(352_845_824),
            answer_hit_rate: Some(0.6636),
            ..Engram::default()
        }),
        weights_file: Some(PathBuf::from(first)),
        ..ModelFacts::default()
    };
    let engine = "splash serve-native /m auto auto --loop-adapter /a/t3";
    let mut variants = Variants::default();
    let mut facts = streamed.clone();
    variants.complete(&mut facts, &[engine], &host);
    assert_eq!(labels(&facts), ["UD-Q4_K_XL", "engram Q8_0", "loop ×3"]);
    assert_eq!(facts.quantization.as_deref(), Some("UD-Q4_K_XL"));
    assert_eq!(
        lines(&facts),
        [
            "Engram: Q8_0 n-gram table, 20.3 GiB · streamed from disk, 336.5 MiB cached, 66% of answer lookups hit",
            "Loop adapter: 3 passes over layers 12–27",
        ]
    );
    let reads = host.calls().len();
    let mut again = streamed.clone();
    variants.complete(&mut again, &[engine], &host);
    assert_eq!(again, facts);
    assert_eq!(host.calls().len(), reads, "nothing changed, nothing read");
    // A table swapped by hand is read again.
    host.modified_at(
        last,
        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(60),
    );
    variants.complete(&mut streamed.clone(), &[engine], &host);
    assert!(host.calls().len() > reads);
    // A model loaded whole names its table without Splash: no cache, no
    // claim where it is held; without a loop adapter, none.
    let mut whole = ModelFacts {
        weights_file: Some(PathBuf::from(first)),
        ..ModelFacts::default()
    };
    variants.complete(&mut whole, &["splash serve-native /m auto auto"], &host);
    assert_eq!(labels(&whole), ["UD-Q4_K_XL", "engram Q8_0"]);
    assert_eq!(lines(&whole), ["Engram: Q8_0 n-gram table, 20.3 GiB"]);
    // A model without a table, or without a file to read, has none.
    let mut plain = ModelFacts {
        weights_file: Some(PathBuf::from("/m/plain.gguf")),
        ..ModelFacts::default()
    };
    variants.complete(&mut plain, &[], &host);
    assert!(lines(&plain).is_empty());
    assert!(labels(&plain).is_empty(), "named for no quant");
    // An MLX model's quantization is not a GGUF's quant.
    let mlx = ModelFacts {
        quantization: Some("4-bit".into()),
        ..ModelFacts::default()
    };
    assert!(labels(&mlx).is_empty());
    let one = ModelFacts {
        loop_adapter: Some(LoopAdapter {
            passes: 1,
            layers: None,
        }),
        ..ModelFacts::default()
    };
    assert_eq!(lines(&one), ["Loop adapter: 1 pass"]);
}

#[test]
fn a_ggufs_quant_is_the_one_its_file_or_folder_is_named_for() {
    for (path, quant) in [
        (
            "/m/UD-Q4_K_XL/Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf",
            Some("UD-Q4_K_XL"),
        ),
        ("/m/gemma-3-27b-it-Q4_K_M.gguf", Some("Q4_K_M")),
        ("/m/Llama-3.1-8B-Instruct-q8_0.gguf", Some("Q8_0")),
        ("/m/Qwen3-8B-BF16.gguf", Some("BF16")),
        ("/m/Qwen4-35B-A3B-UD-IQ1_S.gguf", Some("UD-IQ1_S")),
        ("/m/UD-Q6_K_XL/model.gguf", Some("UD-Q6_K_XL")),
        // Qwen4, 35B and A3B name no quant.
        ("/m/Qwen4-35B-A3B.gguf", None),
        ("/model.gguf", None),
        ("/m/Qwen4-35B-A3B-Q4_K_M.safetensors", None),
    ] {
        assert_eq!(gguf_quant(Path::new(path)).as_deref(), quant, "{path}");
    }
}

#[test]
fn a_llama_servers_model_is_the_gguf_after_its_model_option() {
    let path = |command: &str| model_file(command);
    assert_eq!(
        path("llama-server -m /m/Qwen4 GGUF/Qwen4-UD-Q4_K_XL-00001-of-00002.gguf --port 8080 -ot per_layer_token_embd=CPU"),
        Some(PathBuf::from("/m/Qwen4 GGUF/Qwen4-UD-Q4_K_XL-00001-of-00002.gguf"))
    );
    assert_eq!(
        path("llama-server --model=/m/a.gguf -c 8192"),
        Some(PathBuf::from("/m/a.gguf"))
    );
    assert_eq!(
        path("llama-server --model /m/a.gguf"),
        Some(PathBuf::from("/m/a.gguf"))
    );
    // A model pulled by name, or a relative path, is no file to read here.
    assert_eq!(path("llama-server -hf unsloth/Qwen4-35B-A3B-GGUF"), None);
    assert_eq!(path("llama-server -m models/a.gguf"), None);
}

#[test]
fn mlx_and_splash_model_dirs_report_engram_quantization_from_config_json() {
    // Parse Splash server wrapper, serve-native and --model-dir paths with spaces.
    assert_eq!(
        model_dir("python3 -u -P -m server.server /Users/u/Library/Application Support/Splash/models/Jundot/Qwen4-35B-A3B-oQ4h-mtp --model Jundot/Qwen4-35B-A3B-oQ4h-mtp --port 8080"),
        Some(PathBuf::from(
            "/Users/u/Library/Application Support/Splash/models/Jundot/Qwen4-35B-A3B-oQ4h-mtp"
        ))
    );
    assert_eq!(
        model_dir("/opt/homebrew/engine/splash serve-native /Users/u/Library/Application Support/Splash/models/.resolved/abc123 auto auto"),
        Some(PathBuf::from(
            "/Users/u/Library/Application Support/Splash/models/.resolved/abc123"
        ))
    );
    assert_eq!(
        model_dir("splash serve --model-dir /models/Qwen4-8bit --port 8080"),
        Some(PathBuf::from("/models/Qwen4-8bit"))
    );
    assert_eq!(model_dir("llama-server --model /models/a.gguf"), None);

    // Per-shard 4-bit g32 override (Jundot/Qwen4-35B-A3B-oQ4h-mtp).
    let host = FakeHost::default()
        .file(
            "/m/oQ4h-mtp/config.json",
            r#"{
                "quantization": {
                    "group_size": 64,
                    "bits": 4,
                    "mode": "affine",
                    "language_model.model.layers.1.ple.ple_embedding.ngram_embedding.shards.0": {
                        "bits": 4,
                        "group_size": 32,
                        "mode": "affine"
                    },
                    "language_model.model.layers.1.ple.ple_embedding.ngram_embedding.shards.1": {
                        "bits": 4,
                        "group_size": 32,
                        "mode": "affine"
                    }
                }
            }"#,
        )
        .file(
            "/m/mixed-8bit/config.json",
            r#"{
                "quantization": {
                    "bits": 4,
                    "group_size": 64,
                    "ngram_embedding.shards.0": {"bits": 8, "group_size": 64},
                    "ngram_embedding.shards.1": {"bits": 8, "group_size": 128}
                }
            }"#,
        )
        .file(
            "/m/default-8bit/config.json",
            r#"{"quantization_config": {"bits": 8, "group_size": 64}}"#,
        )
        .file("/m/bf16/config.json", r#"{"torch_dtype": "bfloat16"}"#)
        .file("/m/fp16/config.json", r#"{"dtype": "float16"}"#);
    let mut facts = ModelFacts {
        engram: Some(Engram {
            tensor: "language_model.model.layers.1.ple.ple_embedding.ngram_embedding".into(),
            table_type: None,
            bytes: Some(12_800_286_720),
            ..Engram::default()
        }),
        ..ModelFacts::default()
    };
    let mut variants = Variants::default();
    variants.complete(
        &mut facts,
        &["python3 -m server.server /m/oQ4h-mtp --port 8080"],
        &host,
    );
    assert_eq!(
        facts.engram.as_ref().and_then(|e| e.table_type.as_deref()),
        Some("4-bit g32")
    );
    assert_eq!(labels(&facts), ["engram 4-bit g32"]);

    // Mixed group sizes at same bit width collapse to `8-bit`.
    assert_eq!(
        config_engram_type(&host, Path::new("/m/mixed-8bit")).as_deref(),
        Some("8-bit")
    );
    // Fallback to default quantization when no per-shard override exists.
    assert_eq!(
        config_engram_type(&host, Path::new("/m/default-8bit")).as_deref(),
        Some("8-bit g64")
    );
    // Unquantized BF16/FP16 fallback.
    assert_eq!(
        config_engram_type(&host, Path::new("/m/bf16")).as_deref(),
        Some("BF16")
    );
    assert_eq!(
        config_engram_type(&host, Path::new("/m/fp16")).as_deref(),
        Some("FP16")
    );
}
