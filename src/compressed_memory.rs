// SPDX-License-Identifier: MIT
//! Who holds compressed memory, and which processes a compressor spike
//! moved.
//!
//! macOS counts compressions and decompressions for the whole machine
//! (`vm_stat`), so a spike in either says that memory moved, not whose it
//! was. `top` lists each process's compressed memory and footprint without
//! privileges, so two readings, one from before a spike and one from after
//! it, show which processes it moved:
//!
//! - **decompression:** the processes whose compressed memory fell are the
//!   ones that read it back;
//! - **compression:** the processes whose compressed memory rose were
//!   squeezed, and the process whose footprint grew most in the same span
//!   is what they were squeezed for.
//!
//! A reading is taken every few seconds, and at once while the compressor
//! moves, never for more than a small share of the time `top` itself takes.
//! Only what the bookkeeping needs is kept: the last reading from before a
//! spike, the newest one, and the spike being followed. Compression is
//! heavy, and told, only once it has stayed at the warning rate for three
//! seconds or the spike has compressed a gibibyte: a second of compression
//! is a blip, drawn in the lane's own colour and told nowhere.
//! Decompression that reaches the warning rate is told too, but it is a
//! process reading its own memory back, not memory running short, so it is
//! told in a neutral colour and never as tight memory.
//!
//! Process names stay on screen and in the Journal: no export, recording or
//! log carries them.
use crate::config::{Config, Thresholds};
use crate::domain::{Tone, MIB};
use crate::formatting::{bytes, compact_label, duration_label};
use crate::host::Host;
use crate::logging::diagnostics_log;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The reading: every process's compressed memory and footprint.
pub(crate) const TOP: &str = "/usr/bin/top";
pub(crate) const TOP_ARGS: [&str; 4] = ["-l", "1", "-stats", "pid,command,cmprs,mem"];

/// How often a reading is taken while the compressor is quiet.
const CADENCE: Duration = Duration::from_secs(5);
/// Even with identical compressor counters, refresh footprints periodically.
const IDLE_CADENCE: Duration = Duration::from_secs(30);

/// Both directions matter. A flat total can hide pages moving between apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CompressorStamp {
    pub compressions: u64,
    pub decompressions: u64,
    pub logical_bytes: u64,
}
/// The least time between two readings while it moves.
const SPIKE_SPACING: Duration = Duration::from_secs(1);
/// A reading is never taken sooner than this many times what the last one
/// took: at most a twentieth of the time while quiet, a quarter in a spike.
const CALM_COST_FACTOR: u32 = 20;
const SPIKE_COST_FACTOR: u32 = 4;
/// A reading that took this long (or failed) is too dear to repeat soon:
/// the next waits a minute, twice as long after each one in a row.
const SLOW_READ: Duration = Duration::from_millis(500);
const SLOW_WAIT: Duration = Duration::from_secs(60);
const SLOW_WAIT_MOST: Duration = Duration::from_secs(600);
/// A spike ends once traffic has stayed under the trigger this long, and
/// is told after this long at the latest.
const ENDS_AFTER_MS: u64 = 3_000;
const LONGEST_MS: u64 = 60_000;
/// Compression is heavy once it has stayed at or above the warning rate
/// this long, or the spike has compressed this much. The sampler's ticks
/// are not exact seconds, so three samples a little short of three seconds
/// still count.
pub(crate) const HEAVY_AFTER_MS: u64 = 3_000;
const HEAVY_JITTER_MS: u64 = 300;
pub(crate) const HEAVY_BYTES: u64 = 1 << 30;
/// A process is named for at least this much moved, and at least this
/// share of the spike's bytes; two a side at most.
const NAMED_LEAST: u64 = 16 * MIB;
const NAMED_SHARE: f64 = 0.20;
const NAMED_MOST: usize = 2;
/// How long after a spike stops the paging panel keeps naming its processes.
pub(crate) const RECENT_MS: u64 = 30_000;
/// The longest a process name runs on screen.
const NAME_WIDTH: usize = 24;
/// How many holders the Processes view's edge can name.
const LARGEST: usize = 12;

/// Whether `top` is read at all: `compressed_processes` in the config,
/// unset meaning yes.
pub(crate) fn enabled(config: &Config) -> bool {
    config.compressed_processes != Some(false)
}

/// The rate at which the compressor counts as moving: a quarter of the
/// compression warning rate, so the bookkeeping starts before a spike peaks.
pub(crate) fn trigger(thresholds: Thresholds) -> u64 {
    (thresholds.compression_warn_rate / 4).max(1)
}

/// One process in a reading.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Holder {
    pub(crate) pid: u32,
    /// The executable's name: in full where the process listing has it,
    /// else as `top` cuts it (16 characters).
    pub(crate) name: String,
    /// Bytes of its memory held compressed.
    pub(crate) compressed: u64,
    /// What the OS charges it for, compressed memory included.
    pub(crate) footprint: u64,
}

/// A size as `top` prints it: `557M`, `9968K`, `27G`, `0B`, with a `+` or
/// `-` after it where it changed since top's own last sample.
pub(crate) fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim_end_matches(['+', '-']);
    let unit = text.chars().last()?;
    let scale: u64 = match unit {
        'B' => 1,
        'K' => 1 << 10,
        'M' => 1 << 20,
        'G' => 1 << 30,
        'T' => 1 << 40,
        _ => return None,
    };
    let value: f64 = text[..text.len() - unit.len_utf8()].parse().ok()?;
    (value.is_finite() && value >= 0.0).then(|| (value * scale as f64).round() as u64)
}

/// The processes of `top -l 1 -stats pid,command,cmprs,mem`: the rows under
/// its `PID` header. A command may hold spaces (`Google Chrome He`), so the
/// two sizes are read from the end of the row.
pub(crate) fn parse_top(text: &str) -> Vec<Holder> {
    text.lines()
        .skip_while(|line| !line.trim_start().starts_with("PID"))
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [pid, command @ .., compressed, footprint] = fields.as_slice() else {
                return None;
            };
            if command.is_empty() {
                return None;
            }
            Some(Holder {
                pid: pid
                    .trim_end_matches(|c: char| !c.is_ascii_digit())
                    .parse()
                    .ok()?,
                name: command.join(" "),
                compressed: parse_size(compressed)?,
                footprint: parse_size(footprint)?,
            })
        })
        .collect()
}

/// One reading of the machine: `top`'s rows, each named in full from a
/// pre-parsed `pid -> executable name` map, and with the footprint the OS
/// gives exactly where this user may read it (`top` rounds 27 GiB to a
/// whole number). Largest compressed first. `None` when `top` gave nothing.
pub(crate) fn read_with_names(
    host: &dyn Host,
    names: Option<&std::collections::HashMap<u32, String>>,
) -> Option<Vec<Holder>> {
    let text = host.command(TOP, &TOP_ARGS)?;
    let mut holders = parse_top(&text);
    if let Some(names) = names {
        for holder in &mut holders {
            if let Some(name) = names.get(&holder.pid) {
                holder.name.clone_from(name);
            }
        }
    }
    holders.sort_by(|a, b| b.compressed.cmp(&a.compressed).then(a.pid.cmp(&b.pid)));
    // Only query exact OS footprint for the top holders instead of every process
    // `top` listed (avoids hundreds of `pidrusage` syscalls per reading).
    for holder in holders.iter_mut().take(12) {
        if let Some(footprint) = host.footprint(holder.pid) {
            holder.footprint = footprint;
        }
    }
    (!holders.is_empty()).then_some(holders)
}

/// Which way a spike moved memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Pages were compressed at the warning rate: memory is being squeezed.
    Compression,
    /// Pages were read back at the warning rate, and none compressed at it.
    Decompression,
}

/// What two readings say a spike moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attribution {
    /// There was no reading from before the spike and one from after it to
    /// compare: reading is switched off, `top` failed, or the spike came
    /// before the first reading.
    Unread,
    /// The readings show no process that moved enough to name.
    NoSingleProcess,
    /// The processes that read their memory back (decompression) or were
    /// squeezed (compression), most first, with the bytes each moved; and
    /// for compression the process whose footprint grew most, with by how
    /// much.
    Named {
        movers: Vec<(String, u64)>,
        grower: Option<(String, u64)>,
    },
}

/// A compressor spike worth telling: heavy compression, or decompression
/// that reached the warning rate.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Report {
    pub(crate) kind: Kind,
    /// When its first and its last moving sample were taken, in
    /// milliseconds since the Unix epoch.
    pub(crate) started_ms: u64,
    pub(crate) ended_ms: u64,
    /// Bytes compressed, or read back, while it lasted (its tail included).
    pub(crate) bytes: u64,
    /// The highest rate it reached, in bytes per second.
    pub(crate) peak: u64,
    /// Still moving, or within its quiet tail: the figures can still grow.
    pub(crate) open: bool,
    pub(crate) attribution: Attribution,
}

fn names(movers: &[(String, u64)]) -> String {
    movers
        .iter()
        .map(|(name, _)| compact_label(name, NAME_WIDTH))
        .collect::<Vec<_>>()
        .join(", ")
}

fn moved(movers: &[(String, u64)]) -> u64 {
    movers.iter().map(|(_, bytes)| *bytes).sum()
}

impl Report {
    fn seconds(&self) -> f64 {
        (self.ended_ms.saturating_sub(self.started_ms) as f64 / 1000.0).max(1.0)
    }

    /// The colour it is told in: compression is graded as the lane is,
    /// decompression is a reading, not a shortage.
    pub(crate) fn tone(&self) -> Tone {
        match self.kind {
            Kind::Compression => Tone::Yellow,
            Kind::Decompression => Tone::Blue,
        }
    }

    /// The processes squeezed other than the one that grew, and how much
    /// of the grower's own memory was compressed: a runtime that grows is
    /// often the one squeezed too, and that is one fact, not two.
    fn squeezed(&self) -> (Vec<(String, u64)>, Option<u64>) {
        let Attribution::Named { movers, grower } = &self.attribution else {
            return (Vec::new(), None);
        };
        let grower = grower.as_ref().map(|(name, _)| name.as_str());
        let own = movers
            .iter()
            .find(|(name, _)| Some(name.as_str()) == grower)
            .map(|(_, bytes)| *bytes);
        let others = movers
            .iter()
            .filter(|(name, _)| Some(name.as_str()) != grower)
            .cloned()
            .collect();
        (others, own)
    }

    /// Whose memory it was, as the compression panel's edge says it:
    /// `decompressed 140.0 MiB · WindowServer`, `Safari, Notes squeezed for
    /// splash`, `splash grew 553.8 MiB, 324.0 MiB of it compressed`, `no
    /// single process`. `None` where no readings could be compared.
    pub(crate) fn who(&self) -> Option<String> {
        match (&self.attribution, self.kind) {
            (Attribution::Unread, _) => None,
            (Attribution::NoSingleProcess, _) => Some("no single process".into()),
            (Attribution::Named { movers, .. }, Kind::Decompression) => Some(format!(
                "decompressed {} · {}",
                bytes(moved(movers)),
                names(movers),
            )),
            (Attribution::Named { grower, .. }, Kind::Compression) => {
                let (others, own) = self.squeezed();
                Some(match (others.is_empty(), grower) {
                    (false, Some((grower, _))) => format!(
                        "{} squeezed for {}",
                        names(&others),
                        compact_label(grower, NAME_WIDTH)
                    ),
                    (false, None) => format!("{} squeezed", names(&others)),
                    (true, Some((grower, grew))) => grew_label(grower, *grew, own),
                    (true, None) => "no single process".into(),
                })
            }
        }
    }

    /// The Journal's row: `decompressed 150.0 MiB in 2s · WindowServer read
    /// back 140.0 MiB`, `compressed 1.2 GiB in 9s · Safari, Notes squeezed
    /// 390.0 MiB · splash grew 2.1 GiB`, or, where the process that grew is
    /// the one squeezed, `compressed 1.6 GiB in 10s · splash grew 553.8 MiB,
    /// 324.0 MiB of it compressed`.
    pub(crate) fn journal(&self) -> String {
        let mut row = format!(
            "{} {} in {}",
            match self.kind {
                Kind::Compression => "compressed",
                Kind::Decompression => "decompressed",
            },
            bytes(self.bytes),
            duration_label(self.seconds())
        );
        match (&self.attribution, self.kind) {
            (Attribution::Unread, _) => {}
            (Attribution::NoSingleProcess, _) => row.push_str(" · no single process"),
            (Attribution::Named { movers, .. }, Kind::Decompression) => {
                row.push_str(&format!(
                    " · {} read back {}",
                    names(movers),
                    bytes(moved(movers))
                ));
            }
            (Attribution::Named { grower, .. }, Kind::Compression) => {
                let (others, own) = self.squeezed();
                if !others.is_empty() {
                    row.push_str(&format!(
                        " · {} squeezed {}",
                        names(&others),
                        bytes(moved(&others))
                    ));
                }
                if let Some((grower, grew)) = grower {
                    row.push_str(&format!(" · {}", grew_label(grower, *grew, own)));
                }
            }
        }
        row
    }
}

/// `splash grew 553.8 MiB`, with how much of its own memory was compressed
/// where it was squeezed too: `…, 324.0 MiB of it compressed`.
fn grew_label(grower: &str, grew: u64, own: Option<u64>) -> String {
    let grew_by = format!("{} grew {}", compact_label(grower, NAME_WIDTH), bytes(grew));
    match own {
        Some(own) => format!("{grew_by}, {} of it compressed", bytes(own)),
        None => grew_by,
    }
}

/// What `before` and `after` say a spike of `kind` and `bytes` moved. A
/// process counts by its name, every process of that name together, and
/// only where both readings have its pid under the same name: one that
/// exited freed its memory, it did not read it back.
pub(crate) fn attribute(
    kind: Kind,
    bytes: u64,
    before: &[Holder],
    after: &[Holder],
) -> Attribution {
    #[derive(Default)]
    struct Moved {
        fell: u64,
        rose: u64,
        grew: i128,
    }
    let earlier: HashMap<u32, &Holder> = before.iter().map(|holder| (holder.pid, holder)).collect();
    let mut by_name: HashMap<&str, Moved> = HashMap::new();
    for now in after {
        let Some(then) = earlier.get(&now.pid).filter(|then| then.name == now.name) else {
            continue;
        };
        let entry = by_name.entry(now.name.as_str()).or_default();
        entry.fell += then.compressed.saturating_sub(now.compressed);
        entry.rose += now.compressed.saturating_sub(then.compressed);
        entry.grew += i128::from(now.footprint) - i128::from(then.footprint);
    }
    let least = NAMED_LEAST.max((bytes as f64 * NAMED_SHARE) as u64);
    let most = |amount: fn(&Moved) -> u64| {
        let mut named: Vec<(String, u64)> = by_name
            .iter()
            .map(|(name, moved)| ((*name).to_owned(), amount(moved)))
            .filter(|(_, bytes)| *bytes >= least)
            .collect();
        named.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        named.truncate(NAMED_MOST);
        named
    };
    match kind {
        Kind::Decompression => match most(|moved| moved.fell) {
            readers if readers.is_empty() => Attribution::NoSingleProcess,
            readers => Attribution::Named {
                movers: readers,
                grower: None,
            },
        },
        Kind::Compression => {
            let squeezed = most(|moved| moved.rose);
            let grower = most(|moved| u64::try_from(moved.grew).unwrap_or(0))
                .into_iter()
                .next();
            if squeezed.is_empty() && grower.is_none() {
                Attribution::NoSingleProcess
            } else {
                Attribution::Named {
                    movers: squeezed,
                    grower,
                }
            }
        }
    }
}

/// A spike while it is followed.
#[derive(Clone, Debug)]
struct Spike {
    started_ms: u64,
    last_moving_ms: u64,
    /// The sample (as `Tracker::followed` counts them) that last moved.
    last_moving: u64,
    compressed: f64,
    decompressed: f64,
    peak_compress: u64,
    peak_decompress: u64,
    /// How long compression has now stayed at or above the warning rate,
    /// and whether the spike has counted as heavy compression (it stays so).
    over_warn_ms: u64,
    heavy: bool,
    /// Once heavy: whether pages are still being compressed. It holds down
    /// to the exit rate and takes the warning rate to come back, as the
    /// state it raises does.
    active: bool,
    /// Samples it has run for, this one included.
    samples: usize,
    /// The last reading taken before it began.
    before: Option<Arc<Vec<Holder>>>,
}

impl Spike {
    /// What it comes to so far, once it is worth telling: compression that
    /// became heavy, or decompression that reached `warn`. Compared with
    /// `after`, a reading taken no earlier than its last moving sample.
    fn report(&self, after: Option<&[Holder]>, warn: u64, open: bool) -> Option<Report> {
        let kind = if self.heavy {
            Kind::Compression
        } else if self.peak_decompress >= warn {
            Kind::Decompression
        } else {
            return None;
        };
        let (bytes, peak) = match kind {
            Kind::Compression => (self.compressed, self.peak_compress),
            Kind::Decompression => (self.decompressed, self.peak_decompress),
        };
        let bytes = bytes.round() as u64;
        Some(Report {
            kind,
            started_ms: self.started_ms,
            ended_ms: self.last_moving_ms,
            bytes,
            peak,
            open,
            attribution: match (self.before.as_deref(), after) {
                (Some(before), Some(after)) => attribute(kind, bytes, before, after),
                _ => Attribution::Unread,
            },
        })
    }
}

/// What the interface draws of it: who holds compressed memory now, and the
/// spike being followed or last told.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    /// Every process of the newest reading, largest compressed first; empty
    /// where there is none (another OS, reading switched off).
    pub(crate) holders: Arc<Vec<Holder>>,
    /// The programs holding the most compressed memory, every process of a
    /// name together, most first.
    pub(crate) largest: Arc<Vec<(String, u64)>>,
    pub(crate) spike: Option<Report>,
    /// When the newest sample followed was taken, in milliseconds since the
    /// Unix epoch.
    pub(crate) at_ms: Option<u64>,
}

impl View {
    /// The compressed memory of process `pid` at the newest reading.
    pub(crate) fn of(&self, pid: u32) -> Option<u64> {
        self.holders
            .iter()
            .find(|holder| holder.pid == pid)
            .map(|holder| holder.compressed)
    }

    /// The spike whose processes the paging panel still names: one that is
    /// moving, or stopped within the last [`RECENT_MS`].
    pub(crate) fn recent_spike(&self) -> Option<&Report> {
        let now = self.at_ms?;
        self.spike
            .as_ref()
            .filter(|spike| spike.open || now.saturating_sub(spike.ended_ms) <= RECENT_MS)
    }
}

/// The programs of `holders` holding the most compressed memory.
fn largest(holders: &[Holder]) -> Vec<(String, u64)> {
    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for holder in holders.iter().filter(|holder| holder.compressed > 0) {
        *by_name.entry(holder.name.as_str()).or_default() += holder.compressed;
    }
    let mut named: Vec<(String, u64)> = by_name
        .into_iter()
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .collect();
    named.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    named.truncate(LARGEST);
    named
}

/// Follows the compressor from sample to sample: takes the readings, opens
/// and closes spikes, and says what each moved.
#[derive(Clone, Debug)]
pub(crate) struct Tracker {
    /// Whether `top` is read (`compressed_processes` in the config). Spikes
    /// are followed and told either way, without names when it is not.
    pub(crate) enabled: bool,
    /// Whether there is a screen to name processes on. Names go on screen
    /// and in the Journal only, so output without one (`--once`, `stream`,
    /// `serve`, `doctor`) reads nothing.
    pub(crate) shown: bool,
    /// When the last reading was taken and how long it took; and, after one
    /// that was slow or failed, when the next may be tried.
    read_at: Option<Instant>,
    read_took: Duration,
    read_stamp: Option<CompressorStamp>,
    slow_reads: u32,
    slow_until: Option<Instant>,
    /// The newest reading, and the sample it belongs to; the newest taken
    /// while the compressor was quiet.
    latest: Option<Arc<Vec<Holder>>>,
    latest_sample: u64,
    calm: Option<Arc<Vec<Holder>>>,
    largest: Arc<Vec<(String, u64)>>,
    spike: Option<Spike>,
    /// Samples followed so far, and the last one's time.
    followed: u64,
    last_ms: Option<u64>,
    /// The spike on screen: the one being followed, else the last one told.
    told: Option<Report>,
    /// A spike that ended in the sample just followed, for the Journal.
    pub(crate) ended: Option<Report>,
    /// Whether the sample just followed is heavy compression: its spike has
    /// counted as heavy and pages are still being compressed.
    heavy_now: bool,
    /// Set in the sample a spike first counts as heavy: how many samples it
    /// has run for, so the lane can colour the ones already drawn.
    turned_heavy: Option<usize>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            enabled: true,
            shown: true,
            read_at: None,
            read_took: Duration::ZERO,
            read_stamp: None,
            slow_reads: 0,
            slow_until: None,
            latest: None,
            latest_sample: 0,
            calm: None,
            largest: Arc::default(),
            spike: None,
            followed: 0,
            last_ms: None,
            told: None,
            ended: None,
            heavy_now: false,
            turned_heavy: None,
        }
    }
}

impl Tracker {
    pub(crate) fn from_config(config: &Config) -> Self {
        Self {
            enabled: enabled(config),
            ..Self::default()
        }
    }

    /// Take the config's word on reading `top`; switched off, the readings
    /// held go too, so nothing stale is drawn.
    pub(crate) fn apply(&mut self, config: &Config) {
        self.enabled = enabled(config);
        if !self.enabled {
            self.latest = None;
            self.calm = None;
            self.largest = Arc::default();
            self.read_at = None;
            self.read_stamp = None;
            self.slow_reads = 0;
            self.slow_until = None;
        }
    }

    /// Forget what a run followed and told; the readings stay.
    pub(crate) fn reset(&mut self) {
        self.spike = None;
        self.told = None;
        self.ended = None;
        self.last_ms = None;
        self.heavy_now = false;
        self.turned_heavy = None;
    }

    /// Whether the sample just followed is heavy compression: at or above
    /// the warning rate for three seconds or more, or in a spike that has
    /// compressed a gibibyte, and still compressing.
    pub(crate) fn heavy_now(&self) -> bool {
        self.heavy_now
    }

    /// In the sample a spike first counts as heavy, how many samples it has
    /// run for (this one included): those before it were drawn as a blip.
    pub(crate) fn turned_heavy(&self) -> Option<usize> {
        self.turned_heavy
    }

    /// The spike being followed, once it counts as heavy compression: when
    /// it began (milliseconds since the Unix epoch) and the bytes it has
    /// compressed so far. Heavy compression is known three seconds in, and
    /// a story that begins with it began with the spike.
    pub(crate) fn heavy_spike(&self) -> Option<(u64, u64)> {
        self.spike
            .as_ref()
            .filter(|spike| spike.heavy)
            .map(|spike| (spike.started_ms, spike.compressed.round() as u64))
    }

    /// Take a reading if one is due at `now`: every few seconds while the
    /// compressor is quiet, about every second while it is `moving` or a
    /// spike is open, and never sooner than a multiple of what the last
    /// reading took. Call it once a sample, before [`Tracker::follow`].
    pub(crate) fn read_with_names(
        &mut self,
        host: &dyn Host,
        now: Instant,
        moving: bool,
        stamp: Option<CompressorStamp>,
        names: Option<&std::collections::HashMap<u32, String>>,
    ) {
        if !self.enabled || !self.shown {
            return;
        }
        if self.slow_until.is_some_and(|until| now < until) {
            return;
        }
        let busy = moving || self.spike.is_some();
        let spacing = if busy {
            SPIKE_SPACING.max(self.read_took.saturating_mul(SPIKE_COST_FACTOR))
        } else if stamp.is_some() && stamp == self.read_stamp {
            IDLE_CADENCE
        } else {
            CADENCE.max(self.read_took.saturating_mul(CALM_COST_FACTOR))
        };
        if self
            .read_at
            .is_some_and(|at| now.saturating_duration_since(at) < spacing)
        {
            return;
        }
        let started = Instant::now();
        let reading = read_with_names(host, names);
        let took = started.elapsed();
        self.read_at = Some(now);
        self.read_stamp = stamp.filter(|_| reading.is_some() && !busy);
        self.read_took = took;
        if reading.is_none() || took >= SLOW_READ {
            // Too dear, or failing: try again much later, and say so once.
            let wait = SLOW_WAIT
                .saturating_mul(1 << self.slow_reads.min(4))
                .min(SLOW_WAIT_MOST);
            if self.slow_reads == 0 {
                diagnostics_log(
                    "WARN",
                    "compressed_memory_read_slow",
                    format!(
                        "read={} took_ms={} retry_s={}",
                        reading.is_some(),
                        took.as_millis(),
                        wait.as_secs()
                    ),
                );
            }
            self.slow_reads += 1;
            self.slow_until = Some(now + wait);
        } else {
            self.slow_reads = 0;
            self.slow_until = None;
        }
        let Some(holders) = reading else {
            return;
        };
        let holders = Arc::new(holders);
        self.largest = Arc::new(largest(&holders));
        if !busy {
            self.calm = Some(holders.clone());
        }
        self.latest = Some(holders);
        self.latest_sample = self.followed + 1;
    }

    /// Follow one sample's compressor traffic, taken at `at_ms`: open a
    /// spike when it starts moving, add to it while it lasts, and close it
    /// once it has been quiet for a few seconds (or has run a minute).
    pub(crate) fn follow(
        &mut self,
        at_ms: u64,
        compress: u64,
        decompress: u64,
        thresholds: Thresholds,
    ) {
        self.followed += 1;
        self.ended = None;
        self.heavy_now = false;
        self.turned_heavy = None;
        let elapsed_ms = self
            .last_ms
            .and_then(|last| at_ms.checked_sub(last))
            .filter(|gap| *gap > 0)
            .unwrap_or(1_000)
            .min(LONGEST_MS);
        self.last_ms = Some(at_ms);
        let seconds = elapsed_ms as f64 / 1000.0;
        let trigger = trigger(thresholds);
        let moving = compress >= trigger || decompress >= trigger;
        if moving && self.spike.is_none() {
            self.spike = Some(Spike {
                // The interval this sample measured is where it began.
                started_ms: at_ms.saturating_sub(elapsed_ms),
                last_moving_ms: at_ms,
                last_moving: self.followed,
                compressed: 0.0,
                decompressed: 0.0,
                peak_compress: 0,
                peak_decompress: 0,
                over_warn_ms: 0,
                heavy: false,
                active: false,
                samples: 0,
                before: self.calm.clone(),
            });
        }
        let Some(spike) = self.spike.as_mut() else {
            return;
        };
        // Its quiet tail is part of it: the same memory, still moving.
        spike.compressed += compress as f64 * seconds;
        spike.decompressed += decompress as f64 * seconds;
        spike.samples += 1;
        if moving {
            spike.peak_compress = spike.peak_compress.max(compress);
            spike.peak_decompress = spike.peak_decompress.max(decompress);
            spike.last_moving_ms = at_ms;
            spike.last_moving = self.followed;
        }
        // Heavy compression: three seconds at the warning rate, or a
        // gibibyte compressed. A second of it is a blip.
        spike.over_warn_ms = if compress >= thresholds.compression_warn_rate {
            spike.over_warn_ms + elapsed_ms
        } else {
            0
        };
        if !spike.heavy
            && (spike.over_warn_ms + HEAVY_JITTER_MS >= HEAVY_AFTER_MS
                || spike.compressed >= HEAVY_BYTES as f64)
        {
            spike.heavy = true;
            spike.active = compress >= thresholds.compression_warn_exit;
            self.turned_heavy = Some(spike.samples);
        } else if spike.heavy {
            spike.active = compress
                >= if spike.active {
                    thresholds.compression_warn_exit
                } else {
                    thresholds.compression_warn_rate
                };
        }
        self.heavy_now = spike.heavy && spike.active;
        let over = at_ms.saturating_sub(spike.last_moving_ms) >= ENDS_AFTER_MS
            || at_ms.saturating_sub(spike.started_ms) >= LONGEST_MS;
        // A reading from before its last moving sample has not seen all of
        // it: comparing with one would name too little, or no one.
        let after = self
            .latest
            .as_deref()
            .filter(|_| self.latest_sample >= spike.last_moving);
        let mut report = spike.report(
            after.map(Vec::as_slice),
            thresholds.compression_warn_rate,
            !over,
        );
        // With no reading new enough this sample, what the last one said of
        // this spike stands: a name does not come and go between readings.
        if let Some(report) = report
            .as_mut()
            .filter(|report| report.attribution == Attribution::Unread)
        {
            if let Some(earlier) = self.told.as_ref().filter(|earlier| {
                earlier.open
                    && earlier.started_ms == report.started_ms
                    && earlier.kind == report.kind
            }) {
                report.attribution = earlier.attribution.clone();
            }
        }
        if !over {
            if report.is_some() {
                self.told = report;
            }
            return;
        }
        if let Some(report) = &report {
            let (named, attributed) = match &report.attribution {
                Attribution::Named { movers, grower } => {
                    (movers.len() + usize::from(grower.is_some()), moved(movers))
                }
                _ => (0, 0),
            };
            // Counts and bytes only: the log carries no process names.
            diagnostics_log(
                "INFO",
                "compressor_spike",
                format!(
                    "kind={} bytes={} peak={} seconds={:.0} read={} named={} attributed_bytes={}",
                    match report.kind {
                        Kind::Compression => "compression",
                        Kind::Decompression => "decompression",
                    },
                    report.bytes,
                    report.peak,
                    report.seconds(),
                    report.attribution != Attribution::Unread,
                    named,
                    attributed
                ),
            );
        }
        // What the machine looks like after it is what the next is told
        // against.
        if after.is_some() {
            self.calm = self.latest.clone();
        }
        self.spike = None;
        if report.is_some() {
            self.told = report.clone();
            self.ended = report;
        }
    }

    pub(crate) fn view(&self) -> View {
        View {
            holders: self.latest.clone().unwrap_or_default(),
            largest: self.largest.clone(),
            spike: self.told.clone(),
            at_ms: self.last_ms,
        }
    }
}

#[cfg(test)]
#[path = "tests/compressed_memory.rs"]
mod tests;
