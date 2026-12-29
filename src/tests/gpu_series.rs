// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn history_follows_uuid_through_reorder_removal_and_replacement() {
    let mut cards = gpu::parse("0, GPU-A, A, 91, 50, 100, 70\n1, GPU-B, B, 12, 20, 100, 40\n");
    let mut h = History::default();
    h.observe(&cards, 3);
    cards.swap(0, 1);
    cards[0].utilization = Some(0);
    cards[0].temperature = None;
    h.observe(&cards, 3);
    h.observe(&cards[1..], 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 3),
        [Some(12), Some(0), None]
    );
    assert_eq!(
        h.values(&cards[0], Metric::Temperature, 3),
        [Some(40), None, None]
    );
    assert_eq!(h.values(&cards[1], Metric::Memory, 3), [Some(50); 3]);
    cards[0].uuid = "GPU-new".into();
    h.observe(&cards, 3);
    assert_eq!(
        h.values(&cards[0], Metric::Load, 4),
        [None, None, None, Some(0)]
    );
    assert_eq!(
        h.values(&cards[1], Metric::Load, 4),
        [None, Some(91), Some(91), Some(91)]
    );
}

#[test]
fn device_detail_links_the_selected_card_to_its_own_compute_processes() {
    use crate::tests::{render_app, test_app};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = test_app(0);
    let mut cards =
        gpu::parse("0, GPU-A, RTX A6000, 0, 26276, 49140, 27\n1, GPU-B, B, 90, 20, 100, 60\n");
    gpu::apply_limits(
        &mut cards,
        "GPU-A, 16, 300, 210, 1800, 0, 1, 4, 16, 16, 405, 30\n",
        std::time::Instant::now(),
    );
    gpu::apply_processes(
        &mut cards,
        "GPU-A, 88, 50\nGPU-A, 1868716, 26276\nGPU-B, 42322, 13",
    );
    app.collector.gpu_series.observe(&cards, 100);
    app.collector.current.gpus = cards;
    let key =
        |app: &mut App, c| app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    key(&mut app, 'g');
    for (w, h) in [(80, 24), (144, 42)] {
        let page = render_app(&app, w, h);
        for item in [
            "GPU load",
            "VRAM",
            "RTX A6000",
            "405 MHz",
            "fan target 30%",
            "Gen1 x16",
            "1868716",
            "25.7 GiB",
        ] {
            assert!(page.contains(item), "{item}\n{page}");
        }
        assert!(!page.contains("42322"));
    }
    key(&mut app, ']');
    let page = render_app(&app, 108, 32);
    assert!(
        page.contains("42322") && !page.contains("1868716"),
        "{page}"
    );
    key(&mut app, 'п');
    assert!(!app.charts.expanded);
    app.collector.current.gpus.truncate(1);
    app.gpu_selected = 0;
    key(&mut app, 'g');
    let page = render_app(&app, 100, 28);
    assert!(
        page.contains("GPU load") && page.contains("VRAM") && page.contains("fan target"),
        "{page}"
    );
}
