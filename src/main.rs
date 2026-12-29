// SPDX-License-Identifier: MIT
// No unsafe code, except `ioreport::native`'s IOKit calls, which allow it
// by name: `deny` (not `forbid`) so that one module can.
#![deny(unsafe_code)]

mod advisor;
mod agent_turn;
mod analysis;
mod anomaly;
mod app;
mod baseline_store;
mod cache_impact;
mod chart_navigation;
mod chart_panels;
mod chart_render;
mod chart_scale;
mod chip_facts;
mod cli;
mod collector;
mod compare;
mod completion_log;
mod compressed_memory;
mod config;
mod context_left;
mod conversations;
mod decode_tracker;
mod diagnosis;
mod diagnostics_view;
mod digest;
mod domain;
mod drop_marks;
mod efficiency;
mod export;
mod exporter;
mod footprint_chart;
mod formatting;
mod gguf_facts;
mod gpu;
mod gpu_amd;
mod gpu_dashboard;
mod gpu_findings;
mod gpu_plot;
mod gpu_series;
mod gpu_temperature;
mod gpu_workload;
mod history;
mod host;
mod http_client;
mod inference;
mod inference_view;
mod inspect;
mod ioreport;
mod journal_turns;
mod json;
mod key_layout;
mod lane_chart;
mod limits;
mod listening;
mod logging;
mod memory_composition;
mod memory_episode;
mod memory_headroom;
mod model_dashboard;
mod model_facts;
mod model_variant;
mod omlx;
mod operator_charts;
mod operator_history;
mod overview_layout;
mod panels;
mod parsing;
mod phase_bar;
mod platform;
mod process_memory;
mod processes;
mod progress;
mod prometheus;
mod provider_registry;
mod providers;
mod proxy;
mod proxy_observe;
mod recording;
mod report;
mod request_dashboard;
mod request_findings;
mod request_history;
mod run;
mod runtime_diagnostics;
mod sampler;
mod settings;
mod simulation;
mod simulation_mac;
mod splash_log;
mod stats;
mod swap_usage;
mod temperature;
mod terminal;
mod terminal_background;
mod terminal_caps;
mod theme;
mod ui;
mod update;
mod view_advisor;
mod view_chrome;
mod view_journal;
mod view_processes;
mod view_serving;
mod workload;

fn main() {
    cli::entry();
}

#[cfg(test)]
#[path = "tests/app.rs"]
mod app_tests;
#[cfg(test)]
#[path = "tests/collector.rs"]
mod collector_tests;
#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;
#[cfg(test)]
#[path = "tests/main.rs"]
mod tests;
