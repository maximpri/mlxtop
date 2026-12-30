use super::*;

/// `voltage-states*` bytes from (clock, voltage) pairs.
fn table_bytes(pairs: &[(u32, u32)]) -> Vec<u8> {
    pairs
        .iter()
        .flat_map(|(clock, volts)| clock.to_le_bytes().into_iter().chain(volts.to_le_bytes()))
        .collect()
}

/// The M4's GPU table, in Hz with an off state first, as its device tree
/// gives it.
const M4_GPU_HZ: [u32; 16] = [
    0,
    338_000_000,
    618_000_000,
    796_000_000,
    928_000_000,
    952_000_000,
    1_056_000_000,
    1_053_000_000,
    1_170_000_000,
    1_152_000_000,
    1_278_000_000,
    1_204_000_000,
    1_338_000_000,
    1_326_000_000,
    1_470_000_000,
    1_578_000_000,
];

fn gpu_states(ticks: &[u64]) -> States {
    let names = ["OFF"]
        .into_iter()
        .map(str::to_owned)
        .chain((1..=15).map(|state| format!("P{state}")));
    States {
        states: names.zip(ticks.iter().copied()).collect(),
    }
}

fn snapshot(at: Instant, energy: u64, gpu: &[u64]) -> Snapshot {
    Snapshot {
        at,
        gpu_energy_nj: Some(energy),
        gpu: Some(gpu_states(gpu)),
        efficiency: Vec::new(),
        performance: Vec::new(),
        tables: ClockTables {
            gpu: clock_table(&table_bytes(&M4_GPU_HZ.map(|clock| (clock, 780)))),
            ..ClockTables::default()
        },
    }
}

#[test]
fn clock_tables_read_hz_and_khz_and_drop_the_off_state() {
    let gpu = clock_table(&table_bytes(&M4_GPU_HZ.map(|clock| (clock, 780))));
    assert_eq!(gpu.len(), 15);
    assert_eq!((gpu[0], gpu[14]), (338, 1578));
    // The M4's efficiency cluster, in kHz.
    let efficiency = clock_table(&table_bytes(&[
        (900_000, 790),
        (1_080_000, 790),
        (2_892_000, 1005),
    ]));
    assert_eq!(efficiency, vec![900, 1080, 2892]);
    assert!(clock_table(&[1, 2, 3]).is_empty());
}

#[test]
fn a_fully_busy_gpu_reads_its_power_and_top_clock() {
    let start = Instant::now();
    let mut before = [0_u64; 16];
    before[0] = 1_000;
    let mut after = before;
    // Two seconds, all of it in P15, on 17 J: 8.5 W.
    after[15] = 48_000_000;
    let reading = reading(
        &snapshot(start, 1_000_000_000, &before),
        &snapshot(start + Duration::from_secs(2), 18_000_000_000, &after),
    )
    .unwrap();
    assert_eq!(reading.gpu_mw, Some(8_500));
    let gpu = reading.gpu.unwrap();
    assert_eq!(
        (gpu.busy, gpu.mhz, gpu.max_mhz),
        (100, Some(1578), Some(1578))
    );
    assert_eq!(reading.gpu_clock(), Some((1578, Some(1578))));
}

#[test]
fn a_mostly_idle_gpu_reads_its_share_and_hides_a_clock_from_few_ticks() {
    let start = Instant::now();
    let before = [0_u64; 16];
    // What the M4 read over one idle second.
    let mut after = [0_u64; 16];
    for (state, ticks) in [
        (0, 19_019_072),
        (1, 324_039),
        (3, 2_292_418),
        (4, 657_370),
        (6, 795_240),
        (8, 1_028_274),
        (10, 13_455),
    ] {
        after[state] = ticks;
    }
    let busy = reading(
        &snapshot(start, 0, &before),
        &snapshot(start + Duration::from_secs(1), 195_939_561, &after),
    )
    .unwrap();
    assert_eq!(busy.gpu_mw, Some(196));
    let gpu = busy.gpu.unwrap();
    assert_eq!(gpu.busy, 21);
    assert!(gpu.mhz.is_some_and(|mhz| (796..=1000).contains(&mhz)));

    let mut quiet = [0_u64; 16];
    quiet[0] = 24_000_000;
    quiet[1] = 100_000;
    let idle = reading(
        &snapshot(start, 0, &before),
        &snapshot(start + Duration::from_secs(1), 1, &quiet),
    )
    .unwrap();
    assert_eq!(idle.gpu.unwrap().busy, 0);
    assert_eq!(idle.gpu_clock(), None);
}

#[test]
fn idle_down_and_off_states_do_no_work_and_clusters_add_up() {
    let start = Instant::now();
    let cluster = |idle: u64, low: u64, high: u64| States {
        states: vec![
            ("DOWN".into(), 0),
            ("IDLE".into(), idle),
            ("V0P1".into(), low),
            ("V1P0".into(), high),
        ],
    };
    let tables = ClockTables {
        performance: vec![1000, 4000],
        ..ClockTables::default()
    };
    let before = Snapshot {
        at: start,
        gpu_energy_nj: None,
        gpu: None,
        efficiency: Vec::new(),
        performance: vec![cluster(0, 0, 0), cluster(0, 0, 0)],
        tables: tables.clone(),
    };
    let after = Snapshot {
        at: start + Duration::from_secs(1),
        performance: vec![cluster(50, 50, 0), cluster(50, 0, 50)],
        ..before.clone()
    };
    let performance = reading(&before, &after).unwrap().performance.unwrap();
    assert_eq!(performance.busy, 50);
    assert_eq!(performance.mhz, Some(2500));
    assert_eq!(performance.max_mhz, Some(4000));
}

#[test]
fn a_table_that_does_not_match_the_states_gives_no_clock() {
    let start = Instant::now();
    let mut before = snapshot(start, 0, &[0; 16]);
    before.tables.gpu.truncate(10);
    let mut ticks = [0_u64; 16];
    ticks[15] = 1_000;
    let after = Snapshot {
        at: start + Duration::from_secs(1),
        gpu: Some(gpu_states(&ticks)),
        ..before.clone()
    };
    let gpu = reading(&before, &after).unwrap().gpu.unwrap();
    assert_eq!((gpu.busy, gpu.mhz, gpu.max_mhz), (100, None, None));
}

#[test]
fn counters_that_went_backwards_are_not_compared() {
    let start = Instant::now();
    let mut ticks = [0_u64; 16];
    ticks[15] = 1_000;
    let before = snapshot(start, 5_000, &ticks);
    let after = snapshot(start + Duration::from_secs(1), 1_000, &[0; 16]);
    assert_eq!(reading(&before, &after), None);
    assert_eq!(reading(&after, &before), None, "no time passed backwards");
}

#[test]
fn state_names_and_energy_units_decode_as_the_header_packs_them() {
    let packed = |text: &str| {
        let mut bytes = [0_u8; 8];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        u64::from_be_bytes(bytes)
    };
    assert_eq!(state_name(packed("P15")), "P15");
    assert_eq!(state_name(packed("V19P0")), "V19P0");
    // nJ and mJ as the M4's GPU and power manager legends give them.
    assert_eq!(nanojoules_per_unit(0x0300_0076_0000_0000), Some(1.0));
    assert_eq!(
        nanojoules_per_unit(0x0300_007c_0000_0000),
        Some(1_000_000.0)
    );
    assert_eq!(nanojoules_per_unit(0x0100_0076_0000_0000), None);
}

#[test]
fn apple_gpu_watts_keep_a_tenth_below_ten() {
    assert_eq!(watts_label(300), "0.3 W");
    assert_eq!(watts_label(8_500), "8.5 W");
    assert_eq!(watts_label(9_960), "10 W");
    assert_eq!(watts_label(21_400), "21 W");
}

#[test]
fn a_gpu_is_held_back_only_when_busy_below_its_top_clock() {
    let soc = |busy, mhz| SocReading {
        gpu: Some(Activity {
            busy,
            mhz: Some(mhz),
            max_mhz: Some(1_578),
        }),
        ..SocReading::default()
    };
    assert_eq!(soc(97, 1_204).held_clock(), Some((1_204, 1_578)));
    // At 90% of its highest clock or above, it runs as fast as it may.
    assert_eq!(soc(97, 1_421).held_clock(), None);
    assert_eq!(soc(100, 1_577).held_clock(), None);
    // A light load at a low clock is saving power, not held back.
    assert_eq!(soc(89, 700).held_clock(), None);
    assert_eq!(soc(40, 700).held_clock(), None);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires a live Apple silicon GPU with power and ANE telemetry"]
fn live_apple_registry_reports_gpu_power_and_ane() {
    let gpu = gpu_stats().expect("IOAccelerator PerformanceStatistics");
    assert!(gpu.utilization <= 100);
    assert!(gpu.allocated > 0 && gpu.in_use <= gpu.allocated);
    assert!(gpu.renderer.is_some() && gpu.tiler.is_some());
    assert!(system_power_mw().is_some());
    assert!(ane_active().is_some());
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "requires a live Apple silicon GPU with active Metal clients"]
fn live_apple_registry_matches_metal_client_counters() {
    let command = || {
        let text =
            crate::host::command_text("/usr/sbin/ioreg", &["-r", "-c", "AGXDeviceUserClient"])
                .unwrap();
        crate::platform::parse_agx_gpu_times(&text)
    };
    let before = command();
    let direct = gpu_times().expect("read Metal queues");
    let after = command();
    let mut checked = 0;
    for (pid, start) in before {
        if let Some(&end) = after.get(&pid).filter(|&&end| end >= start) {
            assert!(direct.get(&pid).is_some_and(|v| (start..=end).contains(v)));
            checked += 1;
        }
    }
    assert!(checked > 0);
}
