// SPDX-License-Identifier: MIT
//! Convert only at display time. Measurements and thresholds stay in Celsius.
use crate::{config::Config, domain::Sample};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Unit {
    #[default]
    Celsius,
    Fahrenheit,
}

impl Unit {
    pub(crate) fn from_config(config: &Config) -> Self {
        match config.temperature_unit.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("fahrenheit") => Self::Fahrenheit,
            _ => Self::Celsius,
        }
    }

    pub(crate) fn format(self, c: u64) -> String {
        match self {
            Self::Celsius => format!("{c}°C"),
            Self::Fahrenheit => format!("{}°F", (u128::from(c) * 9 + 2) / 5 + 32),
        }
    }
}

pub(crate) const WARM_C: u64 = 75;
pub(crate) const HOT_C: u64 = 85;

/// Shared display bands for sensor meters and history. Never used to infer throttling.
pub(crate) fn grade(c: u64) -> (usize, crate::domain::Tone) {
    use crate::domain::Tone;
    match c {
        0..=44 => (1, Tone::Blue),
        45..=59 => (2, Tone::Blue),
        HOT_C.. => (5, Tone::Red),
        WARM_C.. => (4, Tone::Yellow),
        _ => (3, Tone::Green),
    }
}

impl Sample {
    pub(crate) fn hottest_gpu_celsius(&self) -> Option<u64> {
        self.gpu_celsius
            .max(self.gpus.iter().filter_map(|g| g.temperature).max())
    }
    // Linux and Windows also store this aggregate in older recordings.
    pub(crate) fn measured(&self) -> Option<u64> {
        self.thermal.strip_suffix("°C measured")?.parse().ok()
    }

    pub(crate) fn hottest_celsius(&self) -> Option<u64> {
        self.measured().max(self.cpu_celsius).max(self.gpu_celsius)
    }

    pub(crate) fn host_sensor(&self) -> Option<(&'static str, u64)> {
        self.cpu_celsius.map(|c| ("CPU", c)).or_else(|| {
            self.measured()
                .filter(|c| Some(*c) > self.hottest_gpu_celsius())
                .map(|c| ("Host", c))
        })
    }

    fn sensors(&self) -> impl Iterator<Item = (&'static str, u64)> {
        [
            self.host_sensor(),
            self.hottest_gpu_celsius().map(|c| ("GPU", c)),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn temperatures(&self) -> Option<(String, u64)> {
        let hottest = self.sensors().map(|(_, c)| c).max()?;
        let parts: Vec<_> = self
            .sensors()
            .map(|(name, c)| format!("{name} {}", self.temperature_unit.format(c)))
            .collect();
        Some((parts.join(" · "), hottest))
    }

    pub(crate) fn thermal_display(&self) -> String {
        if let Some(c) = self.measured() {
            return format!("{} measured", self.temperature_unit.format(c));
        }
        match self.temperatures() {
            Some((text, _)) => format!("{} · {text}", self.thermal),
            None => self.thermal.clone(),
        }
    }
}
