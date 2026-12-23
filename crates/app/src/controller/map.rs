//! The delivery map: OpenStreetMap tiles under a fixed pin. The map is moved
//! so the pin stands on the customer's house; "This place" keeps that point
//! for the order, and the courier finds it from the coordinates on the order
//! and the receipt. It opens on the restaurant in Marhamat (Andijan region),
//! or on the point picked before. Tiles are kept on disk, so streets seen
//! once show again without the internet.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, VecModel};

use super::App;
use crate::i18n::tr;
use crate::{AppWindow, Details, MapTile, MapView};

/// The restaurant: Marhamat, Andijan region. Sultan Tandir is in Istanbul
/// (its own point is not known yet): the old city, a view of the whole town.
pub const HOME: (f64, f64) = match crate::brand::KIT {
    crate::brand::Kit::Sultan => (41.0082, 28.9784),
    crate::brand::Kit::Shehir | crate::brand::Kit::SmartFood => (40.4986, 72.3330),
};
const HOME_ZOOM: i32 = match crate::brand::KIT {
    crate::brand::Kit::Sultan => 12,
    crate::brand::Kit::Shehir | crate::brand::Kit::SmartFood => 15,
};
const PICKED_ZOOM: i32 = 17;
const MIN_ZOOM: i32 = 10;
const MAX_ZOOM: i32 = 19;
/// A tile is this many screen pixels; on a scaled screen it is drawn smaller
/// in points, so it stays sharp.
const TILE_PIXELS: f64 = 256.0;
/// Tiles kept in memory before the cache starts over.
const KEEP: usize = 600;
/// Downloads at once (the tile server's fair-use limit is low).
const FETCHERS: usize = 4;

type Key = (i32, i64, i64);

#[derive(Default)]
pub(super) struct MapState {
    center: (f64, f64),
    zoom: i32,
    viewport: (f64, f64),
    images: HashMap<Key, Image>,
    pending: HashSet<Key>,
    /// Tiles that could not be fetched since the map opened.
    failed: usize,
    fetch: Option<mpsc::Sender<Key>>,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let m = ui.global::<MapView>();
    on!(app, m, on_viewport, |app, w, h| app.map_viewport(w as f64, h as f64));
    on!(app, m, on_pan, |app, dx, dy| app.map_pan(dx as f64, dy as f64));
    on!(app, m, on_zoom_by, |app, d| app.map_zoom(d));
    on!(app, m, on_home, |app| app.map_center(HOME, HOME_ZOOM));
    on!(app, m, on_confirm, |app| app.map_confirm());
    on!(app, m, on_cancel, |app| app.ui().global::<MapView>().set_open(false));
    let d = ui.global::<Details>();
    on!(app, d, on_pick_location, |app| app.map_open());
}

/// A point in world pixels at `zoom` (Web Mercator), for tiles `tile` wide.
fn world(p: (f64, f64), zoom: i32, tile: f64) -> (f64, f64) {
    let n = tile * 2f64.powi(zoom);
    let lat = p.0.clamp(-85.0511, 85.0511).to_radians();
    let x = (p.1 + 180.0) / 360.0 * n;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// The point at world pixel (`x`, `y`).
fn point(x: f64, y: f64, zoom: i32, tile: f64) -> (f64, f64) {
    let n = tile * 2f64.powi(zoom);
    let lng = (x / n * 360.0 - 180.0 + 540.0).rem_euclid(360.0) - 180.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
    (lat, lng)
}

/// "40.49860, 72.33300", as the courier types it into a map app.
pub fn coords_text(p: (f64, f64)) -> String {
    format!("{:.5}, {:.5}", p.0, p.1)
}

/// The point as a link any phone opens in its map app.
pub fn map_link(p: (f64, f64)) -> String {
    format!("https://maps.google.com/?q={:.6},{:.6}", p.0, p.1)
}

fn tile_path(k: Key) -> PathBuf {
    crate::config::dir().join("map-tiles").join(k.0.to_string()).join(k.1.to_string()).join(format!("{}.png", k.2))
}

/// The download threads: each takes the next tile, keeps it on disk and
/// tells the window.
fn start_fetchers() -> mpsc::Sender<Key> {
    let (tx, rx) = mpsc::channel::<Key>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..FETCHERS {
        let rx = rx.clone();
        let _ = std::thread::Builder::new().name(format!("map-tiles-{i}")).spawn(move || {
            loop {
                let next = rx.lock().ok().and_then(|r| r.recv().ok());
                let Some(k) = next else { return };
                let path = tile_path(k);
                let ok = path.exists() || fetch(k, &path);
                let _ = slint::invoke_from_event_loop(move || super::with_app(|app| app.map_tile_ready(k, ok)));
            }
        });
    }
    tx
}

fn fetch(k: Key, path: &PathBuf) -> bool {
    let url = format!("https://tile.openstreetmap.org/{}/{}/{}.png", k.0, k.1, k.2);
    match alpha_pos_api::fetch_bytes(&url, Duration::from_secs(12)) {
        Ok(bytes) if bytes.starts_with(b"\x89PNG") => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("part");
            std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, path).is_ok()
        }
        Ok(_) => false,
        Err(e) => {
            log::info!("map tile {}/{}/{}: {e}", k.0, k.1, k.2);
            false
        }
    }
}

impl App {
    /// Tile size in points: a screen pixel each.
    fn map_tile(&self) -> f64 {
        TILE_PIXELS / (self.ui().window().scale_factor() as f64).max(0.5)
    }

    fn map_open(&self) {
        let start = self.s.borrow().ticket.location;
        {
            let mut m = self.map.borrow_mut();
            m.failed = 0;
            m.center = start.unwrap_or(HOME);
            m.zoom = if start.is_some() { PICKED_ZOOM } else { HOME_ZOOM };
        }
        let ui = self.ui();
        let v = ui.global::<MapView>();
        v.set_tile_size(self.map_tile() as f32);
        v.set_status("".into());
        v.set_open(true);
        self.map_layout();
    }

    fn map_viewport(&self, w: f64, h: f64) {
        self.map.borrow_mut().viewport = (w, h);
        if self.ui().global::<MapView>().get_open() {
            self.map_layout();
        }
    }

    fn map_center(&self, p: (f64, f64), zoom: i32) {
        {
            let mut m = self.map.borrow_mut();
            m.center = p;
            m.zoom = zoom;
        }
        self.map_layout();
    }

    /// The map was dragged by (`dx`, `dy`) points: the point under the pin moves the other way.
    fn map_pan(&self, dx: f64, dy: f64) {
        let tile = self.map_tile();
        {
            let mut m = self.map.borrow_mut();
            let (x, y) = world(m.center, m.zoom, tile);
            let n = tile * 2f64.powi(m.zoom);
            m.center = point(x - dx, (y - dy).clamp(0.0, n), m.zoom, tile);
        }
        self.map_layout();
    }

    fn map_zoom(&self, d: i32) {
        {
            let mut m = self.map.borrow_mut();
            m.zoom = (m.zoom + d).clamp(MIN_ZOOM, MAX_ZOOM);
        }
        self.map_layout();
    }

    /// Lays the tiles around the pin out and asks for the missing ones.
    fn map_layout(&self) {
        let tile = self.map_tile();
        let mut wanted = Vec::new();
        let tiles = {
            let mut m = self.map.borrow_mut();
            if m.fetch.is_none() {
                m.fetch = Some(start_fetchers());
            }
            let (w, h) = m.viewport;
            let (cx, cy) = world(m.center, m.zoom, tile);
            let (left, top) = (cx - w / 2.0, cy - h / 2.0);
            let count = 1i64 << m.zoom;
            // One tile more on every side, so a drag shows no gaps.
            let (tx0, tx1) = ((left / tile).floor() as i64 - 1, ((left + w) / tile).floor() as i64 + 1);
            let (ty0, ty1) = (((top / tile).floor() as i64 - 1).max(0), (((top + h) / tile).floor() as i64 + 1).min(count - 1));
            let mut out = Vec::new();
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    let k = (m.zoom, tx.rem_euclid(count), ty);
                    let (x, y) = (tx as f64 * tile - left, ty as f64 * tile - top);
                    if let Some(image) = m.images.get(&k) {
                        out.push(MapTile { image: image.clone(), x: x as f32, y: y as f32 });
                    } else if !m.pending.contains(&k) {
                        m.pending.insert(k);
                        wanted.push(k);
                    }
                }
            }
            out
        };
        if let Some(tx) = self.map.borrow().fetch.as_ref() {
            for k in wanted {
                let _ = tx.send(k);
            }
        }
        let center = self.map.borrow().center;
        let ui = self.ui();
        let v = ui.global::<MapView>();
        v.set_tiles(ModelRc::new(VecModel::from(tiles)));
        v.set_coords(coords_text(center).into());
    }

    pub(super) fn map_tile_ready(&self, k: Key, ok: bool) {
        {
            let mut m = self.map.borrow_mut();
            m.pending.remove(&k);
            if ok {
                if m.images.len() > KEEP {
                    m.images.clear();
                }
                if let Ok(image) = Image::load_from_path(&tile_path(k)) {
                    m.images.insert(k, image);
                }
            } else {
                m.failed += 1;
            }
        }
        let ui = self.ui();
        let v = ui.global::<MapView>();
        if !ok {
            v.set_status(tr("Xaritaning bir qismi yuklanmadi: internetni tekshiring", "Часть карты не загрузилась: проверьте интернет", "Part of the map did not load: check the internet"));
        }
        if v.get_open() && self.map.borrow().zoom == k.0 {
            self.map_layout();
        }
    }

    fn map_confirm(&self) {
        let center = self.map.borrow().center;
        self.s.borrow_mut().ticket.location = Some(center);
        let ui = self.ui();
        ui.global::<MapView>().set_open(false);
        let d = ui.global::<Details>();
        d.set_location(coords_text(center).into());
        // "The phone and the point are needed" is answered once both are there.
        if self.s.borrow().ticket.phone.is_some() || !d.get_phone().is_empty() {
            d.set_error("".into());
        }
        log::info!("delivery point picked: {}", coords_text(center));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_pixels_go_there_and_back() {
        for zoom in [10, 15, 19] {
            let (x, y) = world(HOME, zoom, 256.0);
            let p = point(x, y, zoom, 256.0);
            assert!((p.0 - HOME.0).abs() < 1e-9 && (p.1 - HOME.1).abs() < 1e-9, "{zoom}: {p:?}");
        }
    }

    #[test]
    fn marhamat_is_on_its_tile() {
        // The restaurant at zoom 15 sits on tile 22967 / 12345 (OpenStreetMap numbering).
        let (x, y) = world((40.4986, 72.3330), 15, 256.0);
        assert_eq!(((x / 256.0) as i64, (y / 256.0) as i64), (22967, 12345));
        // The map opens on the cafe's town: Istanbul's old city for Sultan Tandir.
        let (x, y) = world(HOME, 15, 256.0);
        let tile = ((x / 256.0) as i64, (y / 256.0) as i64);
        assert_eq!(tile, if crate::brand::KIT == crate::brand::Kit::Sultan { (19021, 12284) } else { (22967, 12345) });
    }

    #[test]
    fn courier_text_and_link() {
        assert_eq!(coords_text((40.49861, 72.333)), "40.49861, 72.33300");
        assert_eq!(map_link((40.4986, 72.333)), "https://maps.google.com/?q=40.498600,72.333000");
    }
}
