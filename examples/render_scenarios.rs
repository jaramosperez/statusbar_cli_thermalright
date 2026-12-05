//! Render a set of scenarios to PNG at a frozen instant, for visual comparison with Python.
//!
//! Usage: cargo run --example render_scenarios -- <scenarios.json> <out_dir>
//! scenarios.json: [{"name", "now", "anim_tick", "profile", "tools", "telemetry"}, ...]

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use statusbar::models::{
    AiAppStatus, DashboardProfile, NowPlaying, SystemTelemetry, ToolId, ToolStatus,
};
use statusbar::renderer::CanvasRenderer;

#[derive(Deserialize)]
struct Scenario {
    name: String,
    now: DateTime<Utc>,
    anim_tick: u64,
    profile: DashboardProfile,
    tools: BTreeMap<ToolId, ToolStatus>,
    telemetry: SystemTelemetry,
    #[serde(default)]
    ai_apps: Vec<AiAppStatus>,
    #[serde(default)]
    now_playing: Option<NowPlaying>,
    #[serde(default)]
    github: Option<statusbar::models::GithubActivity>,
    /// Image file used as the cover of `now_playing`.
    #[serde(default)]
    cover_file: Option<String>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(out_dir)) = (args.next(), args.next()) else {
        eprintln!("usage: render_scenarios <scenarios.json> <out_dir>");
        std::process::exit(2);
    };
    let scenarios: Vec<Scenario> =
        serde_json::from_str(&std::fs::read_to_string(&input).expect("read scenarios"))
            .expect("parse scenarios");
    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir).expect("create out dir");

    let renderer = CanvasRenderer::new();
    let started = std::time::Instant::now();
    for s in &scenarios {
        let mut media = s.now_playing.clone();
        if let (Some(m), Some(path)) = (media.as_mut(), &s.cover_file) {
            let bytes = std::fs::read(path).expect("read cover");
            m.cover = statusbar::collectors::media::decode_cover(&bytes).map(std::sync::Arc::new);
        }
        let img = renderer.render_with_apps(
            &s.tools,
            &s.telemetry,
            &s.ai_apps,
            media.as_ref(),
            s.github.as_ref(),
            &s.profile,
            s.anim_tick,
            s.now,
        );
        img.save(out_dir.join(format!("{}.png", s.name)))
            .expect("save png");
    }
    eprintln!(
        "rendered {} scenarios in {:.1} ms ({:.2} ms/frame)",
        scenarios.len(),
        started.elapsed().as_secs_f64() * 1000.0,
        started.elapsed().as_secs_f64() * 1000.0 / scenarios.len().max(1) as f64
    );
}
