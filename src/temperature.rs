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
        Self::from_name(config.temperature_unit.as_deref())
    }

    pub(crate) fn from_name(name: Option<&str>) -> Self {
        match name {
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

    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }
    pub(crate) fn threshold_text(self, c: f64) -> String {
        let value = match self {
            Self::Celsius => c,
            Self::Fahrenheit => c * 1.8 + 32.0,
        };
        format!("{value:.1}").trim_end_matches(".0").to_owned()
    }
    pub(crate) fn threshold(self, c: f64) -> String {
        format!("{}{}", self.threshold_text(c), self.suffix())
    }
}

impl crate::config::Thresholds {
    /// These grades describe readings. The OS reports throttling separately.
    pub(crate) fn cpu_grade(self, c: u64) -> (usize, crate::domain::Tone) {
        use crate::domain::Tone;
        if c as f64 >= self.cpu_temp_hot_c {
            (5, Tone::Red)
        } else if c as f64 >= self.cpu_temp_warm_c {
            (4, Tone::Yellow)
        } else if c >= 60 {
            (3, Tone::Green)
        } else if c >= 45 {
            (2, Tone::Blue)
        } else {
            (1, Tone::Blue)
        }
    }
    pub(crate) fn gpu_temp_tone(self, c: u64) -> crate::domain::Tone {
        crate::config::load_tone(
            c,
            self.gpu_temp_warm_c.ceil() as u64,
            self.gpu_temp_hot_c.ceil() as u64,
        )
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
