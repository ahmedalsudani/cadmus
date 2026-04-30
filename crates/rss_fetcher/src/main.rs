use cadmus_core::anyhow::{format_err, Context, Error};
use cadmus_core::chrono::{Local, Utc};
use cadmus_core::helpers::save_json;
use cadmus_core::serde_json::json;
use reqwest::blocking::Client;
use rss_fetcher::{
    load_session, load_settings, FeedSession, SESSION_PATH, SETTINGS_PATH,
};
use std::collections::HashSet;
use std::env;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn main() -> Result<(), Error> {
    let mut args = env::args().skip(1);
    let library_path = PathBuf::from(
        args.next()
            .ok_or_else(|| format_err!("missing argument: library path"))?,
    );
    let save_path = PathBuf::from(
        args.next()
            .ok_or_else(|| format_err!("missing argument: save path"))?,
    );
    let wifi = args
        .next()
        .ok_or_else(|| format_err!("missing argument: wifi status"))
        .and_then(|v| v.parse::<bool>().map_err(Into::into))?;
    let online = args
        .next()
        .ok_or_else(|| format_err!("missing argument: online status"))
        .and_then(|v| v.parse::<bool>().map_err(Into::into))?;

    let settings = load_settings(SETTINGS_PATH)?;
    let mut session = load_session(SESSION_PATH).unwrap_or_default();

    if !online {
        if !wifi {
            println!("{}", json!({"type": "notify", "message": "Establishing a network connection."}));
            println!("{}", json!({"type": "setWifi", "enable": true}));
        } else {
            println!("{}", json!({"type": "notify", "message": "Waiting for the network to come up."}));
        }
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
    }

    if !save_path.exists() {
        std::fs::create_dir_all(&save_path)?;
    }

    let sigterm = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&sigterm))?;

    let client = Client::builder()
        .user_agent(&settings.user_agent)
        .timeout(Duration::from_secs(30))
        .build()?;

    let mut total_new = 0usize;

    'feeds: for feed in &settings.feeds {
        if sigterm.load(Ordering::Relaxed) {
            break;
        }

        let body = match client.get(&feed.url).send().and_then(|r| r.bytes()) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("Can't fetch {}: {:#}.", feed.url, err);
                continue;
            }
        };

        let parsed = match feed_rs::parser::parse(body.as_ref()) {
            Ok(p) => p,
            Err(err) => {
                eprintln!("Can't parse {}: {:#}.", feed.url, err);
                continue;
            }
        };

        let feed_session = session
            .feeds
            .entry(feed.name.clone())
            .or_insert_with(|| FeedSession {
                last_fetch: Utc::now(),
                seen_guids: HashSet::new(),
            });

        let limit = if feed.max_items == 0 { 20 } else { feed.max_items };

        for entry in parsed.entries.into_iter().take(limit) {
            if sigterm.load(Ordering::Relaxed) {
                break 'feeds;
            }

            let guid = entry_guid(&entry);
            if feed_session.seen_guids.contains(&guid) {
                continue;
            }

            let title = entry
                .title
                .as_ref()
                .map(|t| t.content.clone())
                .unwrap_or_else(|| "Untitled".to_string());

            let author = entry
                .authors
                .first()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| feed.name.clone());

            let published_dt = entry.published.or(entry.updated);
            let year = published_dt
                .map(|d| d.format("%Y").to_string())
                .unwrap_or_default();
            let added = published_dt
                .unwrap_or_else(Utc::now)
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();

            let epub_path = match rss_fetcher::epub::write_item(&entry, &feed.name, &save_path) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("Can't write EPUB for {}: {:#}.", title, err);
                    continue;
                }
            };

            let size = File::open(&epub_path)
                .and_then(|f| f.metadata())
                .map(|m| m.len())
                .unwrap_or(0);

            feed_session.seen_guids.insert(guid);
            feed_session.last_fetch = Utc::now();
            total_new += 1;

            if let Ok(rel) = epub_path.strip_prefix(&library_path) {
                let info = json!({
                    "title": title,
                    "author": author,
                    "year": year,
                    "identifier": entry.id,
                    "added": added,
                    "file": {
                        "path": rel,
                        "kind": "epub",
                        "size": size,
                    },
                });
                println!("{}", json!({"type": "addDocument", "info": info}));
            }
        }
    }

    let message = if total_new == 0 {
        "No new feed items.".to_string()
    } else {
        format!(
            "Downloaded {} feed item{}.",
            total_new,
            if total_new != 1 { "s" } else { "" }
        )
    };
    println!("{}", json!({"type": "notify", "message": message}));

    if !wifi {
        println!("{}", json!({"type": "setWifi", "enable": false}));
    }

    save_json(&session, SESSION_PATH).context("can't save session")?;
    Ok(())
}

fn entry_guid(entry: &feed_rs::model::Entry) -> String {
    if !entry.id.is_empty() {
        return entry.id.clone();
    }
    if let Some(link) = entry.links.first() {
        return link.href.clone();
    }
    let title = entry
        .title
        .as_ref()
        .map(|t| t.content.as_str())
        .unwrap_or("");
    let date = entry
        .published
        .or(entry.updated)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();
    format!("{}|{}", title, date)
}
