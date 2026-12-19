// SPDX-License-Identifier: MIT
//! Single canonical descriptor table for all 17 supported inference engines.
//!
//! Eliminates duplicated stringly-typed provider lists, aliases, and default
//! ports across `providers` and `runtime_diagnostics`.

#[derive(Clone, Copy, Debug)]
pub(crate) struct ProviderDescriptor {
    pub(crate) canonical: &'static str,
    pub(crate) choice: &'static str,
    pub(crate) aliases: &'static [&'static str],
    /// Candidate default ports, most likely first (always non-empty).
    pub(crate) default_ports: &'static [u16],
}

pub(crate) const PROVIDERS: [ProviderDescriptor; 17] = [
    ProviderDescriptor {
        canonical: "oMLX",
        choice: "omlx",
        aliases: &["omlx"],
        default_ports: &[8000],
    },
    ProviderDescriptor {
        canonical: "Splash",
        choice: "splash",
        aliases: &["splash"],
        default_ports: &[8000],
    },
    ProviderDescriptor {
        canonical: "llama.cpp",
        choice: "llama.cpp",
        aliases: &["llama.cpp", "llama-server"],
        default_ports: &[9931, 8080],
    },
    ProviderDescriptor {
        canonical: "Ollama",
        choice: "ollama",
        aliases: &["ollama"],
        default_ports: &[11434],
    },
    ProviderDescriptor {
        canonical: "LM Studio",
        choice: "lmstudio",
        aliases: &["lm studio", "lmstudio", "llmster"],
        default_ports: &[1234],
    },
    ProviderDescriptor {
        canonical: "vLLM",
        choice: "vllm",
        aliases: &["vllm"],
        default_ports: &[8000],
    },
    ProviderDescriptor {
        canonical: "SGLang",
        choice: "sglang",
        aliases: &["sglang"],
        default_ports: &[30000],
    },
    ProviderDescriptor {
        canonical: "mlx-lm",
        choice: "mlx-lm",
        aliases: &["mlx-lm", "mlx_lm.server", "mlx_lm"],
        default_ports: &[8080],
    },
    ProviderDescriptor {
        canonical: "mlx-serve",
        choice: "mlx-serve",
        aliases: &["mlx-serve", "mlx_serve", "mlxserve", "sushi"],
        default_ports: &[11234, 12345],
    },
    ProviderDescriptor {
        canonical: "KoboldCpp",
        choice: "koboldcpp",
        aliases: &["koboldcpp"],
        default_ports: &[5001],
    },
    ProviderDescriptor {
        canonical: "LocalAI",
        choice: "localai",
        aliases: &["localai"],
        default_ports: &[8080],
    },
    ProviderDescriptor {
        canonical: "Jan",
        choice: "jan",
        aliases: &["jan"],
        default_ports: &[1337, 6767],
    },
    ProviderDescriptor {
        canonical: "GPT4All",
        choice: "gpt4all",
        aliases: &["gpt4all"],
        default_ports: &[4891],
    },
    ProviderDescriptor {
        canonical: "TensorFold",
        choice: "tensorfold",
        aliases: &["tensorfold"],
        default_ports: &[8080],
    },
    ProviderDescriptor {
        canonical: "Strata",
        choice: "strata",
        aliases: &["strata"],
        default_ports: &[8080, 8095],
    },
    ProviderDescriptor {
        canonical: "Basalt",
        choice: "basalt",
        aliases: &["basalt"],
        default_ports: &[8080],
    },
    ProviderDescriptor {
        canonical: "Magnitude",
        choice: "magnitude",
        aliases: &["magnitude"],
        default_ports: &[10100],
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
