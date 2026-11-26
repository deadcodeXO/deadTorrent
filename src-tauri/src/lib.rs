use librqbit::{api::{Api, TorrentIdOrHash}, AddTorrent, ListenerOptions, Session, SessionOptions, SessionPersistenceConfig};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::{collections::{HashMap, HashSet}, fs::{self, File}, io::{BufRead, BufReader, Write}, net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}, path::{Component, Path, PathBuf}, str::FromStr, sync::{Arc, Mutex}, time::Duration};
use tauri::{menu::{Menu, MenuItem}, tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent}, AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;

struct Engine { session: Arc<Session>, api: Api, download_dir: Mutex<PathBuf>, geo: Arc<GeoDatabase>, local_ips: HashSet<IpAddr> }

#[derive(Clone, Serialize, Deserialize)]
struct CountryGeo { continent: String }
#[derive(Clone, Copy)]
struct Range4 { start: u32, end: u32, country: [u8; 2] }
#[derive(Clone, Copy)]
struct Range6 { start: u128, end: u128, country: [u8; 2] }
struct GeoDatabase { v4: Vec<Range4>, v6: Vec<Range6>, countries: HashMap<String, CountryGeo>, city: maxminddb::Reader<memmap2::Mmap> }

impl GeoDatabase {
    fn load(city_db_path: &Path) -> Result<Self, String> {
        // SAFETY: the versioned city database is only written during first-run extraction, before this mapping is created, and is never modified while the app is running.
        let city = unsafe { maxminddb::Reader::open_mmap(city_db_path) }.map_err(|e| e.to_string())?;
        let countries: HashMap<String, CountryGeo> = serde_json::from_str(include_str!("../resources/country-metadata.json")).map_err(|e| e.to_string())?;
        let decoder = flate2::read::GzDecoder::new(&include_bytes!("../resources/dbip-country-lite-2026-11.csv.gz")[..]);
        let mut v4 = Vec::new(); let mut v6 = Vec::new();
        for line in BufReader::new(decoder).lines() {
            let line = line.map_err(|e| e.to_string())?;
            let mut fields = line.split(',');
            let (Some(start), Some(end), Some(country)) = (fields.next(), fields.next(), fields.next()) else { continue; };
            let code = country.trim().as_bytes();
            if code.len() != 2 { continue; }
            let country = [code[0].to_ascii_uppercase(), code[1].to_ascii_uppercase()];
            match (IpAddr::from_str(start), IpAddr::from_str(end)) {
                (Ok(IpAddr::V4(start)), Ok(IpAddr::V4(end))) => v4.push(Range4 { start: u32::from(start), end: u32::from(end), country }),
                (Ok(IpAddr::V6(start)), Ok(IpAddr::V6(end))) => v6.push(Range6 { start: u128::from(start), end: u128::from(end), country }),
                _ => {}
            }
        }
        v4.sort_unstable_by_key(|range| range.start); v6.sort_unstable_by_key(|range| range.start);
        Ok(Self { v4, v6, countries, city })
    }

    fn locate(&self, ip: IpAddr) -> Option<serde_json::Value> {
        let result = self.city.lookup(ip).ok()?.decode::<maxminddb::geoip2::City<'_>>().ok()??;
        let latitude = result.location.latitude?; let longitude = result.location.longitude?;
        let city = result.city.names.english.unwrap_or_default();
        let country = result.country.names.english.unwrap_or_default();
        let region = result.subdivisions.first().and_then(|s| s.names.english).unwrap_or_default();
        let continent = result.continent.names.english.unwrap_or_default();
        Some(serde_json::json!({"city":city,"region":region,"country":country,"country_code":result.country.iso_code,"continent":continent,"latitude":latitude,"longitude":longitude,"accuracy":"City-level IP estimate"}))
    }

    fn write_blocklist(&self, path: &PathBuf, continents: &[String], countries: &[String], cidrs: &[String]) -> Result<bool, String> {
        let continents: HashSet<String> = continents.iter().map(|s| s.trim().to_ascii_uppercase()).filter(|s| !s.is_empty()).collect();
        let countries: HashSet<String> = countries.iter().map(|s| s.trim().to_ascii_uppercase()).filter(|s| s.len() == 2).collect();
        let mut content = String::new();
        for range in &self.v4 { let code = String::from_utf8_lossy(&range.country); if self.blocked(&code, &continents, &countries) { content.push_str(&format!("{}:{}-{}\n", code, Ipv4Addr::from(range.start), Ipv4Addr::from(range.end))); } }
        for range in &self.v6 { let code = String::from_utf8_lossy(&range.country); if self.blocked(&code, &continents, &countries) { content.push_str(&format!("{}:{}-{}\n", code, Ipv6Addr::from(range.start), Ipv6Addr::from(range.end))); } }
        for cidr in cidrs { match cidr_to_range(cidr.trim()) { Ok(Some(line)) => content.push_str(&format!("custom:{line}\n")), Ok(None) => {}, Err(error) => eprintln!("Ignoring invalid peer CIDR rule: {error}"), } }
        if content.is_empty() { let _ = fs::remove_file(path); return Ok(false); }
        fs::write(path, content).map_err(|e| e.to_string())?;
        Ok(true)
    }

    fn blocked(&self, code: &str, continents: &HashSet<String>, countries: &HashSet<String>) -> bool {
        countries.contains(code) || self.countries.get(code).is_some_and(|meta| continents.contains(&meta.continent.to_ascii_uppercase()))
    }
}

fn cidr_to_range(input: &str) -> Result<Option<String>, String> {
    if input.is_empty() || input.starts_with('#') { return Ok(None); }
    let (address, prefix) = input.split_once('/').unwrap_or((input, ""));
    let ip = IpAddr::from_str(address).map_err(|_| format!("Invalid CIDR address: {input}"))?;
    match ip {
        IpAddr::V4(ip) => { let bits = u32::from(ip); let prefix: u32 = if prefix.is_empty() { 32 } else { prefix.parse().map_err(|_| format!("Invalid CIDR prefix: {input}"))? }; if prefix > 32 { return Err(format!("IPv4 prefix must be between 0 and 32: {input}")); } let mask = if prefix == 0 { 0 } else { u32::MAX << (32-prefix) }; let start = bits & mask; let end = start | !mask; Ok(Some(format!("{}-{}",Ipv4Addr::from(start),Ipv4Addr::from(end)))) },
        IpAddr::V6(ip) => { let bits = u128::from(ip); let prefix: u32 = if prefix.is_empty() { 128 } else { prefix.parse().map_err(|_| format!("Invalid CIDR prefix: {input}"))? }; if prefix > 128 { return Err(format!("IPv6 prefix must be between 0 and 128: {input}")); } let mask = if prefix == 0 { 0 } else { u128::MAX << (128-prefix) }; let start = bits & mask; let end = start | !mask; Ok(Some(format!("{}-{}",Ipv6Addr::from(start),Ipv6Addr::from(end)))) },
    }
}

fn ensure_city_database(data_dir: &Path) -> Result<PathBuf, String> {
    let path = data_dir.join("dbip-city-lite-2026-11.mmdb");
    if path.exists() {
        // SAFETY: no process writes this versioned database after it has been extracted.
        if unsafe { maxminddb::Reader::open_mmap(&path) }.is_ok() { return Ok(path); }
        fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    let temporary = data_dir.join("dbip-city-lite-2026-11.mmdb.tmp");
    let mut decoder = flate2::read::GzDecoder::new(&include_bytes!("../resources/dbip-city-lite-2026-11.mmdb.gz")[..]);
    let mut output = File::create(&temporary).map_err(|e| e.to_string())?;
    std::io::copy(&mut decoder, &mut output).map_err(|e| e.to_string())?;
    output.flush().map_err(|e| e.to_string())?;
    output.sync_all().map_err(|e| e.to_string())?;
    fs::rename(&temporary, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

fn apply_limits(engine: &Engine, download: Option<u64>, upload: Option<u64>) -> Result<(), String> {
    engine.session.ratelimits.set_download_bps(download.and_then(|v| NonZeroU32::new(v.min(u32::MAX as u64) as u32)));
    engine.session.ratelimits.set_upload_bps(upload.and_then(|v| NonZeroU32::new(v.min(u32::MAX as u64) as u32)));
    Ok(())
}

#[derive(Serialize, Deserialize, Default)]
struct Settings { theme: Option<String>, mode: Option<String>, download_dir: Option<String>, download_limit: Option<u64>, upload_limit: Option<u64>, listen_port: Option<u16>, peer_limit: Option<usize>, dht: Option<bool>, upnp: Option<bool>, lsd: Option<bool>, trackers: Option<bool>, ipv4_only: Option<bool>, start_paused: Option<bool>, minimize_to_tray: Option<bool>, close_to_tray: Option<bool>, blocked_continents: Option<Vec<String>>, blocked_countries: Option<Vec<String>>, blocked_cidrs: Option<Vec<String>>, tags: Option<HashMap<u64, Vec<String>>>, queue_order: Option<Vec<usize>> }

#[tauri::command]
fn get_settings(app: AppHandle) -> Result<Settings, String> {
    let path = config_path(&app)?;
    if !path.exists() { return Ok(Settings::default()); }
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let path = config_path(&app)?;
    let data = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(path, data).map_err(|e| e.to_string())?;
    if let Some(tray) = app.tray_by_id("deadtorrent-tray") {
        let _ = tray.set_visible(settings.minimize_to_tray.unwrap_or(false) || settings.close_to_tray.unwrap_or(false));
    }
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn minimize_window(app: AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("main").ok_or_else(|| "Main window is unavailable".to_string())?;
    let settings = get_settings(app.clone())?;
    if settings.minimize_to_tray.unwrap_or(false) {
        window.hide().map_err(|e| e.to_string())
    } else {
        window.minimize().map_err(|e| e.to_string())
    }
}

#[tauri::command]
async fn add_magnet(engine: State<'_, Engine>, magnet: String, paused: Option<bool>, output_folder: Option<String>) -> Result<(), String> {
    let base = resolve_output_folder(&engine, output_folder)?;
    // Resolve the magnet's metadata first so the torrent can be placed in a subfolder named after it.
    let resolved = engine.session.add_torrent(AddTorrent::from_url(magnet), Some(librqbit::AddTorrentOptions { list_only: true, ..Default::default() })).await.map_err(|e| e.to_string())?;
    let librqbit::AddTorrentResponse::ListOnly(librqbit::ListOnlyResponse { info, torrent_bytes, seen_peers, .. }) = resolved else {
        // The magnet is already managed by the session.
        return Ok(());
    };
    let output_folder = torrent_output_folder(&base, &info);
    fs::create_dir_all(&output_folder).map_err(|e| format!("Cannot create download folder: {e}"))?;
    engine.api.api_add_torrent(AddTorrent::from_bytes(torrent_bytes), Some(librqbit::AddTorrentOptions { output_folder: Some(output_folder), paused: paused.unwrap_or(false), initial_peers: Some(seen_peers), ..Default::default() })).await.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_torrent_file(engine: State<'_, Engine>, bytes: Vec<u8>, paused: Option<bool>, output_folder: Option<String>) -> Result<(), String> {
    let base = resolve_output_folder(&engine, output_folder)?;
    let meta = librqbit::torrent_from_bytes(&bytes).map_err(|e| e.to_string())?;
    let info = meta.info.data.validate().map_err(|e| e.to_string())?;
    let output_folder = torrent_output_folder(&base, &info);
    fs::create_dir_all(&output_folder).map_err(|e| format!("Cannot create download folder: {e}"))?;
    engine.api.api_add_torrent(AddTorrent::from_bytes(bytes), Some(librqbit::AddTorrentOptions { output_folder: Some(output_folder), paused: paused.unwrap_or(false), ..Default::default() })).await.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_torrent_file_path(engine: State<'_, Engine>, path: String, paused: Option<bool>, output_folder: Option<String>) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    add_torrent_file(engine, bytes, paused, output_folder).await
}

fn resolve_output_folder(engine: &Engine, requested: Option<String>) -> Result<String, String> {
    let path = requested.filter(|value| !value.trim().is_empty()).map(PathBuf::from)
        .unwrap_or(engine.download_dir.lock().map_err(|e| e.to_string())?.clone());
    fs::create_dir_all(&path).map_err(|e| format!("Cannot create download folder: {e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Every torrent is saved into its own subfolder named after the torrent.
fn torrent_output_folder<B: AsRef<[u8]>>(base: &str, info: &librqbit::ValidatedTorrentMetaV1Info<B>) -> String {
    let mut folder = PathBuf::from(base);
    if let Some(name) = info.name().as_deref().and_then(safe_folder_name) {
        folder.push(name);
    }
    folder.to_string_lossy().into_owned()
}

/// Keeps torrent names usable as a single folder on Windows without allowing path traversal.
fn safe_folder_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || Path::new(name).components().any(|component| !matches!(component, Component::Normal(_))) {
        return None;
    }
    let cleaned: String = name.chars().map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c }).collect();
    let cleaned = cleaned.trim_end_matches(|c| c == ' ' || c == '.');
    if cleaned.is_empty() { None } else { Some(cleaned.to_string()) }
}

#[tauri::command]
fn get_download_dir(engine: State<'_, Engine>) -> Result<String, String> {
    Ok(engine.download_dir.lock().map_err(|e| e.to_string())?.to_string_lossy().into_owned())
}

#[tauri::command]
fn open_torrent_location(app: AppHandle, engine: State<'_, Engine>, id: u64) -> Result<(), String> {
    let details = engine.api.api_torrent_details(TorrentIdOrHash::Id(id as usize)).map_err(|e| e.to_string())?;
    let folder = PathBuf::from(details.output_folder);
    if !folder.is_dir() {
        return Err(format!("This torrent's download folder does not exist: {}", folder.display()));
    }
    app.opener().open_path(folder.to_string_lossy().into_owned(), None::<String>).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_torrents(engine: State<'_, Engine>) -> Result<impl Serialize, String> { Ok(engine.api.api_torrent_list()) }

#[tauri::command]
fn list_torrents_live(engine: State<'_, Engine>) -> impl Serialize {
    engine.api.api_torrent_list_ext(librqbit::api::ApiTorrentListOpts { with_stats: true })
}

#[tauri::command]
async fn torrent_action(engine: State<'_, Engine>, id: u64, action: String, delete_files: Option<bool>) -> Result<(), String> {
    let id = TorrentIdOrHash::Id(id as usize);
    match action.as_str() {
        "pause" => engine.api.api_torrent_action_pause(id).await.map(|_| ()),
        "start" => engine.api.api_torrent_action_start(id).await.map(|_| ()),
        "forget" => engine.session.delete(id, false).await.map_err(Into::into),
        "delete" if delete_files.unwrap_or(false) => engine.session.delete(id, true).await.map_err(Into::into),
        "delete" => engine.session.delete(id, false).await.map_err(Into::into),
        _ => return Err("Unknown torrent action".into()),
    }.map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_files(engine: State<'_, Engine>, id: u64, files: Vec<usize>) -> Result<(), String> {
    engine.api.api_torrent_action_update_only_files(TorrentIdOrHash::Id(id as usize), &files.into_iter().collect::<HashSet<_>>()).await.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_peers(engine: State<'_, Engine>, id: u64) -> Result<impl Serialize, String> {
    engine.api.api_peer_stats(TorrentIdOrHash::Id(id as usize), Default::default()).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_peer_list(engine: State<'_, Engine>, id: u64) -> Result<impl Serialize, String> {
    let snapshot = engine.api.api_peer_stats(TorrentIdOrHash::Id(id as usize), Default::default()).map_err(|e| e.to_string())?;
    Ok(snapshot.peers.into_iter().filter_map(|(addr, stats)| {
        let peer_ip = SocketAddr::from_str(&addr).ok()?.ip();
        if engine.local_ips.contains(&peer_ip) || peer_ip.is_loopback() || peer_ip.is_unspecified() { return None; }
        let location = engine.geo.locate(peer_ip);
        Some(serde_json::json!({"addr": addr, "ip": peer_ip.to_string(), "client": stats.client_name, "state": stats.state, "location": location}))
    }).collect::<Vec<_>>())
}

#[tauri::command]
fn set_download_dir(engine: State<'_, Engine>, path: String) -> Result<(), String> {
    let dir = PathBuf::from(&path);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    *engine.download_dir.lock().map_err(|e| e.to_string())? = dir;
    Ok(())
}

#[tauri::command]
fn get_stats(engine: State<'_, Engine>) -> impl Serialize { engine.api.api_session_stats() }

#[tauri::command]
fn torrent_details(engine: State<'_, Engine>, id: u64) -> Result<impl Serialize, String> {
    engine.api.api_torrent_details(TorrentIdOrHash::Id(id as usize)).map_err(|e| e.to_string())
}

#[tauri::command]
fn torrent_stats(engine: State<'_, Engine>, id: u64) -> Result<impl Serialize, String> {
    engine.api.api_stats_v1(TorrentIdOrHash::Id(id as usize)).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_rate_limits(engine: State<'_, Engine>, app: AppHandle, download: Option<u64>, upload: Option<u64>) -> Result<(), String> {
    apply_limits(&engine, download, upload)?;
    let mut settings = get_settings(app.clone())?;
    settings.download_limit = Some(download.unwrap_or_default());
    settings.upload_limit = Some(upload.unwrap_or_default());
    save_settings(app, settings)
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let config = app.path().app_config_dir()?;
            let data = app.path().app_data_dir()?;
            fs::create_dir_all(&config)?;
            fs::create_dir_all(&data)?;
            let settings_file = config.join("settings.json");
            let settings: Settings = fs::read(&settings_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let city_db_path = ensure_city_database(&data).map_err(std::io::Error::other)?;
            let geo = Arc::new(GeoDatabase::load(&city_db_path).map_err(std::io::Error::other)?);
            let output = settings.download_dir.map(PathBuf::from).unwrap_or_else(|| dirs::download_dir().unwrap_or_else(|| data.join("Downloads")));
            fs::create_dir_all(&output)?;
            let mut options = SessionOptions::default();
            options.fastresume = true;
            options.persistence = Some(SessionPersistenceConfig::Json { folder: Some(data.join("session")) });
            if settings.dht == Some(false) { options.dht = None; }
            options.disable_trackers = settings.trackers == Some(false);
            options.ipv4_only = settings.ipv4_only.unwrap_or(false);
            options.peer_limit = settings.peer_limit.filter(|limit| *limit > 0);
            options.disable_local_service_discovery = settings.lsd == Some(false);
            let blocklist_path = data.join("peer-blocklist.txt");
            if geo.write_blocklist(&blocklist_path, settings.blocked_continents.as_deref().unwrap_or_default(), settings.blocked_countries.as_deref().unwrap_or_default(), settings.blocked_cidrs.as_deref().unwrap_or_default()).map_err(std::io::Error::other)? {
                options.blocklist_url = Some(url::Url::from_file_path(&blocklist_path).map_err(|_| std::io::Error::other("Could not create local peer blocklist URL"))?.to_string());
            }
            let mut listener = ListenerOptions::default();
            listener.listen_addr.set_port(settings.listen_port.unwrap_or(4242));
            listener.announce_port = Some(settings.listen_port.unwrap_or(4242));
            listener.enable_upnp_port_forwarding = settings.upnp.unwrap_or(false);
            options.listen = Some(listener);
            let session = tauri::async_runtime::block_on(Session::new_with_opts(output.clone(), options))?;
            let api = Api::new(session.clone(), None);
            let mut local_ips: HashSet<IpAddr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().map(|interface| interface.ip()).collect();
            local_ips.insert(IpAddr::V4(Ipv4Addr::LOCALHOST));
            local_ips.insert(IpAddr::V6(Ipv6Addr::LOCALHOST));
            app.manage(Engine { session, api, download_dir: Mutex::new(output), geo, local_ips });
            let show_item = MenuItem::with_id(app, "show", "Open deadTorrent", true, None::<&str>)?;
            let exit_item = MenuItem::with_id(app, "exit", "Exit deadTorrent", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &exit_item])?;
            let tray_icon = app.default_window_icon().cloned().ok_or_else(|| std::io::Error::other("Default app icon is unavailable for the system tray"))?;
            let tray = TrayIconBuilder::with_id("deadtorrent-tray")
                .icon(tray_icon)
                .tooltip("deadTorrent")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main_window(app),
                    "exit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;
            tray.set_visible(settings.minimize_to_tray.unwrap_or(false) || settings.close_to_tray.unwrap_or(false))?;
            if let Some(engine) = app.try_state::<Engine>() {
                apply_limits(&engine, settings.download_limit.filter(|v| *v > 0).map(|v| v * 1024), settings.upload_limit.filter(|v| *v > 0).map(|v| v * 1024)).map_err(std::io::Error::other)?;
            }
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut timer = tokio::time::interval(Duration::from_secs(1));
                loop {
                    timer.tick().await;
                    if let Some(engine) = handle.try_state::<Engine>() {
                        let torrents = engine.api.api_torrent_list_ext(librqbit::api::ApiTorrentListOpts { with_stats: true });
                        let stats = engine.api.api_session_stats();
                        let _ = handle.emit("torrent-update", serde_json::to_value(torrents).unwrap_or_default());
                        let _ = handle.emit("session-stats", serde_json::to_value(stats).unwrap_or_default());
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let settings = get_settings(window.app_handle().clone()).unwrap_or_default();
                if settings.close_to_tray.unwrap_or(false) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![get_settings, save_settings, get_download_dir, open_torrent_location, minimize_window, add_magnet, add_torrent_file, add_torrent_file_path, list_torrents, list_torrents_live, torrent_action, set_files, get_peers, get_peer_list, get_stats, torrent_details, torrent_stats, set_rate_limits, set_download_dir])
        .run(tauri::generate_context!())
        .expect("error while running deadTorrent");
}
