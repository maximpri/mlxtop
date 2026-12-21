// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn a_step_on_a_thread_that_does_not_sample_costs_nothing() {
    let _step = step(|| panic!("the text is built only where it can be shown"));
}

#[test]
fn a_step_is_shown_once_it_runs_long_and_the_one_it_interrupted_after_it() {
    let progress = Progress::default();
    progress.install();
    let now = Instant::now();
    assert!(progress.current(now).is_none());
    {
        let _outer = step(|| "asking Ollama".into());
        assert!(
            progress.current(Instant::now()).is_none(),
            "not before 300 ms"
        );
        let later = || Instant::now() + SHOWN_AFTER;
        assert_eq!(progress.current(later()).unwrap().0, "asking Ollama");
        {
            let _inner = step(|| "trying port 8080, 1 of 2".into());
            assert_eq!(
                progress.current(later()).unwrap().0,
                "trying port 8080, 1 of 2"
            );
        }
        assert_eq!(progress.current(later()).unwrap().0, "asking Ollama");
    }
    assert!(progress
        .current(Instant::now() + SHOWN_AFTER * 10)
        .is_none());
}

/// Each port tried while finding the runtime's is named as it is tried,
/// with how many there are.
#[test]
fn each_port_tried_is_named_while_it_is_tried() {
    let progress = Progress::default();
    progress.install();
    let mut seen = Vec::new();
    let found = crate::providers::first_answering_port_with(
        &[8000, 8080, 9931],
        crate::http_client::PollContext::default(),
        |port, _| {
            let later = Instant::now() + SHOWN_AFTER;
            seen.push(progress.current(later).map(|(text, _)| text));
            if port == 8080 {
                Ok(String::new())
            } else {
                Err(crate::runtime_diagnostics::ProbeIssue::Transport)
            }
        },
    );
    assert_eq!(found, Some(8080));
    assert_eq!(
        seen,
        [
            Some("trying port 8000, 1 of 3".to_owned()),
            Some("trying port 8080, 2 of 3".to_owned()),
        ]
    );
    assert!(progress.current(Instant::now() + SHOWN_AFTER).is_none());
}
