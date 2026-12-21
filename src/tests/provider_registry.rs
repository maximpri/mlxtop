// SPDX-License-Identifier: MIT
use super::{
    canonical_name, default_port, default_ports, find_by_name, ProviderId, PROVIDERS,
    PROVIDER_CHOICES, PROXY_ENGINES,
};
use std::collections::HashSet;

#[test]
fn registry_has_unique_names_choices_and_nonempty_ports() {
    let mut names = HashSet::new();
    let mut choices = HashSet::new();
    assert_eq!(ProviderId::ALL.len(), PROVIDERS.len());
    for (idx, (id, entry)) in ProviderId::ALL.iter().zip(&PROVIDERS).enumerate() {
        assert_eq!(*id as usize, idx);
        assert_eq!(entry.id, *id);
        assert_eq!(id.canonical(), entry.canonical);
        assert!(names.insert(entry.canonical));
        assert!(choices.insert(entry.choice));
        assert!(!entry.default_ports.is_empty());
        assert_eq!(canonical_name(entry.choice), Some(entry.canonical));
        for alias in entry.aliases {
            assert_eq!(canonical_name(alias), Some(entry.canonical), "{alias}");
        }
    }
    let derived_choices: Vec<&str> = std::iter::once("auto")
        .chain(PROVIDERS.iter().map(|entry| entry.choice))
        .collect();
    assert_eq!(PROVIDER_CHOICES.as_slice(), derived_choices.as_slice());
    let derived_proxy: Vec<&str> = PROVIDERS
        .iter()
        .filter(|entry| entry.proxy_eligible)
        .map(|entry| entry.canonical)
        .collect();
    assert_eq!(PROXY_ENGINES.as_slice(), derived_proxy.as_slice());
    assert_eq!(find_by_name("llama-server").unwrap().canonical, "llama.cpp");
    assert_eq!(find_by_name("llmster").unwrap().canonical, "LM Studio");
    assert_eq!(default_ports(Some("llama.cpp")), &[9931, 8080]);
    assert_eq!(default_ports(Some("Jan")), &[1337, 6767]);
    assert_eq!(default_ports(Some("Strata")), &[8080, 8095]);
    assert_eq!(default_ports(Some("mlx-serve")), &[11234, 12345]);
    assert_eq!(default_port(Some("Ollama")), 11434);
    assert_eq!(default_port(Some("SGLang")), 30000);
    assert_eq!(default_port(Some("Magnitude")), 10100);
    assert_eq!(default_port(None), 8080);
}
