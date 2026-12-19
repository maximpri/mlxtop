// SPDX-License-Identifier: MIT
//! Single canonical descriptor table for all 17 supported inference engines.
//!
//! Eliminates duplicated stringly-typed provider lists, aliases, default ports,
//! and proxy-eligibility tables across `providers`, `runtime_diagnostics`,
//! `proxy`, and `advisor`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ProviderId {
    Omlx,
    Splash,
    LlamaCpp,
    Ollama,
    LmStudio,
    Vllm,
    Sglang,
    MlxLm,
    MlxServe,
    KoboldCpp,
    LocalAi,
    Jan,
    Gpt4All,
    TensorFold,
    Strata,
    Basalt,
    Magnitude,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ProviderDescriptor {
    pub(crate) id: ProviderId,
    pub(crate) canonical: &'static str,
    pub(crate) choice: &'static str,
    pub(crate) aliases: &'static [&'static str],
    /// Candidate default ports, most likely first (always non-empty).
    pub(crate) default_ports: &'static [u16],
    /// Whether this engine publishes no live in-flight readings and supports
    /// `mlxtop proxy`.
    pub(crate) proxy_eligible: bool,
}

pub(crate) const PROVIDERS: [ProviderDescriptor; 17] = [
    ProviderDescriptor {
        id: ProviderId::Omlx,
        canonical: "oMLX",
        choice: "omlx",
        aliases: &["omlx"],
        default_ports: &[8000],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Splash,
        canonical: "Splash",
        choice: "splash",
        aliases: &["splash"],
        default_ports: &[8000],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::LlamaCpp,
        canonical: "llama.cpp",
        choice: "llama.cpp",
        aliases: &["llama.cpp", "llama-server"],
        default_ports: &[9931, 8080],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Ollama,
        canonical: "Ollama",
        choice: "ollama",
        aliases: &["ollama"],
        default_ports: &[11434],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::LmStudio,
        canonical: "LM Studio",
        choice: "lmstudio",
        aliases: &["lm studio", "lmstudio", "llmster"],
        default_ports: &[1234],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::Vllm,
        canonical: "vLLM",
        choice: "vllm",
        aliases: &["vllm"],
        default_ports: &[8000],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Sglang,
        canonical: "SGLang",
        choice: "sglang",
        aliases: &["sglang"],
        default_ports: &[30000],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::MlxLm,
        canonical: "mlx-lm",
        choice: "mlx-lm",
        aliases: &["mlx-lm", "mlx_lm.server", "mlx_lm"],
        default_ports: &[8080],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::MlxServe,
        canonical: "mlx-serve",
        choice: "mlx-serve",
        aliases: &["mlx-serve", "mlx_serve", "mlxserve", "sushi"],
        default_ports: &[11234, 12345],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::KoboldCpp,
        canonical: "KoboldCpp",
        choice: "koboldcpp",
        aliases: &["koboldcpp"],
        default_ports: &[5001],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::LocalAi,
        canonical: "LocalAI",
        choice: "localai",
        aliases: &["localai"],
        default_ports: &[8080],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::Jan,
        canonical: "Jan",
        choice: "jan",
        aliases: &["jan"],
        default_ports: &[1337, 6767],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::Gpt4All,
        canonical: "GPT4All",
        choice: "gpt4all",
        aliases: &["gpt4all"],
        default_ports: &[4891],
        proxy_eligible: true,
    },
    ProviderDescriptor {
        id: ProviderId::TensorFold,
        canonical: "TensorFold",
        choice: "tensorfold",
        aliases: &["tensorfold"],
        default_ports: &[8080],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Strata,
        canonical: "Strata",
        choice: "strata",
        aliases: &["strata"],
        default_ports: &[8080, 8095],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Basalt,
        canonical: "Basalt",
        choice: "basalt",
        aliases: &["basalt"],
        default_ports: &[8080],
        proxy_eligible: false,
    },
    ProviderDescriptor {
        id: ProviderId::Magnitude,
        canonical: "Magnitude",
        choice: "magnitude",
        aliases: &["magnitude"],
        default_ports: &[10100],
        proxy_eligible: true,
    },
];

pub(crate) fn find_by_name(name: &str) -> Option<&'static ProviderDescriptor> {
    let lower = name.to_ascii_lowercase();
    PROVIDERS.iter().find(|entry| {
        entry.canonical.eq_ignore_ascii_case(name)
            || entry.choice.eq_ignore_ascii_case(name)
            || entry.aliases.iter().any(|alias| *alias == lower)
    })
}

pub(crate) fn find_by_id(id: ProviderId) -> &'static ProviderDescriptor {
    PROVIDERS
        .iter()
        .find(|entry| entry.id == id)
        .expect("every ProviderId has a descriptor")
}

pub(crate) fn canonical_name(name: &str) -> Option<&'static str> {
    find_by_name(name).map(|entry| entry.canonical)
}

pub(crate) fn default_ports(provider: Option<&str>) -> &'static [u16] {
    let Some(entry) = provider.and_then(find_by_name) else {
        return &[];
    };
    if entry.default_ports.len() > 1 {
        entry.default_ports
    } else {
        &[]
    }
}

pub(crate) fn default_port(provider: Option<&str>) -> u16 {
    provider
        .and_then(find_by_name)
        .and_then(|entry| entry.default_ports.first().copied())
        .unwrap_or(8080)
}

#[cfg(test)]
#[path = "tests/provider_registry.rs"]
mod tests;
