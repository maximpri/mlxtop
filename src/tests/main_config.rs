// SPDX-License-Identifier: MIT
//! Configuration and thresholds.
use super::*;

#[test]
fn config_defaults_when_file_missing() {
    let config = Config::default();
    assert_eq!(config.interval, None);
    assert_eq!(config.history, None);
    assert_eq!(config.omx, None);
    assert_eq!(config.memory_warn_load, None);
    assert_eq!(config.gpu_critical_load, None);
}

#[test]
fn configured_thresholds_replace_the_built_in_defaults() {
    let config: Config = serde_json::from_str(
        r#"{"memory_warn_load":60,"memory_critical_load":75,
            "gpu_warn_load":50,"gpu_critical_load":65,"gpu_warn_exit":40,
            "swap_warn_rate":2097152,"swap_critical_rate":33554432,
            "swap_warn_exit":1048576,
            "compression_warn_rate":134217728,"compression_warn_exit":67108864}"#,
    )
    .expect("valid json should parse");
    let thresholds = Thresholds::from_config(&config);

    assert_eq!(
        thresholds,
        Thresholds {
            memory_warn_load: 60,
            memory_critical_load: 75,
            gpu_warn_load: 50,
            gpu_critical_load: 65,
            gpu_warn_exit: 40,
            swap_warn_rate: 2 * MIB,
            swap_critical_rate: 32 * MIB,
            swap_warn_exit: MIB,
            compression_warn_rate: 128 * MIB,
            compression_warn_exit: 64 * MIB,
            ..Thresholds::default()
        }
    );
    assert_eq!(Thresholds::from_config(&Config::default()), defaults());
}

#[test]
fn inverted_or_out_of_range_thresholds_are_clamped_into_usable_bands() {
    let config: Config = serde_json::from_str(
        r#"{"memory_warn_load":90,"memory_critical_load":40,
            "gpu_warn_load":250,"gpu_critical_load":10,
            "swap_warn_rate":1000,"swap_critical_rate":10,
            "compression_warn_rate":100,"compression_warn_exit":900}"#,
    )
    .expect("valid json should parse");
    let thresholds = Thresholds::from_config(&config);

    assert_eq!(thresholds.memory_warn_load, 90);
    assert_eq!(thresholds.memory_critical_load, 90);
    assert_eq!(thresholds.gpu_warn_load, 100);
    assert_eq!(thresholds.gpu_critical_load, 100);
    assert_eq!(thresholds.swap_warn_rate, 1000);
    assert_eq!(thresholds.swap_critical_rate, 1000);
    assert_eq!(thresholds.compression_warn_exit, 100);
    /* The warning band is never silently removed by bad input. */
    assert_eq!(ChartMetric::Memory.tone(89, thresholds), Tone::Green);
    assert_eq!(ChartMetric::Memory.tone(90, thresholds), Tone::Red);
}

#[test]
fn out_of_range_config_values_fall_back_instead_of_refusing_to_start() {
    let valid: Config =
        serde_json::from_str(r#"{"interval":5,"history":500}"#).expect("valid json should parse");
    assert_eq!(config_interval(&valid), (5, false));
    assert_eq!(config_history(&valid), (500, false));

    let out_of_range: Config =
        serde_json::from_str(r#"{"interval":0,"history":5}"#).expect("valid json should parse");
    assert_eq!(config_interval(&out_of_range), (INTERVAL_DEFAULT, true));
    assert_eq!(config_history(&out_of_range), (HISTORY_DEFAULT, true));

    assert_eq!(
        config_interval(&Config::default()),
        (INTERVAL_DEFAULT, false)
    );
    assert_eq!(config_history(&Config::default()), (HISTORY_DEFAULT, false));
}

/**
 * Every field in `Config` must reach the value mlxtop actually runs with.
 *
 * The destructuring below is exhaustive on purpose: adding a field to
 * `Config` stops this test from compiling until the field is named here,
 * and an unused binding fails `clippy -D warnings`, so a new setting
 * cannot be merged without an assertion that something reads it.
 */
#[test]
fn every_config_field_reaches_the_resolved_settings() {
    let config: Config =
        serde_json::from_str(CONFIG_WITH_EVERY_FIELD_SET).expect("the fixture should parse");

    let Config {
        api_key,
        interval,
        history,
        provider,
        omx,
        memory_warn_load,
        cpu_temp_warm_c,
        cpu_temp_hot_c,
        gpu_temp_warm_c,
        gpu_temp_hot_c,
        cpu_warn_load,
        cpu_critical_load,
        gpu_memory_warn,
        gpu_memory_critical,
        cache_low_percent,
        cache_good_percent,
        cache_graded_prompt,
        paging_active_rate,
        tight_free_percent,
        file_thrash_samples,
        memory_critical_load,
        gpu_warn_load,
        gpu_critical_load,
        swap_warn_rate,
        swap_critical_rate,
        compression_warn_rate,
        swap_warn_exit,
        compression_warn_exit,
        gpu_warn_exit,
        alarms,
        baselines,
        theme,
        temperature_unit,
        mouse,
        pointer_shapes,
        compressed_processes,
        journal,
        panels,
    } = config.clone();
    assert_eq!(omx, None);
    let crate::config::ProviderConfig {
        engine,
        url,
        host,
        port,
        allow_remote_auth,
    } = provider.expect("the fixture sets provider");
    assert_eq!(config.provider_engine(), engine.as_deref());
    assert_eq!(config.provider_url(), url.as_deref());
    assert_eq!(config.provider_host(), host.as_deref());
    assert_eq!(config.provider_port(), port);
    assert_eq!(
        config.allow_remote_auth(),
        allow_remote_auth.unwrap_or(false)
    );

    // The key reaches the lookup every runtime's login uses, and a logged
    // config never carries it.
    let key = api_key.expect("the fixture sets api_key");
    assert_eq!(key.expose(), Some("test-key-not-a-secret"));
    assert_eq!(
        crate::omlx::omlx_api_key_from(None, config.api_key(), None, None, None).as_deref(),
        key.expose()
    );
    assert!(!format!("{config:?}").contains("test-key"));

    assert_eq!(
        config_interval(&config).0,
        interval.expect("the fixture sets interval")
    );
    assert_eq!(
        config_history(&config).0,
        history.expect("the fixture sets history")
    );
    assert_eq!(
        resolve_omlx_endpoint(&DiscoveredEndpoint::default(), &config),
        (
            host.expect("the fixture sets provider.host"),
            port.expect("the fixture sets provider.port")
        )
    );
    // Legacy `omx` section still resolves for older config files when `provider` is unset.
    let legacy: Config =
        serde_json::from_str(r#"{"omx": {"host": "10.9.8.7", "port": 8765}}"#).unwrap();
    assert_eq!(
        resolve_omlx_endpoint(&DiscoveredEndpoint::default(), &legacy),
        ("10.9.8.7".into(), 8765)
    );

    let thresholds = Thresholds::from_config(&config);
    assert_eq!(
        thresholds,
        Thresholds {
            memory_warn_load: memory_warn_load.expect("fixture"),
            cpu_temp_warm_c: cpu_temp_warm_c.expect("fixture"),
            cpu_temp_hot_c: cpu_temp_hot_c.expect("fixture"),
            gpu_temp_warm_c: gpu_temp_warm_c.expect("fixture"),
            gpu_temp_hot_c: gpu_temp_hot_c.expect("fixture"),
            cpu_warn_load: cpu_warn_load.expect("fixture"),
            cpu_critical_load: cpu_critical_load.expect("fixture"),
            gpu_memory_warn: gpu_memory_warn.expect("fixture"),
            gpu_memory_critical: gpu_memory_critical.expect("fixture"),
            cache_low_percent: cache_low_percent.expect("fixture"),
            cache_good_percent: cache_good_percent.expect("fixture"),
            cache_graded_prompt: cache_graded_prompt.expect("fixture"),
            paging_active_rate: paging_active_rate.expect("fixture"),
            tight_free_percent: tight_free_percent.expect("fixture"),
            file_thrash_samples: file_thrash_samples.expect("fixture"),
            memory_critical_load: memory_critical_load.expect("fixture"),
            gpu_warn_load: gpu_warn_load.expect("fixture"),
            gpu_critical_load: gpu_critical_load.expect("fixture"),
            gpu_warn_exit: gpu_warn_exit.expect("fixture"),
            swap_warn_rate: swap_warn_rate.expect("fixture"),
            swap_critical_rate: swap_critical_rate.expect("fixture"),
            swap_warn_exit: swap_warn_exit.expect("fixture"),
            compression_warn_rate: compression_warn_rate.expect("fixture"),
            compression_warn_exit: compression_warn_exit.expect("fixture"),
        },
        "a Config field was parsed but never reached Thresholds"
    );

    let (commands, _command_receiver) = mpsc::channel();
    let (_view_sender, views) = mpsc::channel();
    let app = App::with_sampler(
        1,
        60,
        config.clone(),
        Sampler {
            commands,
            views,
            latest_view: Default::default(),
            handle: None,
            progress: Default::default(),
        },
    );
    assert_eq!(app.alarms, alarms.expect("the fixture sets alarms"));
    assert_eq!(
        app.baselines,
        baselines.expect("the fixture sets baselines")
    );
    assert_eq!(
        Some(app.theme),
        crate::theme::Theme::parse(&theme.expect("the fixture sets theme"))
    );
    assert_eq!(temperature_unit.as_deref(), Some("fahrenheit"));
    assert_eq!(app.temperature_unit, crate::temperature::Unit::Fahrenheit);
    assert_eq!(app.mouse_capture, mouse.expect("the fixture sets mouse"));
    assert_eq!(
        app.charts.pointer_shapes.get(),
        pointer_shapes.expect("the fixture sets pointer_shapes")
    );
    assert_eq!(
        crate::compressed_memory::Tracker::from_config(&config).enabled,
        compressed_processes.expect("the fixture sets compressed_processes")
    );

    // The dashboards the file hides reach the Overview's selection.
    let hidden_in_file = panels
        .as_ref()
        .map(|panels| serde_json::Value::Object(panels.clone()));
    let selection = crate::panels::Selection::from_value(hidden_in_file.as_ref());
    assert_eq!(
        selection.hidden(),
        [
            crate::panels::Dashboard::Gpu,
            crate::panels::Dashboard::Journal
        ],
        "a Config field was parsed but never reaches the Overview"
    );

    let journal = journal.expect("the fixture sets journal");
    let JournalConfig {
        prompts,
        llm,
        queue,
        memory,
        paging,
        gpu,
        thermal,
    } = journal.clone();
    for (toggle, state) in [
        (prompts, "PROMPT"),
        (llm, "LLM"),
        (queue, "QUEUE"),
        (memory, "PRESSURE"),
        (paging, "PAGING"),
        (gpu, "GPU"),
        (thermal, "THERMAL"),
    ] {
        assert_eq!(toggle, Some(false));
        assert!(
            !journal_records(&journal, state, false),
            "journal toggle for {state} was parsed but never filters"
        );
    }
}

/**
 * Every field in `Thresholds` must change something the user can see.
 *
 * This is the regression guard for the "deserialized and then ignored"
 * class of bug: each probe reports an observable result — a chart tone, a
 * load label, a classified impact — and the test fails unless configuring
 * the field changes it. Reverting any field to a hard-coded constant
 * fails here even though parsing still succeeds.
 *
 * The destructuring and the `all_fields` array are exhaustive on purpose:
 * a new `Thresholds` field stops the test compiling, and the length
 * assertion then fails until the field is given a probe below.
 */
#[test]
fn every_threshold_field_changes_an_observable_result() {
    struct Probe {
        field: &'static str,
        config: &'static str,
        observe: fn(Thresholds) -> String,
    }

    fn tone_name(tone: Tone) -> String {
        format!("{tone:?}")
    }

    fn impact_after_classify(
        thresholds: Thresholds,
        previous_impact: Option<&str>,
        prepare: fn(&mut Sample),
    ) -> String {
        let mut sample = Sample {
            rate_ready: true,
            total_memory: 32 * 1024 * 1024 * 1024,
            availability: Some(50),
            pressure: "GREEN".into(),
            vm_available: true,
            swap_available: true,
            thermal: "no warning".into(),
            llm_count: 1,
            ..Sample::default()
        };
        prepare(&mut sample);
        let previous = previous_impact.map(|impact| Sample {
            impact: impact.into(),
            ..Sample::default()
        });
        classify(&mut sample, previous.as_ref(), thresholds);
        sample.impact
    }

    let probes = [
        Probe {
            field: "cpu_temp_warm_c",
            config: r#"{"cpu_temp_warm_c":70}"#,
            observe: |t| tone_name(t.cpu_grade(72).1),
        },
        Probe {
            field: "cpu_temp_hot_c",
            config: r#"{"cpu_temp_hot_c":80}"#,
            observe: |t| tone_name(t.cpu_grade(81).1),
        },
        Probe {
            field: "gpu_temp_warm_c",
            config: r#"{"gpu_temp_warm_c":68}"#,
            observe: |t| tone_name(t.gpu_temp_tone(72)),
        },
        Probe {
            field: "gpu_temp_hot_c",
            config: r#"{"gpu_temp_hot_c":82}"#,
            observe: |t| tone_name(t.gpu_temp_tone(83)),
        },
        Probe {
            field: "cpu_warn_load",
            config: r#"{"cpu_warn_load":65}"#,
            observe: |t| tone_name(t.cpu_tone(70.0)),
        },
        Probe {
            field: "cpu_critical_load",
            config: r#"{"cpu_critical_load":84}"#,
            observe: |t| tone_name(t.cpu_tone(86.0)),
        },
        Probe {
            field: "gpu_memory_warn",
            config: r#"{"gpu_memory_warn":80}"#,
            observe: |t| format!("{:?}", t.gpu_memory_tone(86.0)),
        },
        Probe {
            field: "gpu_memory_critical",
            config: r#"{"gpu_memory_critical":94}"#,
            observe: |t| format!("{:?}", t.gpu_memory_tone(95.0)),
        },
        Probe {
            field: "cache_low_percent",
            config: r#"{"cache_low_percent":10}"#,
            observe: |t| tone_name(ChartMetric::Cache.tone(15, t)),
        },
        Probe {
            field: "cache_good_percent",
            config: r#"{"cache_good_percent":60}"#,
            observe: |t| tone_name(ChartMetric::Cache.tone(55, t)),
        },
        Probe {
            field: "cache_graded_prompt",
            config: r#"{"cache_graded_prompt":2048}"#,
            observe: |t| tone_name(t.request_cache_tone(3000, 0, false)),
        },
        Probe {
            field: "paging_active_rate",
            config: r#"{"paging_active_rate":6291456}"#,
            observe: |t| impact_after_classify(t, None, |s| s.swap_in = 5 * MIB),
        },
        Probe {
            field: "tight_free_percent",
            config: r#"{"tight_free_percent":12}"#,
            observe: |t| {
                Sample {
                    availability: Some(11),
                    chart_thresholds: t,
                    ..Sample::default()
                }
                .memory_tight()
                .to_string()
            },
        },
        Probe {
            field: "file_thrash_samples",
            config: r#"{"file_thrash_samples":1}"#,
            observe: |t| {
                impact_after_classify(t, None, |s| {
                    s.availability = Some(1);
                    s.page_in = 40 * MIB;
                })
            },
        },
        Probe {
            field: "memory_warn_load",
            config: r#"{"memory_warn_load":55}"#,
            observe: |thresholds| tone_name(ChartMetric::Memory.tone(60, thresholds)),
        },
        Probe {
            field: "memory_critical_load",
            config: r#"{"memory_critical_load":95}"#,
            observe: |thresholds| tone_name(ChartMetric::Memory.tone(85, thresholds)),
        },
        Probe {
            field: "gpu_warn_load",
            config: r#"{"gpu_warn_load":70}"#,
            observe: |thresholds| tone_name(ChartMetric::Gpu.tone(72, thresholds)),
        },
        Probe {
            field: "gpu_critical_load",
            config: r#"{"gpu_warn_load":70,"gpu_critical_load":85}"#,
            observe: |thresholds| tone_name(ChartMetric::Gpu.tone(88, thresholds)),
        },
        Probe {
            field: "gpu_warn_exit",
            config: r#"{"gpu_warn_exit":60}"#,
            observe: |thresholds| {
                impact_after_classify(thresholds, Some("GPU BUSY"), |sample| {
                    sample.gpu_util = Some(65);
                })
            },
        },
        Probe {
            field: "swap_warn_rate",
            config: r#"{"swap_warn_rate":4194304}"#,
            observe: |thresholds| tone_name(ChartMetric::Swap.tone(2 * MIB, thresholds)),
        },
        Probe {
            field: "swap_critical_rate",
            config: r#"{"swap_critical_rate":33554432}"#,
            // Critical paging is a finding (both directions at the rate); the
            // paging chart's red follows that finding.
            observe: |thresholds| {
                impact_after_classify(thresholds, None, |sample| {
                    sample.swap_in = 16 * MIB;
                    sample.swap_out = 16 * MIB;
                })
            },
        },
        Probe {
            field: "swap_warn_exit",
            config: r#"{"swap_warn_exit":4194304}"#,
            observe: |thresholds| {
                impact_after_classify(thresholds, Some("PAGING ACTIVE"), |sample| {
                    sample.swap_in = 3 * MIB;
                })
            },
        },
        Probe {
            field: "compression_warn_rate",
            config: r#"{"compression_warn_rate":134217728}"#,
            // Three seconds at the warning rate are heavy compression.
            observe: |thresholds| {
                let mut spike = crate::compressed_memory::Tracker::default();
                for second in 0..3 {
                    spike.follow(1_800_000_000_000 + second * 1_000, 64 * MIB, 0, thresholds);
                }
                spike.heavy_now().to_string()
            },
        },
        Probe {
            field: "compression_warn_exit",
            config: r#"{"compression_warn_exit":50331648}"#,
            observe: |thresholds| {
                impact_after_classify(thresholds, Some("COMPRESSION ACTIVE"), |sample| {
                    sample.compress = 40 * MIB;
                })
            },
        },
    ];

    let Thresholds {
        memory_warn_load,
        cpu_temp_warm_c,
        cpu_temp_hot_c,
        gpu_temp_warm_c,
        gpu_temp_hot_c,
        cpu_warn_load,
        cpu_critical_load,
        gpu_memory_warn,
        gpu_memory_critical,
        cache_low_percent,
        cache_good_percent,
        cache_graded_prompt,
        paging_active_rate,
        tight_free_percent,
        file_thrash_samples,
        memory_critical_load,
        gpu_warn_load,
        gpu_critical_load,
        gpu_warn_exit,
        swap_warn_rate,
        swap_critical_rate,
        swap_warn_exit,
        compression_warn_rate,
        compression_warn_exit,
    } = defaults();
    let all_fields = [
        memory_warn_load,
        cpu_temp_warm_c as u64,
        cpu_temp_hot_c as u64,
        gpu_temp_warm_c as u64,
        gpu_temp_hot_c as u64,
        cpu_warn_load,
        cpu_critical_load,
        gpu_memory_warn,
        gpu_memory_critical,
        cache_low_percent,
        cache_good_percent,
        cache_graded_prompt,
        paging_active_rate,
        tight_free_percent,
        file_thrash_samples,
        memory_critical_load,
        gpu_warn_load,
        gpu_critical_load,
        gpu_warn_exit,
        swap_warn_rate,
        swap_critical_rate,
        swap_warn_exit,
        compression_warn_rate,
        compression_warn_exit,
    ];
    assert_eq!(
        probes.len(),
        all_fields.len(),
        "every field in Thresholds needs a probe proving it changes behaviour"
    );

    for probe in probes {
        let config: Config = serde_json::from_str(probe.config)
            .unwrap_or_else(|error| panic!("{} fixture should parse: {error}", probe.field));
        let configured = (probe.observe)(Thresholds::from_config(&config));
        let built_in = (probe.observe)(defaults());
        assert_ne!(
            configured, built_in,
            "setting {} changed nothing observable — it is parsed but not applied",
            probe.field
        );
    }
}
