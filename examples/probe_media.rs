//! Temporary probe: the real collector on this machine (no titles printed).
fn main() {
    let mut c = statusbar::collectors::media::MediaCollector::default();
    for _ in 0..2 {
        let t = std::time::Instant::now();
        let np = c.poll(chrono::Utc::now());
        println!(
            "{:?} in {:?}",
            np.map(|n| (
                n.app,
                n.state,
                n.title.len(),
                n.position_sec,
                n.duration_sec,
                n.cover.map(|c| c.dimensions())
            )),
            t.elapsed()
        );
    }
    let h = std::thread::spawn(|| {
        let mut c = statusbar::collectors::media::MediaCollector::default();
        c.poll(chrono::Utc::now()).map(|n| n.app)
    });
    println!("from thread: {:?}", h.join().unwrap());
}
