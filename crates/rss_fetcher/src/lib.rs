use cadmus_core::anyhow::{Context, Error};
use cadmus_core::chrono::{DateTime, Utc};
use cadmus_core::helpers::{load_json, load_toml};
use cadmus_core::serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub mod epub;

pub const SETTINGS_PATH: &str = "Settings.toml";
pub const SESSION_PATH: &str = ".session.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "cadmus_core::serde")]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    pub feeds: Vec<Feed>,
    #[serde(default = "default_user_agent")]
    pub user_agent: String,
}

fn default_user_agent() -> String {
    "cadmus-rss-fetcher/0.1".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            feeds: Vec::new(),
            user_agent: default_user_agent(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "cadmus_core::serde")]
#[serde(default, rename_all = "kebab-case")]
pub struct Feed {
    pub url: String,
    pub name: String,
    #[serde(default = "default_max_items")]
    pub max_items: usize,
}

fn default_max_items() -> usize {
    20
}

impl Default for Feed {
    fn default() -> Self {
        Feed {
            url: String::new(),
            name: String::new(),
            max_items: default_max_items(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "cadmus_core::serde")]
pub struct Session {
    pub feeds: HashMap<String, FeedSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "cadmus_core::serde")]
pub struct FeedSession {
    pub last_fetch: DateTime<Utc>,
    pub seen_guids: HashSet<String>,
}

pub fn load_settings(path: &str) -> Result<Settings, Error> {
    load_toml::<Settings, _>(path)
        .with_context(|| format!("can't load settings from {}", path))
}

pub fn load_session(path: &str) -> Result<Session, Error> {
    load_json::<Session, _>(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_deserialization() {
        let toml_str = r#"
user-agent = "test-agent/1.0"

[[feeds]]
url = "https://example.com/feed.xml"
name = "Example Feed"
max-items = 10

[[feeds]]
url = "https://example.com/feed2.xml"
name = "Example Feed 2"
"#;

        let settings: Settings = toml::from_str(toml_str).expect("Failed to deserialize settings");
        assert_eq!(settings.user_agent, "test-agent/1.0");
        assert_eq!(settings.feeds.len(), 2);
        assert_eq!(settings.feeds[0].url, "https://example.com/feed.xml");
        assert_eq!(settings.feeds[0].name, "Example Feed");
        assert_eq!(settings.feeds[0].max_items, 10);
        assert_eq!(settings.feeds[1].max_items, 20); // default
    }

    #[test]
    fn test_deduplication() {
        let mut session = Session::default();
        let feed_name = "test-feed";

        session.feeds.insert(
            feed_name.to_string(),
            FeedSession {
                last_fetch: Utc::now(),
                seen_guids: vec!["guid1".to_string(), "guid2".to_string()]
                    .into_iter()
                    .collect(),
            },
        );

        let feed_session = session.feeds.get(feed_name).unwrap();
        let new_guids = vec!["guid1", "guid2", "guid3", "guid4"];

        let new_items: Vec<_> = new_guids
            .into_iter()
            .filter(|guid| !feed_session.seen_guids.contains(*guid))
            .collect();

        assert_eq!(new_items.len(), 2);
        assert!(new_items.contains(&"guid3"));
        assert!(new_items.contains(&"guid4"));
    }

    #[test]
    fn test_session_serialization() {
        let mut session = Session::default();
        session.feeds.insert(
            "feed1".to_string(),
            FeedSession {
                last_fetch: Utc::now(),
                seen_guids: vec!["item1".to_string(), "item2".to_string()]
                    .into_iter()
                    .collect(),
            },
        );

        let serialized = serde_json::to_string(&session).expect("Failed to serialize");
        let deserialized: Session =
            serde_json::from_str(&serialized).expect("Failed to deserialize");

        assert_eq!(deserialized.feeds.len(), 1);
        assert!(deserialized.feeds.contains_key("feed1"));
    }
}
