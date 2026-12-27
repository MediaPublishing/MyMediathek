//! Isolated screenshot harness used only when `--screenshot <file.png>` is passed.
//! Keeps all `MYMEDIATHEK_SHOT_*` test overrides out of normal production runs.

use crate::catalog::Appearance;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct ShotConfig {
    pub path: PathBuf,
    pub light: bool,
    pub playable: bool,
    pub series: bool,
    pub query: Option<String>,
    pub list: bool,
    pub report: bool,
    pub undo: bool,
    pub settings: bool,
    pub tab: Option<String>,
    pub library: bool,
    pub filters: bool,
    pub details: bool,
    pub scroll: bool,
    pub tv_guide: bool,
    pub zap: bool,
    pub international: bool,
    pub youtube: bool,
    pub channels: bool,
    pub saved: bool,
    pub hover_url: Option<String>,
}

impl ShotConfig {
    pub fn from_env(path: PathBuf) -> Self {
        Self {
            path,
            light: std::env::var_os("MYMEDIATHEK_SHOT_LIGHT").is_some(),
            playable: std::env::var_os("MYMEDIATHEK_SHOT_PLAYABLE").is_some(),
            series: std::env::var_os("MYMEDIATHEK_SHOT_SERIES").is_some(),
            query: std::env::var("MYMEDIATHEK_SHOT_QUERY").ok(),
            list: std::env::var_os("MYMEDIATHEK_SHOT_LIST").is_some(),
            report: std::env::var_os("MYMEDIATHEK_SHOT_REPORT").is_some(),
            undo: std::env::var_os("MYMEDIATHEK_SHOT_UNDO").is_some(),
            settings: std::env::var_os("MYMEDIATHEK_SHOT_SETTINGS").is_some(),
            tab: std::env::var("MYMEDIATHEK_SHOT_TAB").ok(),
            library: std::env::var_os("MYMEDIATHEK_SHOT_LIBRARY").is_some(),
            filters: std::env::var_os("MYMEDIATHEK_SHOT_FILTERS").is_some(),
            details: std::env::var_os("MYMEDIATHEK_SHOT_DETAILS").is_some(),
            scroll: std::env::var_os("MYMEDIATHEK_SHOT_SCROLL").is_some(),
            tv_guide: std::env::var_os("MYMEDIATHEK_SHOT_TV_GUIDE").is_some(),
            zap: std::env::var_os("MYMEDIATHEK_SHOT_ZAP").is_some(),
            international: std::env::var_os("MYMEDIATHEK_SHOT_INTERNATIONAL").is_some(),
            youtube: std::env::var_os("MYMEDIATHEK_SHOT_YOUTUBE").is_some(),
            channels: std::env::var_os("MYMEDIATHEK_SHOT_CHANNELS").is_some(),
            saved: std::env::var_os("MYMEDIATHEK_SHOT_SAVED").is_some(),
            hover_url: std::env::var("MYMEDIATHEK_SHOT_HOVER").ok(),
        }
    }

    pub fn appearance(&self) -> Appearance {
        if self.light {
            Appearance::Light
        } else {
            Appearance::Dark
        }
    }

    pub fn window_size() -> [f32; 2] {
        std::env::var("MYMEDIATHEK_SHOT_SIZE")
            .ok()
            .and_then(|text| {
                let (w, h) = text.split_once('x')?;
                Some([w.parse().ok()?, h.parse().ok()?])
            })
            .unwrap_or([1230., 790.])
    }

    pub fn apply_demo_overrides(&self, films: &mut Arc<Vec<crate::catalog::Film>>) {
        if !self.playable {
            return;
        }
        let mut cloned = (**films).clone();
        for (i, film) in cloned.iter_mut().enumerate() {
            film.url = format!("https://example.invalid/{i}.mp4");
            film.hd = format!("https://example.invalid/{i}_hd.mp4");
            film.website = "https://example.invalid/".into();
            if self.series {
                film.topic = Arc::from("Natur & Umwelt");
                film.channel = Arc::from("ARTE");
            }
            film.prepare();
        }
        *films = Arc::new(cloned);
    }
}
