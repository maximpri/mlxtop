// SPDX-License-Identifier: MIT
use super::*;
use crate::simulation::Preview;

fn parse(s: &str) -> Result<Preview, String> {
    let mut args = s.split_whitespace().map(str::to_owned).collect();
    Preview::parse(&mut args).map(|p| p.unwrap())
}

#[test]
fn mac_selection_and_memory_bins() {
    for bad in [
        "--simulate-mac m1 64",
        "--simulate-mac m4 0",
        "--simulate-mac m7",
        "--simulate-mac m3max 16GiB",
        "--simulate-mac m4max bad",
        "--simulate-mac m4max --simulate-nvidia 4",
        "--simulate-platform macos --simulate-nvidia 4",
        "--simulate-mac --simulate-platform linux",
        "--simulate-mac m2 --simulate-mac m4",
        "--simulate-mac --record file",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    for args in [
        "--simulate-mac",
        "--simulate-platform macos",
        "--simulate-mac M4-Max:64GiB",
        "--simulate-platform mac --simulate-mac AppleM4Max 64GB",
    ] {
        let preview = parse(args).unwrap();
        assert_eq!(preview.target, Platform::MacOs);
        assert_eq!(preview.host().0, 64 << 30);
        let s = preview.next(&Sample::default(), Default::default());
        assert_eq!(s.metal.device_name.as_deref(), Some("Apple M4 Max"));
        assert_eq!(s.metal.gpu_cores, Some(40));
    }
    assert!(list().contains("m4max"));
    assert!(list().contains("546 GB/s"));
}

#[test]
fn all_mac_profiles_fit_and_recover_over_two_cycles() {
    for profile in PROFILES {
        assert!(list().contains(&profile.id()));
        for &gib in profile.sizes {
            let preview = parse(&format!("--simulate-mac {} {gib}", profile.id())).unwrap();
            let mut previous_swap = 0;
            let mut busy = 0;
            let mut previous = Sample::default();
            let mut peak = 0;
            for t in 1..=96 {
                let s = preview.next(&previous, Default::default());
                peak = peak.max(s.runtime_memory());
                assert_eq!(s.process_memory.as_ref().unwrap().peak, peak);
                assert_eq!(s.sequence, t);
                assert_eq!(s.total_memory, gib << 30);
                assert!(s.apple_gpu() && !s.has_discrete_gpus());
                assert_eq!(s.metal.gpu_cores, Some(profile.gpu));
                assert_eq!(s.cpu_capacity.unwrap().get(), profile.cpu);
                assert_eq!(s.llm_provider, "oMLX");
                assert_eq!(s.runtime_vram(), None);
                assert_eq!(s.runtime_memory(), s.mlx.process_footprint.unwrap());
                assert_eq!(
                    s.gpu_alloc.unwrap(),
                    s.mlx.active_memory.unwrap() + s.mlx.cache_memory.unwrap()
                );
                assert!(s.gpu_alloc <= s.metal.resource_limit);
                assert!(s.gpu_alloc.unwrap() <= s.wired);
                assert!(s.llm_extras.kv_occupancy_ratio.unwrap() <= 1.);
                assert!(s.wired + s.anonymous + s.compressor + s.file_backed <= s.total_memory);
                assert!(s.resident_memory.unwrap() <= s.total_memory);
                assert_eq!(s.swap_used as i64 - previous_swap, s.swap_growth);
                assert_eq!(s.swap_growth, s.swap_out as i64 - s.swap_in as i64);
                previous_swap = s.swap_used as i64;
                match t % 48 {
                    25 => {
                        busy = s.gpu_alloc.unwrap();
                        assert_eq!(s.swap_out, 256 * MIB);
                        assert!(s.memory_tight());
                        assert_eq!(s.disk.read, Some(320 * MIB));
                    }
                    38 => assert_eq!(s.swap_in, 256 * MIB),
                    44 => {
                        assert!(s.gpu_alloc.unwrap() < busy);
                        assert_eq!(s.swap_used, 0);
                        assert!(!s.memory_tight());
                    }
                    _ => {}
                }
                previous = s;
            }
        }
    }
}

#[test]
fn mac_dashboard_uses_the_unified_layout_and_full_history_at_a_selected_poll() {
    use crate::{
        collector::Collector,
        test_support::{offline_config, FakeHost},
        tests::{render_app, test_app},
    };
    for spec in ["m1 8", "m3pro 18", "m4max 36", "m3ultra 512"] {
        let preview = parse(&format!("--simulate-mac {spec} --simulate-at 25")).unwrap();
        let mut collector = Collector::with_host(
            60,
            offline_config(),
            Box::new(FakeHost::default()),
            Platform::MacOs,
            None,
        );
        preview.prime(&mut collector);
        assert_eq!(collector.current.sequence, 24);
        let sample = preview.next(&collector.current, Default::default());
        collector.observe(sample);
        let mut app = test_app(0);
        app.collector = collector.view;
        for (w, h) in [(80, 24), (166, 42)] {
            let page = render_app(&app, w, h);
            for label in [
                "oMLX",
                "KV cache",
                "requests",
                "prefill",
                "generation",
                "GPU devices",
                "256.0 MiB/s",
            ] {
                assert!(page.contains(label), "{spec} {label}\n{page}");
            }
            assert!(!page.contains("VRAM") && !page.contains("NVIDIA"), "{page}");
            let screen: Vec<_> = page.lines().collect();
            let y = |title: &str| screen.iter().position(|r| r.contains(title)).unwrap();
            assert_eq!(y("GPU devices"), 4);
            assert!(screen[if w == 80 { 6 } else { 8 }].contains("KV cache"));
            assert!(!page.contains("GPU load") && !page.contains("GPU power"));
            assert!(page.contains("RAM USED / LIMIT"));
            assert!(y("KV cache") < y("generation") && y("generation") < y("╭ requests "));
            if w >= 166 {
                assert_eq!(y("╭ latency "), y("╭ generation "));
                assert!(page.contains("TTFT · first token") && page.contains("ITL · token gap"));
            }
        }
    }
}
