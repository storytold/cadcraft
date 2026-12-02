#![cfg(windows)]

#[test]
fn the_plot_dialog_lists_the_real_queues_papers_and_default() {
    let queue = std::env::var("CADCRAFT_TEST_QUEUE").expect("selected Windows test queue");
    let config = cadcraft_io::winprint::printers().into_iter().find(|item| item.name == queue).expect("queue in CadCraft plotter list");
    assert!(config.paper(&config.default_paper).is_some());
    for (width, height) in [(210.0, 297.0), (215.9, 279.4)] {
        let form = config
            .papers
            .iter()
            .find(|paper| (paper.width - width).abs() < 0.6 && (paper.height - height).abs() < 0.6)
            .expect("driver-advertised A4 and US Letter");
        assert!(form.margins.iter().all(|margin| margin.is_finite() && *margin >= 0.0));
        println!("{}: {} x {} mm, margins {:?}", form.name, form.width, form.height, form.margins);
    }
    println!("{}: {} media, default {}", config.name, config.papers.len(), config.default_paper);
}
