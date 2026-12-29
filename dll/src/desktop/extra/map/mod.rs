//! MVT tile decoding and projection helpers for `MapWidget` (`map-tiles` Cargo feature).
//!
//! Parses fetched PBF tile bytes via `td::parse_mvt_tile` into WGS-84 GeoJSON `Feature`s and
//! maps them to SVG paths using the active `MapCSS` stylesheet. Gated behind `map-tiles` so
//! default and mobile builds omit the `td` / `mvt-reader` / `proj4rs` dependency tree.

#[cfg(feature = "map-tiles")]
mod mvt;
#[cfg(feature = "map-tiles")]
pub use mvt::{parse_mvt_tile, TileCoord};

#[cfg(feature = "map-tiles")]
mod svg;
#[cfg(feature = "map-tiles")]
pub use svg::{features_to_svg, features_to_svg_in};

/// Decode the PBF bytes of a single MVT tile into GeoJSON `Feature`s via `td::parse_mvt_tile`.
///
/// Feature order is unspecified (`mvt-reader` walks layers in discovery order). Returns an error
/// if `map-tiles` is disabled or parsing fails; `dbg` enables debug tracing.
#[cfg(feature = "map-tiles")]
pub fn decode_mvt_tile(
    bytes: alloc::vec::Vec<u8>,
    tile: azul_layout::widgets::map::MapTileId,
    dbg: bool,
) -> Result<alloc::vec::Vec<geojson::Feature>, alloc::string::String> {
    let coord = TileCoord {
        z: tile.z as u32,
        x: tile.x,
        y: tile.y,
    };
    mvt::parse_mvt_tile(bytes, &coord, dbg).map_err(|e| alloc::format!("{e:?}"))
}

/// Expand `{z}`, `{x}`, and `{y}` placeholders in `url_template` for a single tile.
///
/// Hand-rolled instead of calling `td::tile_coords_to_urls` to avoid batch allocation.
pub fn build_tile_url(
    url_template: &str,
    tile: azul_layout::widgets::map::MapTileId,
) -> String {
    use alloc::string::ToString;
    url_template
        .replace("{z}", &tile.z.to_string())
        .replace("{x}", &tile.x.to_string())
        .replace("{y}", &tile.y.to_string())
}

/// Stub used when `map-tiles` is disabled; returns an error so `MapWidget` can build
/// without the MVT dependency tree.
#[cfg(not(feature = "map-tiles"))]
pub fn decode_mvt_tile(
    _bytes: Vec<u8>,
    _tile: azul_layout::widgets::map::MapTileId,
    _dbg: bool,
) -> Result<Vec<()>, String> {
    Err(String::from(
        "azul-dll built without `map-tiles` feature — MVT decode unavailable",
    ))
}

/// What became of the bytes of a tile.
#[cfg(feature = "map-tiles")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tile {
    /// It is on the map.
    Drawn,
    /// Its bytes are no tile: the map was told.
    NotReadable,
    /// The map let go of the job on the way.
    LetGo,
}

/// Background worker thread that fetches, decodes, styles, and rasterizes a single map tile.
///
/// - Resolves tile bytes from in-memory cache (restyle), fresh disk cache, or HTTP GET (showing
///   stale disk tiles immediately while revalidating via `If-None-Match` / `If-Modified-Since`).
/// - Runs `decode_mvt_tile` -> `features_to_svg` -> `draw_tile_svg` off the render thread, polling
///   for `ThreadSendMsg::TerminateThread` between stages.
/// - Sends a `TileReadyMsg` writeback to `map_tile_writeback`. When `AZ_MAP_STATS` is set, logs
///   `AZ_MAP_TILE` and `AZ_MAP_TILE_REVALIDATED` timing lines.
#[cfg(feature = "map-tiles")]
pub extern "C" fn tile_fetch_worker(
    mut init: azul_core::refany::RefAny,
    mut sender: azul_layout::thread::ThreadSender,
    mut recv: azul_core::task::ThreadReceiver,
) {
    use azul_core::refany::{OptionRefAny, RefAny};
    use azul_css::AzString;
    use azul_layout::{
        http::{HttpRequestConfig, HttpResponse, OptionHttpClient},
        thread::{ThreadReceiveMsg, ThreadWriteBackMsg, WriteBackCallback},
        widgets::map::{
            disk_cache::{cache_policy, unix_now, CachePolicy, TileDiskCache},
            draw_tile_svg, map_tile_writeback, DrawnTile, TileFetchInit,
            TileReadyMsg,
        },
    };

    fn millis(since: std::time::Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1000.0
    }

    let Some((tile, url, mapcss, look, cached_bytes, client, disk, language, dbg, stats)) =
        init.downcast_ref::<TileFetchInit>().map(|i| {
            (
                i.tile,
                i.url.as_str().to_string(),
                i.style_css.as_str().to_string(),
                i.look,
                i.bytes.as_ref().to_vec(),
                i.client.clone(),
                TileDiskCache::open(i.cache_dir.as_str(), i.cache_max_bytes, &i.disk_usage),
                i.language.as_str().to_string(),
                // the map debug trace and the tile statistics (`AZ_MAP_STATS`), decided when the
                // map built this job
                i.debug,
                i.stats,
            )
        })
    else {
        return;
    };

    // Check the entire queue for `TerminateThread`, since the UI thread sends `Tick`
    // messages every frame ahead of it.
    let mut cancelled = || loop {
        match recv.recv().into_option() {
            Some(azul_core::task::ThreadSendMsg::TerminateThread) => break true,
            Some(_) => continue,
            None => break false,
        }
    };

    // A job that waited in a thread pool's queue may belong to a map that has
    // since gone away.
    if cancelled() {
        return;
    }

    // Omit `bytes` on restyle (main thread already holds them) and omit the SVG once rasterized.
    let send_back = |sender: &mut azul_layout::thread::ThreadSender,
                     error: AzString,
                     bytes: Vec<u8>,
                     drawn: Option<DrawnTile>| {
        sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
            WriteBackCallback {
                cb: map_tile_writeback,
                ctx: OptionRefAny::None,
            },
            RefAny::new(TileReadyMsg {
                tile,
                svg: AzString::from(""),
                error,
                look,
                bytes: azul_css::U8Vec::from_vec(bytes),
                drawn,
            }),
        )));
    };

    let (z, x, y) = (tile.z, tile.x, tile.y);
    let fail = |sender: &mut azul_layout::thread::ThreadSender, why: String, since| {
        // Said whatever the debug trace: a map that stays empty on a phone is a failed fetch (a TLS root, a cache
        // folder, a timeout, a refused connection) and nothing on the screen or in the log said which, or where.
        let host = url.split("//").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or("?");
        crate::plog_warn!("[map] tile {z}/{x}/{y} from {host}: {why}");
        if dbg {
            eprintln!("[map] worker FAILED tile=({z},{x},{y}): {why}");
        }
        if stats {
            println!("AZ_MAP_TILE {z}/{x}/{y} {:.1} - - 0 failed", millis(since));
        }
        send_back(sender, AzString::from(why), Vec::new(), None);
    };

    // Decode, style and draw `bytes`, and send the drawing back.
    let finish = |sender: &mut azul_layout::thread::ThreadSender,
                      cancelled: &mut dyn FnMut() -> bool,
                      bytes: Vec<u8>,
                      give_back: bool,
                      source: &str,
                      fetch_ms: f64|
     -> Tile {
        if cancelled() {
            return Tile::LetGo;
        }
        let returned = if give_back { bytes.clone() } else { Vec::new() };
        let payload_len = bytes.len();
        let decode_started = std::time::Instant::now();
        let svg = match decode_mvt_tile(bytes, tile, dbg) {
            Ok(features) => {
                let svg = features_to_svg_in(&features, tile, &mapcss, &language);
                if dbg {
                    eprintln!(
                        "[map] worker decoded tile=({z},{x},{y}) look={look:?} {} features \
                         svg_len={} from {source}",
                        features.len(),
                        svg.len()
                    );
                }
                svg
            }
            Err(e) => {
                if dbg {
                    eprintln!("[map] worker decode FAILED tile=({z},{x},{y}): {e}");
                }
                send_back(
                    sender,
                    AzString::from(alloc::format!("decode failed: {e}")),
                    returned,
                    None,
                );
                return Tile::NotReadable;
            }
        };
        let decode_ms = millis(decode_started);
        // The draw (the rasterisation) is the most expensive step of all.
        if cancelled() {
            return Tile::LetGo;
        }
        let draw_started = std::time::Instant::now();
        let drawn = draw_tile_svg(&svg);
        let draw_ms = millis(draw_started);
        if dbg {
            eprintln!(
                "[map] worker drew tile=({z},{x},{y}) image={} labels={} in {draw_ms:.1} ms",
                drawn.image.is_some(),
                drawn.labels.len()
            );
        }
        if stats {
            println!(
                "AZ_MAP_TILE {z}/{x}/{y} {fetch_ms:.1} {decode_ms:.1} {draw_ms:.1} {payload_len} \
                 {source}"
            );
        }
        send_back(sender, AzString::from(""), returned, Some(drawn));
        Tile::Drawn
    };

    // A tile from the network goes into the folder after it was drawn: one that ends the app must not be there at the next start.
    let keep = |tile: Tile, resp: &HttpResponse, policy: &CachePolicy| match (tile, &disk) {
        (Tile::Drawn, Some(disk)) => disk.store(&url, resp.body.as_ref(), policy),
        (Tile::Drawn, None) | (Tile::NotReadable | Tile::LetGo, _) => {}
    };

    // A restyle: the geometry is in hand, only the palette changed.
    if !cached_bytes.is_empty() {
        if dbg {
            eprintln!(
                "[map] worker restyle tile=({z},{x},{y}) look={look:?} - {} cached bytes, no fetch",
                cached_bytes.len()
            );
        }
        finish(&mut sender, &mut cancelled, cached_bytes, false, "memory", 0.0);
        return;
    }

    let get = |validators: &[(String, String)]| {
        let mut config = match &client {
            OptionHttpClient::Some(client) => {
                HttpRequestConfig::default().with_client(client.clone())
            }
            OptionHttpClient::None => HttpRequestConfig::default(),
        };
        for (name, value) in validators {
            config = config.with_header(name.clone(), value.clone());
        }
        azul_layout::http::http_get_with_config(&url, &config)
    };
    let policy_of = |resp: &HttpResponse| {
        cache_policy(
            resp.headers
                .as_ref()
                .iter()
                .map(|h| (h.name.as_str(), h.value.as_str())),
            unix_now(),
        )
    };
    // 200 OK, or 204 No Content for an empty tile.
    let is_tile = |resp: &HttpResponse| matches!(resp.status_code, 200 | 204);

    let held = disk.as_ref().and_then(|d| d.lookup(&url, unix_now()));
    let fetch_started = std::time::Instant::now();
    match held {
        // Fresh on disk: no request at all.
        Some(found) if found.fresh => {
            if dbg {
                eprintln!("[map] worker disk hit tile=({z},{x},{y}) fresh, no request");
            }
            finish(
                &mut sender,
                &mut cancelled,
                found.bytes,
                true,
                "disk",
                millis(fetch_started),
            );
        }
        // Stale on disk: shown at once, then asked about.
        Some(found) => {
            let validators = found.revalidation_headers();
            match finish(&mut sender, &mut cancelled, found.bytes, true, "stale", millis(fetch_started)) {
                Tile::LetGo => return,
                // one that cannot be read is asked for again as well
                Tile::Drawn | Tile::NotReadable => {}
            }
            let asked = std::time::Instant::now();
            match get(&validators) {
                Ok(resp) if resp.status_code == 304 => {
                    if let Some(disk) = &disk {
                        // A tile the folder lost meanwhile is fetched again next time.
                        let _ = disk.renew(&url, &policy_of(&resp));
                    }
                    if dbg {
                        eprintln!("[map] worker revalidated tile=({z},{x},{y}): unchanged");
                    }
                    if stats {
                        println!("AZ_MAP_TILE_REVALIDATED {z}/{x}/{y} {:.1}", millis(asked));
                    }
                }
                Ok(resp) if is_tile(&resp) => {
                    let policy = policy_of(&resp);
                    let body = resp.body.as_ref().to_vec();
                    let tile = finish(&mut sender, &mut cancelled, body, true, "net", millis(asked));
                    keep(tile, &resp, &policy);
                }
                // An error answer or no network: the stale tile stays shown.
                Ok(resp) => {
                    if dbg {
                        eprintln!(
                            "[map] worker revalidation of tile=({z},{x},{y}) got HTTP {}, the \
                             stale tile stays",
                            resp.status_code
                        );
                    }
                }
                Err(e) => {
                    if dbg {
                        eprintln!(
                            "[map] worker revalidation of tile=({z},{x},{y}) failed ({e:?}), \
                             the stale tile stays"
                        );
                    }
                }
            }
        }
        None => match get(&[]) {
            Ok(resp) if is_tile(&resp) => {
                let policy = policy_of(&resp);
                if dbg {
                    eprintln!(
                        "[map] worker fetched tile=({z},{x},{y}) {} bytes",
                        resp.body.as_ref().len()
                    );
                }
                let body = resp.body.as_ref().to_vec();
                let tile = finish(&mut sender, &mut cancelled, body, true, "net", millis(fetch_started));
                keep(tile, &resp, &policy);
            }
            Ok(resp) => fail(
                &mut sender,
                alloc::format!("fetch failed: HTTP {}", resp.status_code),
                fetch_started,
            ),
            Err(e) => fail(
                &mut sender,
                alloc::format!("fetch failed: {e:?}"),
                fetch_started,
            ),
        },
    }
}

/// Register the built-in tile-fetch worker once before any map mounts.
///
/// Called by `App::run` with the other backends (`extra::ensure_platform_backends`) and defensively from [`map_widget_dom`].
pub fn ensure_map_tile_fetcher() {
    #[cfg(feature = "map-tiles")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            let _ = azul_layout::widgets::map::register_map_tile_fetcher(
                azul_layout::thread::ThreadCallback {
                    cb: tile_fetch_worker,
                    ctx: azul_core::refany::OptionRefAny::None,
                },
            );
        });
    }
}

/// Build the rendered `Dom` for `MapWidget` after ensuring the tile-fetch worker is registered.
///
/// Lives in `azul-dll` rather than `azul-layout::widgets::map` so mobile/default builds avoid the
/// MVT dependency tree (`mvt-reader`, `geo-types`, `proj4rs`, `geojson`). When `map-tiles` is
/// disabled, the widget renders placeholders.
pub fn map_widget_dom(widget: azul_layout::widgets::map::MapWidget) -> azul_core::dom::Dom {
    #[cfg(feature = "map-tiles")]
    {
        ensure_map_tile_fetcher();
        widget.dom()
    }
    #[cfg(not(feature = "map-tiles"))]
    {
        // Warn once when rendering placeholders without `map-tiles`.
        static ANNOUNCE: std::sync::Once = std::sync::Once::new();
        ANNOUNCE.call_once(|| {
            eprintln!(
                "[azul][map] MapWidget: this build has no `map-tiles` feature — no tile fetch \
                 worker exists, the map shows its placeholder forever. Rebuild with: cargo build \
                 -p azul-dll --features build-dll,map-tiles"
            );
        });
        widget.dom()
    }
}
