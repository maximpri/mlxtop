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

impl Sample {
    // Linux and Windows also store this aggregate in older recordings.
    fn measured(&self) -> Option<u64> {
        self.thermal.strip_suffix("°C measured")?.parse().ok()
    }

    pub(crate) fn hottest_celsius(&self) -> Option<u64> {
        self.measured().max(self.cpu_celsius).max(self.gpu_celsius)
    }

    pub(crate) fn temperatures(&self) -> Option<(String, u64)> {
        let gpu = self
            .gpu_celsius
            .max(self.gpus.iter().filter_map(|g| g.temperature).max());
        let hottest = self.hottest_celsius().max(gpu)?;
        let mut parts = Vec::new();
        let mut add =
            |name: &str, c| parts.push(format!("{name} {}", self.temperature_unit.format(c)));
        if let Some(c) = self.cpu_celsius {
            add("CPU", c);
        } else if let Some(c) = self.measured().filter(|c| Some(*c) > gpu) {
            add("Host", c);
        }
        if let Some(c) = gpu {
            add("GPU", c);
        }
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
