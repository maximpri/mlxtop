// SPDX-License-Identifier: MIT
use super::{canonical_name, default_port, default_ports, find_by_name, PROVIDERS};
use std::collections::HashSet;

#[test]
fn registry_has_unique_names_choices_and_nonempty_ports() {
    let mut names = HashSet::new();
    let mut choices = HashSet::new();
    for entry in &PROVIDERS {
        assert!(names.insert(entry.canonical));
        assert!(choices.insert(entry.choice));
        assert!(!entry.default_ports.is_empty());
        assert_eq!(canonical_name(entry.choice), Some(entry.canonical));
        for alias in entry.aliases {
            assert_eq!(canonical_name(alias), Some(entry.canonical), "{alias}");
        }
    }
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
