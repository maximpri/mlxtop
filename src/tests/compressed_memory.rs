// SPDX-License-Identifier: MIT
use super::*;
use crate::collector::Collector;
use crate::domain::Sample;
use crate::host::Platform;
use crate::test_support::{offline_config, FakeHost};

const TOP_KEY: &str = "/usr/bin/top -l 1 -stats pid,command,cmprs,mem";
const GIB: u64 = 1 << 30;

fn read(host: &dyn Host, listing: Option<&str>) -> Option<Vec<Holder>> {
    let names =
        listing.map(|text| crate::processes::parse_processes_with_names(text, Platform::MacOs).1);
    read_with_names(host, names.as_ref())
}

trait TrackerReadExt {
    fn read(&mut self, host: &dyn Host, now: Instant, moving: bool, listing: Option<&str>);
}

impl TrackerReadExt for Tracker {
    fn read(&mut self, host: &dyn Host, now: Instant, moving: bool, listing: Option<&str>) {
        let names = listing
            .map(|text| crate::processes::parse_processes_with_names(text, Platform::MacOs).1);
        self.read_with_names(host, now, moving, None, names.as_ref());
    }
}

/// What `top -l 1 -stats pid,command,cmprs,mem` prints (macOS 27): its
/// summary lines, a blank one, the header, then a row a process.
fn top(rows: &[(u32, &str, &str, &str)]) -> String {
    let mut text = String::from(
        "Processes: 935 total, 9 running, 1 stuck, 925 sleeping, 7227 threads \n\
         2026/12/04 22:24:10\n\
         Load Avg: 15.49, 18.99, 23.49 \n\
         CPU usage: 38.30% user, 49.70% sys, 11.98% idle \n\
         SharedLibs: 531M resident, 116M data, 115M linkedit.\n\
         MemRegions: 1399446 total, 8960M resident, 137M private, 4673M shared.\n\
         PhysMem: 31G used (4106M wired, 13G compressor), 103M unused.\n\
         VM: 522T vsize, 57G framework vsize, 5965774(0) swapins, 8385691(0) swapouts.\n\
         Networks: packets: 1446990459/1933G in, 773494644/573G out.\n\
         Disks: 243780543/4896G read, 2205147009/13T written.\n\
         \n\
         PID    COMMAND          CMPRS MEM  \n",
    );
    for (pid, command, compressed, footprint) in rows {
        text.push_str(&format!(
            "{pid:<6} {command:<16} {compressed:<5} {footprint:<5}\n"
        ));
    }
    text
}

/// A `ps` listing as the collector reads it: the names `top` cuts, in full.
const PS: &str = "\
  443 757760 2.0 1.5 S 9 /System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer -daemon\n\
  670 78848 0.0 0.2 S 3 /Applications/Safari.app/Contents/MacOS/Safari\n\
  669 96256 0.0 0.2 S 3 /System/Applications/Notes.app/Contents/MacOS/Notes\n\
  884 114688 0.0 0.3 S 3 /System/Library/CoreServices/NotificationCenter.app/Contents/MacOS/NotificationCenter\n\
61295 28311552 85.0 75.0 R 120 /opt/homebrew/Cellar/splash/1.7.6/libexec/engine/splash serve-native /models/m\n";

fn holder(pid: u32, name: &str, compressed_mib: u64, footprint_mib: u64) -> Holder {
    Holder {
        pid,
        name: name.into(),
        compressed: compressed_mib * MIB,
        footprint: footprint_mib * MIB,
    }
}

fn thresholds() -> Thresholds {
    Thresholds::default()
}

fn reads(host: &FakeHost) -> usize {
    host.calls().iter().filter(|call| *call == TOP_KEY).count()
}

#[test]
fn a_size_is_read_as_top_prints_it() {
    assert_eq!(parse_size("557M"), Some(557 * MIB));
    assert_eq!(parse_size("9968K"), Some(9968 * 1024));
    assert_eq!(parse_size("27G"), Some(27 * GIB));
    assert_eq!(parse_size("0B"), Some(0));
    assert_eq!(parse_size("1.5G"), Some(GIB + GIB / 2));
    // A change mark from top's own last sample is not part of the size.
    assert_eq!(parse_size("149M+"), Some(149 * MIB));
    assert_eq!(parse_size("193M-"), Some(193 * MIB));
    for not_a_size in ["", "N/A", "M", "12", "-5M", "12Q", "é"] {
        assert_eq!(parse_size(not_a_size), None, "{not_a_size}");
    }
}

#[test]
fn tops_rows_are_read_under_its_header_whatever_the_command_holds() {
    let text = top(&[
        (61295, "splash", "557M", "27G"),
        (99818, "Google Chrome He", "333M", "351M"),
        (724, "Siri AI", "61M+", "64M-"),
        (1, "launchd", "0B", "18M"),
    ]);
    assert_eq!(
        parse_top(&text),
        [
            holder(61295, "splash", 557, 27 * 1024),
            // A name with spaces, cut by top to 16 characters.
            holder(99818, "Google Chrome He", 333, 351),
            holder(724, "Siri AI", 61, 64),
            holder(1, "launchd", 0, 18),
        ]
    );
    // The summary above the header is not a process, nor is a short row.
    assert!(parse_top("Processes: 935 total\nPhysMem: 31G used\n").is_empty());
    assert!(parse_top("PID COMMAND CMPRS MEM\n12 zsh 4M\nabc zsh 4M 5M\n").is_empty());
}

#[test]
fn a_reading_names_processes_in_full_and_takes_the_exact_footprint_where_it_can() {
    let host = FakeHost::default()
        .command(
            TOP_KEY,
            &top(&[
                (884, "NotificationCent", "111M", "112M"),
                (61295, "splash", "557M", "27G"),
                (77, "notlisted", "5M", "9M"),
            ]),
        )
        // top rounds 27 GiB to a whole number; the OS gives it exactly.
        .footprint(61295, 27 * GIB + 400 * MIB);
    let holders = read(&host, Some(PS)).unwrap();
    assert_eq!(
        holders,
        [
            // Largest compressed first.
            Holder {
                pid: 61295,
                name: "splash".into(),
                compressed: 557 * MIB,
                footprint: 27 * GIB + 400 * MIB,
            },
            // The listing has the name top cut.
            holder(884, "NotificationCenter", 111, 112),
            // A pid the listing lacks keeps top's name and footprint.
            holder(77, "notlisted", 5, 9),
        ]
    );
    // Nothing from top is no reading.
    assert_eq!(read(&FakeHost::default(), Some(PS)), None);
    assert_eq!(
        read(&FakeHost::default().command(TOP_KEY, "PID COMMAND\n"), None),
        None
    );
}

#[test]
fn decompression_names_the_processes_whose_compressed_memory_fell() {
    let before = [
        holder(443, "WindowServer", 242, 740),
        holder(670, "Safari", 73, 77),
        holder(669, "Notes", 91, 94),
        holder(900, "Exited", 500, 600),
    ];
    let after = [
        holder(443, "WindowServer", 102, 740),
        holder(670, "Safari", 70, 77),
        holder(669, "Notes", 91, 94),
    ];
    assert_eq!(
        attribute(Kind::Decompression, 150 * MIB, &before, &after),
        Attribution::Named {
            // Safari's 3 MiB is under the least worth naming; a process
            // that exited freed its memory, it did not read it back.
            movers: vec![("WindowServer".into(), 140 * MIB)],
            grower: None,
        }
    );
    // Many small readers, none a fifth of it: no single process.
    let scattered: Vec<Holder> = (0..20)
        .map(|n| holder(n, &format!("p{n}"), 20, 30))
        .collect();
    let drained: Vec<Holder> = (0..20)
        .map(|n| holder(n, &format!("p{n}"), 1, 30))
        .collect();
    assert_eq!(
        attribute(Kind::Decompression, 380 * MIB, &scattered, &drained),
        Attribution::NoSingleProcess
    );
    // A pid another program took over between readings is not compared.
    assert_eq!(
        attribute(
            Kind::Decompression,
            150 * MIB,
            &[holder(443, "WindowServer", 242, 740)],
            &[holder(443, "zsh", 0, 2)]
        ),
        Attribution::NoSingleProcess
    );
}

#[test]
fn compression_names_who_was_squeezed_and_what_grew() {
    let before = [
        holder(670, "Safari", 73, 300),
        holder(669, "Notes", 91, 250),
        holder(1, "helper", 10, 40),
        holder(2, "helper", 10, 40),
        holder(3, "helper", 10, 40),
        holder(61295, "splash", 557, 25 * 1024),
    ];
    let after = [
        holder(670, "Safari", 333, 300),
        holder(669, "Notes", 301, 250),
        // Every process of one name counts together: 3 × 80 MiB.
        holder(1, "helper", 90, 40),
        holder(2, "helper", 90, 40),
        holder(3, "helper", 90, 40),
        holder(61295, "splash", 557, 25 * 1024 + 2150),
    ];
    assert_eq!(
        attribute(Kind::Compression, GIB, &before, &after),
        Attribution::Named {
            // Two at most, the most squeezed first; `helper` is the third.
            movers: vec![("Safari".into(), 260 * MIB), ("helper".into(), 240 * MIB)],
            grower: Some(("splash".into(), 2150 * MIB)),
        }
    );
    // Squeezed with nothing growing enough to name: the squeezed alone.
    let steady: Vec<Holder> = after
        .iter()
        .map(|now| Holder {
            footprint: before.iter().find(|b| b.pid == now.pid).unwrap().footprint,
            ..now.clone()
        })
        .collect();
    assert!(matches!(
        attribute(Kind::Compression, GIB, &before, &steady),
        Attribution::Named { grower: None, .. }
    ));
    // Nothing squeezed enough, but one process grew: it alone.
    assert_eq!(
        attribute(
            Kind::Compression,
            GIB,
            &[holder(61295, "splash", 557, 25 * 1024)],
            &[holder(61295, "splash", 560, 25 * 1024 + 900)]
        ),
        Attribution::Named {
            movers: Vec::new(),
            grower: Some(("splash".into(), 900 * MIB)),
        }
    );
}

fn report(kind: Kind, attribution: Attribution) -> Report {
    Report {
        kind,
        started_ms: 1_000_000,
        ended_ms: 1_002_000,
        bytes: 150 * MIB,
        peak: 67 * MIB,
        open: false,
        attribution,
    }
}

#[test]
fn a_spike_is_told_in_the_journals_and_the_titles_words() {
    let read_back = report(
        Kind::Decompression,
        Attribution::Named {
            movers: vec![("WindowServer".into(), 140 * MIB)],
            grower: None,
        },
    );
    assert_eq!(
        read_back.journal(),
        "decompressed 150.0 MiB in 2s · WindowServer read back 140.0 MiB"
    );
    assert_eq!(
        read_back.who().as_deref(),
        Some("decompressed 140.0 MiB · WindowServer")
    );
    // A reading, not a shortage: never a warning colour.
    assert_eq!(read_back.tone(), Tone::Blue);

    let squeezed = Report {
        bytes: GIB + GIB / 5,
        ended_ms: 1_009_000,
        ..report(
            Kind::Compression,
            Attribution::Named {
                movers: vec![("Safari".into(), 250 * MIB), ("Notes".into(), 140 * MIB)],
                grower: Some(("splash".into(), 2150 * MIB)),
            },
        )
    };
    assert_eq!(
        squeezed.journal(),
        "compressed 1.2 GiB in 9s · Safari, Notes squeezed 390.0 MiB · splash grew 2.1 GiB"
    );
    assert_eq!(
        squeezed.who().as_deref(),
        Some("Safari, Notes squeezed for splash")
    );
    assert_eq!(squeezed.tone(), Tone::Yellow);

    // The process that grew is the one squeezed (the owner's server,
    // 2026-12-05 02:52): one fact, said once, not `splash squeezed … ·
    // splash grew …`.
    let own = Report {
        bytes: GIB + 614 * MIB,
        ended_ms: 1_010_000,
        ..report(
            Kind::Compression,
            Attribution::Named {
                movers: vec![("splash".into(), 324 * MIB)],
                grower: Some(("splash".into(), 553 * MIB + 819 * 1024)),
            },
        )
    };
    assert_eq!(
        own.journal(),
        "compressed 1.6 GiB in 10s · splash grew 553.8 MiB, 324.0 MiB of it compressed"
    );
    assert_eq!(
        own.who().as_deref(),
        Some("splash grew 553.8 MiB, 324.0 MiB of it compressed")
    );
    // Others squeezed beside it: they are named, and the grower's own part
    // goes with its growth.
    let both = Report {
        bytes: GIB + 614 * MIB,
        ended_ms: 1_010_000,
        ..report(
            Kind::Compression,
            Attribution::Named {
                movers: vec![("Safari".into(), 400 * MIB), ("splash".into(), 324 * MIB)],
                grower: Some(("splash".into(), 2 * GIB)),
            },
        )
    };
    assert_eq!(
        both.journal(),
        "compressed 1.6 GiB in 10s · Safari squeezed 400.0 MiB · splash grew 2.0 GiB, 324.0 MiB of it compressed"
    );
    assert_eq!(both.who().as_deref(), Some("Safari squeezed for splash"));

    // Readings that name no one say so; no readings say nothing of who.
    let nobody = report(Kind::Decompression, Attribution::NoSingleProcess);
    assert_eq!(
        nobody.journal(),
        "decompressed 150.0 MiB in 2s · no single process"
    );
    assert_eq!(nobody.who().as_deref(), Some("no single process"));
    let unread = report(Kind::Decompression, Attribution::Unread);
    assert_eq!(unread.journal(), "decompressed 150.0 MiB in 2s");
    assert_eq!(unread.who(), None);
    // A long name is cut, not left to fill the row.
    let long = report(
        Kind::Decompression,
        Attribution::Named {
            movers: vec![("Google Chrome Helper (Renderer)".into(), 140 * MIB)],
            grower: None,
        },
    );
    assert_eq!(
        long.who().as_deref(),
        Some("decompressed 140.0 MiB · Google Chrome Helper (R…")
    );
}

#[test]
fn a_reading_is_taken_every_five_seconds_and_about_every_second_in_a_spike() {
    let host = FakeHost::default().command(TOP_KEY, &top(&[(1, "launchd", "0B", "18M")]));
    let mut tracker = Tracker::default();
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    tracker.read(&host, at(0), false, None);
    assert_eq!(reads(&host), 1);
    tracker.read(&host, at(1_000), false, None);
    tracker.read(&host, at(4_900), false, None);
    assert_eq!(reads(&host), 1, "quiet: not before five seconds");
    tracker.read(&host, at(5_000), false, None);
    assert_eq!(reads(&host), 2);
    // The compressor moves: at once, since the last is a second old.
    tracker.read(&host, at(5_500), true, None);
    assert_eq!(reads(&host), 2, "not within a second of the last");
    tracker.read(&host, at(6_000), true, None);
    assert_eq!(reads(&host), 3);
    // While a spike is open the spacing holds though this sample is quiet.
    tracker.follow(1_000, 0, 70 * MIB, thresholds());
    tracker.read(&host, at(7_000), false, None);
    assert_eq!(reads(&host), 4);
    // Switched off, top is not run at all, and what was read is dropped.
    let config = Config {
        compressed_processes: Some(false),
        ..Config::default()
    };
    tracker.apply(&config);
    tracker.read(&host, at(60_000), true, None);
    assert_eq!(reads(&host), 4);
    assert!(tracker.view().holders.is_empty());
    assert!(!Tracker::from_config(&config).enabled);
    assert!(Tracker::from_config(&Config::default()).enabled);
    // Output with no screen (`--once`, `stream`, `serve`) has nowhere to
    // name a process, so it reads nothing either.
    let mut headless = Tracker {
        shown: false,
        ..Tracker::default()
    };
    headless.read(&host, at(0), true, None);
    assert_eq!(reads(&host), 4);
}

#[test]
fn a_reading_that_fails_is_tried_again_rarely() {
    // No top on this host: each try costs a process and tells nothing.
    let host = FakeHost::default();
    let mut tracker = Tracker::default();
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    for second in 0..60 {
        tracker.read(&host, at(second), second % 2 == 0, None);
    }
    assert_eq!(reads(&host), 1, "a minute before the next try");
    tracker.read(&host, at(60), false, None);
    assert_eq!(reads(&host), 2);
    // Twice as long after each failure in a row.
    tracker.read(&host, at(60 + 119), true, None);
    assert_eq!(reads(&host), 2);
    tracker.read(&host, at(60 + 120), true, None);
    assert_eq!(reads(&host), 3);
    assert!(tracker.view().holders.is_empty());
}

/// One time base for every reading these tests take.
fn base() -> Instant {
    static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *BASE.get_or_init(Instant::now)
}

/// Follow `traffic` (compressed, decompressed, in MiB/s), a sample a
/// second from second 1, taking readings as the collector does.
fn follow(tracker: &mut Tracker, host: &FakeHost, traffic: &[(u64, u64)]) {
    follow_on(tracker, host, 0, traffic);
}

/// The owner's spike of 2026-12-04 22:12:43: nothing compressed, 59 and
/// 67 MiB/s read back for two samples, then a tail.
const READ_BACK: [(u64, u64); 6] = [(0, 0), (0, 59), (0, 67), (0, 15), (0, 9), (0, 0)];

fn window_server_host() -> FakeHost {
    FakeHost::default()
        .command(
            TOP_KEY,
            &top(&[
                (443, "WindowServer", "242M", "740M"),
                (670, "Safari", "73M", "77M"),
                (61295, "splash", "557M", "27G"),
            ]),
        )
        .command(
            TOP_KEY,
            &top(&[
                (443, "WindowServer", "102M", "740M"),
                (670, "Safari", "73M", "77M"),
                (61295, "splash", "557M", "27G"),
            ]),
        )
}

#[test]
fn a_decompression_spike_is_put_on_the_process_that_read_its_memory_back() {
    let host = window_server_host();
    let mut tracker = Tracker::default();
    follow(&mut tracker, &host, &READ_BACK[..3]);
    // Still moving: on screen already, not yet for the Journal.
    let open = tracker.view().spike.expect("told once it reached the rate");
    assert!(open.open);
    assert_eq!(open.kind, Kind::Decompression);
    assert_eq!(tracker.ended, None);
    follow_on(&mut tracker, &host, 3, &READ_BACK[3..5]);
    assert_eq!(tracker.ended, None, "quiet for two seconds: not over");
    follow_on(&mut tracker, &host, 5, &READ_BACK[5..]);
    let ended = tracker.ended.clone().expect("three quiet seconds end it");
    assert_eq!(
        ended.journal(),
        "decompressed 150.0 MiB in 2s · WindowServer read back 140.0 MiB"
    );
    assert_eq!(ended.peak, 67 * MIB);
    assert!(!ended.open);
    assert_eq!(tracker.view().spike, Some(ended));
    // The next sample has nothing to tell; the screen keeps the last told.
    follow_on(&mut tracker, &host, 6, &[(0, 0)]);
    assert_eq!(tracker.ended, None);
    assert!(tracker.view().spike.is_some());
}

/// `follow`, continuing after `second` seconds.
fn follow_on(tracker: &mut Tracker, host: &FakeHost, second: u64, traffic: &[(u64, u64)]) {
    let start = base();
    let trigger = trigger(thresholds());
    for (offset, (compress, decompress)) in traffic.iter().enumerate() {
        let second = second + offset as u64 + 1;
        let (compress, decompress) = (compress * MIB, decompress * MIB);
        tracker.read(
            host,
            start + Duration::from_secs(second),
            compress >= trigger || decompress >= trigger,
            Some(PS),
        );
        tracker.follow(
            1_800_000_000_000 + second * 1_000,
            compress,
            decompress,
            thresholds(),
        );
    }
}

#[test]
fn a_compression_spike_names_the_squeezed_and_what_they_were_squeezed_for() {
    let host = FakeHost::default()
        .command(
            TOP_KEY,
            &top(&[
                (670, "Safari", "73M", "300M"),
                (669, "Notes", "91M", "250M"),
                (61295, "splash", "557M", "25G"),
            ]),
        )
        .command(
            TOP_KEY,
            &top(&[
                (670, "Safari", "333M", "300M"),
                (669, "Notes", "301M", "250M"),
                (61295, "splash", "557M", "27G"),
            ]),
        )
        .footprint(61295, 25 * GIB);
    let mut tracker = Tracker::default();
    // A quiet second, then 1 GiB compressed in five (with some read back).
    follow(&mut tracker, &host, &[(0, 0)]);
    // The model grew while the others were squeezed.
    let host = host.footprint(61295, 25 * GIB + 2150 * MIB);
    let mut traffic = vec![(205, 20); 5];
    traffic.extend([(0, 0); 3]);
    follow_on(&mut tracker, &host, 1, &traffic);
    let ended = tracker.ended.clone().expect("ended");
    assert_eq!(ended.kind, Kind::Compression);
    assert_eq!(
        ended.journal(),
        "compressed 1.0 GiB in 5s · Safari, Notes squeezed 470.0 MiB · splash grew 2.1 GiB"
    );
    assert_eq!(
        ended.who().as_deref(),
        Some("Safari, Notes squeezed for splash")
    );
    assert_eq!(ended.tone(), Tone::Yellow);
}

#[test]
fn a_spike_under_the_warning_rate_is_not_told() {
    let host = window_server_host();
    let mut tracker = Tracker::default();
    // 40 MiB/s moves the bookkeeping, but is no spike worth a row.
    follow(
        &mut tracker,
        &host,
        &[(0, 0), (0, 40), (0, 40), (0, 0), (0, 0), (0, 0), (0, 0)],
    );
    assert_eq!(tracker.ended, None);
    assert_eq!(tracker.view().spike, None);
}

#[test]
fn a_spike_without_readings_to_compare_is_told_without_names() {
    // Reading switched off: the size and the time alone.
    let host = window_server_host();
    let mut off = Tracker {
        enabled: false,
        ..Tracker::default()
    };
    follow(&mut off, &host, &READ_BACK);
    assert_eq!(reads(&host), 0, "top is not run");
    let ended = off.ended.clone().expect("still followed and told");
    assert_eq!(ended.attribution, Attribution::Unread);
    assert_eq!(ended.journal(), "decompressed 150.0 MiB in 2s");

    // A spike before the first reading has nothing from before it.
    let host = window_server_host();
    let mut early = Tracker::default();
    follow(&mut early, &host, &READ_BACK[1..]);
    assert_eq!(
        early.ended.clone().expect("ended").attribution,
        Attribution::Unread
    );

    // A reading from before its last moving sample has not seen all of
    // it, so it is not compared.
    let host = window_server_host();
    let mut stale = Tracker::default();
    stale.read(&host, Instant::now(), false, Some(PS));
    for (second, (compress, decompress)) in READ_BACK.iter().enumerate() {
        stale.follow(
            1_800_000_000_000 + second as u64 * 1_000,
            compress * MIB,
            decompress * MIB,
            thresholds(),
        );
    }
    assert_eq!(
        stale.ended.clone().expect("ended").attribution,
        Attribution::Unread
    );
}

#[test]
fn a_name_does_not_come_and_go_between_readings() {
    let host = window_server_host();
    let mut tracker = Tracker::default();
    follow(&mut tracker, &host, &[(0, 0), (0, 70)]);
    let named = tracker.view().spike.expect("told").attribution;
    assert!(matches!(named, Attribution::Named { .. }));
    // The next sample still moves, and no reading was due for it: what the
    // last reading said of this spike stands.
    tracker.follow(1_800_000_000_000 + 3_000, 0, 70 * MIB, thresholds());
    let still = tracker.view().spike.expect("told");
    assert_eq!(still.attribution, named);
    assert_eq!(still.bytes, 140 * MIB);
    // And when it ends with no newer reading, the row still names it.
    for second in 4..=6 {
        tracker.follow(1_800_000_000_000 + second * 1_000, 0, 0, thresholds());
    }
    assert_eq!(
        tracker.ended.clone().expect("ended").journal(),
        "decompressed 140.0 MiB in 2s · WindowServer read back 140.0 MiB"
    );
}

#[test]
fn a_spike_that_never_rests_is_told_after_a_minute() {
    let host = window_server_host();
    let mut tracker = Tracker::default();
    follow(&mut tracker, &host, &[(0, 0)]);
    follow_on(&mut tracker, &host, 1, &[(0, 70); 59]);
    assert_eq!(tracker.ended, None);
    follow_on(&mut tracker, &host, 60, &[(0, 70)]);
    let ended = tracker.ended.clone().expect("told at a minute");
    assert_eq!(ended.bytes, 60 * 70 * MIB);
    // What follows is a spike of its own.
    follow_on(&mut tracker, &host, 61, &[(0, 70)]);
    assert!(tracker.view().spike.is_some_and(|spike| spike.open));
}

#[test]
fn the_view_names_a_spike_while_it_moves_and_for_half_a_minute_after() {
    let told = report(Kind::Decompression, Attribution::Unread);
    let at = |ms: u64| View {
        spike: Some(told.clone()),
        at_ms: Some(told.ended_ms + ms),
        ..View::default()
    };
    assert_eq!(at(0).recent_spike(), Some(&told));
    assert_eq!(at(RECENT_MS).recent_spike(), Some(&told));
    assert_eq!(at(RECENT_MS + 1).recent_spike(), None);
    // One still moving is recent however long it has run.
    let open = View {
        spike: Some(Report { open: true, ..told }),
        at_ms: Some(u64::MAX),
        ..View::default()
    };
    assert!(open.recent_spike().is_some());
    // No sample followed yet: nothing to be recent against.
    assert_eq!(View::default().recent_spike(), None);
}

#[test]
fn a_second_of_compression_is_a_blip_and_three_are_heavy() {
    let host = FakeHost::default();
    // The owner's build-up, 2026-12-05 02:50–02:52: about a second at a
    // time, up to 110 MiB/s. Never heavy, never told.
    let mut blips = Tracker::default();
    for (second, compress) in [0, 40, 0, 0, 110, 0, 0, 0, 91, 0, 0, 0, 87, 59, 0, 0, 0, 0]
        .iter()
        .enumerate()
    {
        follow_on(&mut blips, &host, second as u64, &[(*compress, 0)]);
        assert!(!blips.heavy_now(), "second {second}");
        assert_eq!(blips.turned_heavy(), None);
        assert_eq!(blips.ended, None, "a blip writes nothing");
    }
    assert_eq!(blips.view().spike, None);

    // Three seconds at the warning rate: heavy from the third, which says
    // how many samples of the spike were drawn before it counted.
    let mut sustained = Tracker::default();
    follow(&mut sustained, &host, &[(0, 0), (70, 0), (70, 0)]);
    assert!(!sustained.heavy_now());
    follow_on(&mut sustained, &host, 3, &[(70, 0)]);
    assert!(sustained.heavy_now());
    assert_eq!(sustained.turned_heavy(), Some(3));
    // It stays heavy while pages are still compressed above the exit rate,
    // and is not once they are not.
    follow_on(&mut sustained, &host, 4, &[(40, 0)]);
    assert!(sustained.heavy_now());
    assert_eq!(sustained.turned_heavy(), None, "said once");
    follow_on(&mut sustained, &host, 5, &[(10, 0)]);
    assert!(!sustained.heavy_now());
    follow_on(&mut sustained, &host, 6, &[(0, 0), (0, 0)]);
    assert_eq!(
        sustained.ended.clone().map(|spike| spike.kind),
        Some(Kind::Compression)
    );

    // A gibibyte in one spike is heavy however short: 865 MiB/s for a
    // second is not yet, the second sample takes it past.
    let mut burst = Tracker::default();
    follow(&mut burst, &host, &[(0, 0), (865, 0)]);
    assert!(!burst.heavy_now());
    follow_on(&mut burst, &host, 2, &[(400, 0)]);
    assert!(burst.heavy_now());
    assert_eq!(burst.turned_heavy(), Some(2));

    // Sampler ticks a little short of a second still add up to three.
    let mut jitter = Tracker::default();
    for (index, ms) in [0u64, 900, 1_800, 2_700].iter().enumerate() {
        jitter.follow(
            1_800_000_000_000 + ms,
            if index == 0 { 0 } else { 70 * MIB },
            0,
            thresholds(),
        );
    }
    assert!(jitter.heavy_now());
}

#[test]
fn the_programs_holding_the_most_compressed_memory_count_by_name() {
    let holders = [
        holder(1, "Google Chrome Helper", 300, 320),
        holder(2, "Google Chrome Helper", 250, 260),
        holder(61295, "splash", 557, 27 * 1024),
        holder(9, "idle", 0, 4),
    ];
    assert_eq!(
        largest(&holders),
        [
            ("splash".to_owned(), 557 * MIB),
            ("Google Chrome Helper".to_owned(), 550 * MIB),
        ]
    );
}

/// A Mac serving a model, a second after `second` seconds, as the
/// collector concludes it.
fn sample(second: u64, compress: u64, decompress: u64) -> Sample {
    Sample {
        ts: Some(1_800_000_000_000 + second * 1_000),
        updated: format!("12:00:{second:02}"),
        rate_ready: true,
        vm_available: true,
        swap_available: true,
        total_memory: 36 * GIB,
        availability: Some(40),
        pressure: "GREEN".into(),
        llm_count: 1,
        compress: compress * MIB,
        decompress: decompress * MIB,
        ..Sample::default()
    }
}

fn conclude(collector: &mut Collector, host: &FakeHost, traffic: &[(u64, u64)]) {
    let start = Instant::now();
    let trigger = trigger(thresholds());
    for (second, (compress, decompress)) in traffic.iter().enumerate() {
        let second = second as u64 + 1;
        collector.compressed.read(
            host,
            start + Duration::from_secs(second),
            compress * MIB >= trigger || decompress * MIB >= trigger,
            Some(PS),
        );
        collector.conclude(sample(second, *compress, *decompress), Instant::now());
    }
}

fn rows(collector: &Collector) -> Vec<String> {
    collector
        .signals
        .iter()
        .map(|event| format!("{} {}", event.state, event.summary))
        .collect()
}

#[test]
fn a_decompression_blip_is_one_neutral_journal_row_and_changes_no_state() {
    let host = window_server_host();
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(host.clone()),
        Platform::MacOs,
        None,
    );
    conclude(&mut collector, &host, &READ_BACK);
    // Memory read back is not memory running short: the state never left
    // LLM READY, so there is no COMPRESSION ACTIVE row and no LLM READY row
    // for coming back from one.
    assert!(collector
        .signals
        .iter()
        .all(|event| event.state != "COMPRESSION ACTIVE" && event.state != "LLM READY"));
    assert_eq!(collector.current.impact, "LLM READY");
    let spike: Vec<_> = collector
        .signals
        .iter()
        .filter(|event| event.state == "COMPRESSION")
        .collect();
    assert_eq!(spike.len(), 1, "{:?}", rows(&collector));
    assert_eq!(
        spike[0].summary,
        "decompressed 150.0 MiB in 2s · WindowServer read back 140.0 MiB"
    );
    assert_eq!(spike[0].tone, Tone::Blue);
    assert_eq!(spike[0].kind, crate::domain::EventKind::Paging);
    assert!(spike[0].preview);
    // The lane: the sample at the warning rate is blue, none is graded.
    let tones: Vec<Tone> = collector
        .compression_history
        .iter()
        .map(|point| point.tone)
        .collect();
    assert_eq!(
        tones,
        [
            Tone::Green,
            Tone::Green,
            Tone::Blue,
            Tone::Green,
            Tone::Green,
            Tone::Green
        ]
    );
    // What the interface is handed: the spike and who holds what now.
    let view = &collector.view.compressed;
    assert_eq!(
        view.spike.as_ref().map(|spike| spike.kind),
        Some(Kind::Decompression)
    );
    assert_eq!(view.of(443), Some(102 * MIB));
    assert_eq!(
        view.largest.first().map(|(name, _)| name.as_str()),
        Some("splash")
    );
}

#[test]
fn a_compression_spike_is_one_row_when_it_ends_not_a_state_row_at_each_edge() {
    let host = FakeHost::default()
        .command(
            TOP_KEY,
            &top(&[
                (670, "Safari", "73M", "300M"),
                (61295, "splash", "557M", "25G"),
            ]),
        )
        .command(
            TOP_KEY,
            &top(&[
                (670, "Safari", "373M", "300M"),
                (61295, "splash", "557M", "25G"),
            ]),
        );
    let mut collector = Collector::with_host(
        60,
        offline_config(),
        Box::new(host.clone()),
        Platform::MacOs,
        None,
    );
    let mut traffic = vec![(0, 0)];
    traffic.extend([(100, 0); 3]);
    traffic.extend([(0, 0); 4]);
    conclude(&mut collector, &host, &traffic);
    let told: Vec<String> = rows(&collector)
        .into_iter()
        .filter(|row| row.contains("COMPRESSION") || row.starts_with("LLM READY"))
        .collect();
    assert_eq!(
        told,
        ["COMPRESSION compressed 300.0 MiB in 3s · Safari squeezed 300.0 MiB"],
        "{:?}",
        rows(&collector)
    );
    // Three seconds at the warning rate are heavy compression: graded in
    // the lane, the two samples drawn before it counted included, and the
    // state while they lasted.
    let tones: Vec<Tone> = collector
        .compression_history
        .iter()
        .map(|point| point.tone)
        .collect();
    assert_eq!(
        tones,
        [
            Tone::Green,
            Tone::Yellow,
            Tone::Yellow,
            Tone::Yellow,
            Tone::Green,
            Tone::Green,
            Tone::Green,
            Tone::Green
        ]
    );
    // Heavy compression is a memory episode: its own row tells it in the
    // preview, and the spike's row is kept for the full Journal.
    let memory: Vec<&crate::domain::SignalEvent> = collector
        .signals
        .iter()
        .filter(|event| event.state == "MEMORY")
        .collect();
    assert_eq!(memory.len(), 1, "{:?}", rows(&collector));
    assert!(
        memory[0]
            .summary
            .starts_with("heavy compression 100.0 MiB/s"),
        "{}",
        memory[0].summary
    );
    assert!(memory[0].preview);
    assert!(collector
        .signals
        .iter()
        .filter(|event| event.state == "COMPRESSION")
        .all(|event| !event.preview));
    assert_eq!(
        collector
            .signals
            .iter()
            .find(|event| event.state == "COMPRESSION")
            .map(|event| event.tone),
        Some(Tone::Yellow)
    );
}

#[test]
fn only_a_mac_reads_top_and_only_while_it_is_switched_on() {
    let listing = "/bin/ps -axo pid=,rss=,%cpu=,%mem=,state=,pagein=,args=";
    let host = window_server_host().command(listing, PS);
    let mut mac = Collector::with_host(
        60,
        offline_config(),
        Box::new(host.clone()),
        Platform::MacOs,
        None,
    );
    mac.sample();
    assert_eq!(reads(&host), 1);
    assert_eq!(mac.view.compressed.of(443), Some(242 * MIB));
    // Named from the collector's own process listing.
    assert!(mac
        .view
        .compressed
        .holders
        .iter()
        .any(|holder| holder.name == "WindowServer"));

    let host = window_server_host();
    let mut linux = Collector::with_host(
        60,
        offline_config(),
        Box::new(host.clone()),
        Platform::Linux,
        None,
    );
    linux.sample();
    assert_eq!(reads(&host), 0);
    assert!(linux.view.compressed.holders.is_empty());

    let host = window_server_host();
    let mut off = Collector::with_host(
        60,
        Config {
            compressed_processes: Some(false),
            ..offline_config()
        },
        Box::new(host.clone()),
        Platform::MacOs,
        None,
    );
    off.sample();
    assert_eq!(reads(&host), 0);
}

/// The Overview at `width`, as rows of text and the buffer behind them.
fn overview(app: &crate::app::App, width: u16) -> (Vec<String>, ratatui::buffer::Buffer) {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 50)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let rows = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect();
    (rows, buffer)
}

/// An Overview whose paging panel has nothing but this compressor lane:
/// each point is all traffic, how much of it was compression, its colour
/// and how many seconds ago it was sampled.
fn app_with_lane(lane: &[(u64, u64, Tone, u64)]) -> crate::app::App {
    let mut app = crate::tests::test_app(0);
    crate::tests::populate_dashboard_fixture(&mut app);
    app.collector.current.pressure = "GREEN".into();
    let now = std::time::SystemTime::now();
    let quiet = |history: &mut std::collections::VecDeque<crate::domain::ChartPoint>, tone| {
        history.clear();
        for _ in 0..lane.len() {
            crate::history::push_history_with_tone(history, Some(0), tone, 300);
        }
    };
    quiet(&mut app.collector.swap_history, Tone::Green);
    quiet(&mut app.collector.file_history, Tone::Blue);
    app.collector.compression_history.clear();
    for (value, compress, tone, ago) in lane {
        crate::history::push_split_history(
            &mut app.collector.compression_history,
            Some(*value),
            *tone,
            crate::domain::Split {
                lower: *compress,
                lower_tone: *tone,
                upper_tone: *tone,
                table: 0,
            },
            300,
        );
        app.collector
            .compression_history
            .back_mut()
            .unwrap()
            .observed_at = now - Duration::from_secs(*ago);
    }
    app.collector.compressed.at_ms = crate::collector::epoch_millis(now);
    app
}

fn told_now(kind: Kind, attribution: Attribution) -> Report {
    let now = crate::collector::epoch_millis(std::time::SystemTime::now()).unwrap();
    Report {
        started_ms: now - 2_000,
        ended_ms: now,
        ..report(kind, attribution)
    }
}

/// The colour of the first cell of `words` on the screen.
fn colour_of(
    rows: &[String],
    buffer: &ratatui::buffer::Buffer,
    words: &str,
) -> ratatui::style::Color {
    let (y, row) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row.contains(words))
        .unwrap_or_else(|| panic!("{words}\n{}", rows.join("\n")));
    let x = row[..row.find(words).unwrap()].chars().count();
    buffer[(x as u16, y as u16)].fg
}

#[test]
fn the_paging_title_says_memory_is_read_back_now_and_the_edge_names_who() {
    let mut app = app_with_lane(&[
        (0, 0, Tone::Green, 2),
        (67 * MIB, 0, Tone::Blue, 1),
        (9 * MIB, 0, Tone::Green, 0),
    ]);
    app.collector.compressed.spike = Some(told_now(
        Kind::Decompression,
        Attribution::Named {
            movers: vec![("WindowServer".into(), 140 * MIB)],
            grower: None,
        },
    ));
    // The title is what moves now; the process is on the bottom edge.
    let (rows, buffer) = overview(&app, 180);
    let screen = rows.join("\n");
    assert!(screen.contains("decompressing 67.0 MiB/s"), "{screen}");
    assert!(
        screen.contains("decompressed 140.0 MiB · WindowServer"),
        "{screen}"
    );
    assert!(!screen.contains("memory is tight"), "{screen}");
    assert!(!screen.contains("heavy compression"), "{screen}");
    // Neutral: the blue of a reading, not a warning colour, title and edge.
    assert_eq!(
        colour_of(&rows, &buffer, "decompressing"),
        Tone::Blue.color()
    );
    assert_eq!(
        colour_of(&rows, &buffer, "decompressed 140.0 MiB"),
        Tone::Blue.color()
    );
    // With more room the process still has the edge, once.
    let wide = overview(&app, 260).0.join("\n");
    assert!(wide.contains("decompressing 67.0 MiB/s"), "{wide}");
    assert_eq!(
        wide.matches("decompressed 140.0 MiB · WindowServer")
            .count(),
        1,
        "{wide}"
    );
    // For a look at it: MLXTOP_SPIKE_RENDER_OUT=FILE writes this screen.
    if let Some(path) = std::env::var_os("MLXTOP_SPIKE_RENDER_OUT") {
        std::fs::write(path, crate::tests::render_app(&app, 180, 43)).unwrap();
    }

    // Readings that name no one, and no readings at all: nothing on the edge.
    app.collector.compressed.spike =
        Some(told_now(Kind::Decompression, Attribution::NoSingleProcess));
    let screen = overview(&app, 180).0.join("\n");
    assert!(!screen.contains("no single process"), "{screen}");
    app.collector.compressed.spike = Some(told_now(Kind::Decompression, Attribution::Unread));
    let screen = overview(&app, 180).0.join("\n");
    assert!(screen.contains("decompressing 67.0 MiB/s"), "{screen}");

    // More than half a minute after a spike its processes leave the edge;
    // and what the lane drew more than ten seconds ago is not "now".
    let mut app = app_with_lane(&[
        (0, 0, Tone::Green, 60),
        (67 * MIB, 0, Tone::Blue, 45),
        (9 * MIB, 0, Tone::Green, 0),
    ]);
    let mut old = told_now(
        Kind::Decompression,
        Attribution::Named {
            movers: vec![("WindowServer".into(), 140 * MIB)],
            grower: None,
        },
    );
    old.ended_ms -= 45_000;
    old.started_ms -= 45_000;
    app.collector.compressed.spike = Some(old);
    let screen = overview(&app, 180).0.join("\n");
    assert!(screen.contains("memory not tight"), "{screen}");
    assert!(
        !screen.contains("decompressed 140.0 MiB · WindowServer"),
        "{screen}"
    );
}

#[test]
fn the_paging_title_says_what_is_compressed_now_and_the_edge_names_who() {
    let mut app = app_with_lane(&[
        (0, 0, Tone::Green, 2),
        (200 * MIB, 200 * MIB, Tone::Yellow, 1),
        (210 * MIB, 200 * MIB, Tone::Yellow, 0),
    ]);
    // No readings: the rate alone.
    let (rows, buffer) = overview(&app, 180);
    let screen = rows.join("\n");
    assert!(screen.contains("compressing 200.0 MiB/s"), "{screen}");
    // Graded, as the lane is.
    assert_eq!(
        colour_of(&rows, &buffer, "compressing 200.0"),
        Tone::Yellow.color()
    );
    app.collector.compressed.spike = Some(told_now(
        Kind::Compression,
        Attribution::Named {
            movers: vec![("Safari".into(), 260 * MIB), ("Notes".into(), 210 * MIB)],
            grower: Some(("splash".into(), 2150 * MIB)),
        },
    ));
    let (rows, buffer) = overview(&app, 180);
    let screen = rows.join("\n");
    assert!(screen.contains("compressing 200.0 MiB/s"), "{screen}");
    assert!(
        screen.contains("Safari, Notes squeezed for splash"),
        "{screen}"
    );
    assert_eq!(
        colour_of(&rows, &buffer, "Safari, Notes squeezed"),
        Tone::Yellow.color()
    );
    // Under the OS's own warning the title leads with it.
    app.collector.current.pressure = "YELLOW".into();
    let screen = overview(&app, 180).0.join("\n");
    assert!(
        screen.contains("pressure watch · compressing 200.0 MiB/s"),
        "{screen}"
    );
    app.collector.current.pressure = "GREEN".into();

    // A second of compression (the lane's own green) is a blip: the title
    // has nothing to say of it.
    let app = app_with_lane(&[
        (0, 0, Tone::Green, 2),
        (105 * MIB, 105 * MIB, Tone::Green, 1),
        (0, 0, Tone::Green, 0),
    ]);
    let screen = overview(&app, 180).0.join("\n");
    assert!(screen.contains("memory not tight"), "{screen}");
    // The separate compression footer can still show the raw rates.
    let title = screen
        .lines()
        .find(|line| line.contains("swap activity"))
        .unwrap();
    assert!(!title.contains("compressing"), "{screen}");
}

#[test]
fn processes_shows_who_holds_compressed_memory_and_sorts_by_it() {
    use crate::app::TopSort;
    use crate::domain::LlmProcess;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let process = |pid: u32, name: &str, rss_mib: u64| LlmProcess {
        pid,
        name: name.into(),
        command: format!("/opt/{name}"),
        rss: rss_mib * MIB,
        cpu: 1.0,
        memory_percent: Some(1.0),
        state: "S".into(),
        pageins: None,
        pagein_rate: None,
        footprint: None,
        gpu_time_ns: None,
        gpu_percent: None,
    };
    let mut app = crate::tests::test_app(1);
    app.collector.current.llm_processes = vec![
        process(60678, "omlx-server", 421),
        process(61295, "splash", 300),
    ];
    // Without a reading (another OS, or switched off): no column.
    let plain = crate::tests::render_app(&app, 130, 30);
    assert!(!plain.contains("COMPRESSED"), "{plain}");
    assert!(!plain.contains("compressed memory"), "{plain}");
    let press = |app: &mut crate::app::App| {
        app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
    };
    for _ in 0..4 {
        press(&mut app);
    }
    assert_eq!(app.top_sort, TopSort::Rss, "no compressed order to offer");

    let holders = vec![
        holder(61295, "splash", 557, 27 * 1024),
        holder(60678, "omlx-server", 283, 421),
        holder(964, "WeatherMenu", 149, 193),
        holder(443, "WindowServer", 102, 740),
    ];
    app.collector.compressed = View {
        largest: Arc::new(largest(&holders)),
        holders: Arc::new(holders),
        spike: None,
        at_ms: None,
    };
    let screen = crate::tests::render_app(&app, 130, 30);
    assert!(screen.contains("COMPRESSED"), "{screen}");
    let row = |name: &str| {
        screen
            .lines()
            .find(|line| line.contains(name) && line.contains("MiB"))
            .unwrap_or_else(|| panic!("{name}\n{screen}"))
            .to_owned()
    };
    assert!(row(" omlx-server ").contains("283.0 MiB"), "{screen}");
    assert!(row(" splash ").contains("557.0 MiB"), "{screen}");
    // Every program on the machine, most first, on the table's edge.
    assert!(
        screen.contains(
            "compressed memory · splash 557.0 MiB · omlx-server 283.0 MiB · WeatherMenu 149.0 MiB"
        ),
        "{screen}"
    );
    // RSS → CPU → PID → NAME → COMPRESSED → RSS.
    for _ in 0..4 {
        press(&mut app);
    }
    assert_eq!(app.top_sort, TopSort::Compressed);
    let sorted: Vec<u32> = app
        .filtered_llm_processes()
        .iter()
        .map(|process| process.pid)
        .collect();
    assert_eq!(sorted, [61295, 60678], "most compressed first");
    assert!(crate::tests::render_app(&app, 130, 30).contains("sort COMPRESSED"));
    press(&mut app);
    assert_eq!(app.top_sort, TopSort::Rss);
    // The narrow table has no room for the column: the selected process
    // says it.
    let narrow = crate::tests::render_app(&app, 80, 30);
    assert!(narrow.contains("COMPRESSED 283.0 MiB"), "{narrow}");

    // Both optional memory columns appear on a Mac even in a 95-column terminal.
    let process = &mut app.collector.current.llm_processes[0];
    process.footprint = Some(421 * MIB);
    process.gpu_percent = Some(80.0);
    for width in [95, 100, 110, 149, 150] {
        let screen = crate::tests::render_app(&app, width, 30);
        let header = screen.lines().find(|line| line.contains("PID")).unwrap();
        for column in [
            "PROCESS",
            "FOOTPRINT",
            "COMPRESSED",
            "PAGEIN/s",
            "OS STATE",
            "PROVIDER",
        ] {
            assert!(header.contains(column), "{width} columns: {header}");
        }
        assert_eq!(header.contains("GPU%"), width >= 150);
        let row = screen.lines().find(|line| line.contains("60678")).unwrap();
        assert!(
            row.contains("283.0 MiB") && row.contains("421.0 MiB"),
            "{row}"
        );
    }
}

#[test]
fn identical_compressor_counters_allow_reuse_but_never_hide_activity() {
    let host = FakeHost::default().command(TOP_KEY, &top(&[(1, "launchd", "0B", "18M")]));
    let mut tracker = Tracker::default();
    let stamp = CompressorStamp {
        compressions: 100,
        decompressions: 40,
        logical_bytes: 60 * MIB,
    };
    let moved = CompressorStamp {
        compressions: 101,
        decompressions: 41,
        ..stamp
    };
    let at = |seconds| base() + Duration::from_secs(seconds);
    for t in [0, 5, 10, 29] {
        tracker.read_with_names(&host, at(t), false, Some(stamp), None);
    }
    assert_eq!(reads(&host), 1);
    tracker.read_with_names(&host, at(30), false, Some(stamp), None);
    assert_eq!(reads(&host), 2, "refresh the footprint even at idle");
    tracker.read_with_names(&host, at(35), false, Some(moved), None);
    assert_eq!(reads(&host), 3, "same total, but different pages");
    tracker.read_with_names(&host, at(40), false, None, None);
    assert_eq!(reads(&host), 4, "missing counters or memory pressure");
    tracker.read_with_names(&host, at(45), false, Some(stamp), None);
    tracker.read_with_names(&host, at(46), true, Some(stamp), None);
    assert_eq!(reads(&host), 6, "a spike bypasses reuse");
}
