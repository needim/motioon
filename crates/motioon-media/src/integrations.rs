//! motioon's integrations: outside services the app works with through the person's own
//! account. They belong to the app on this Mac, not to a workspace: one connection serves
//! every workspace, every project and the agents.
//!
//! A connection is a key kept in the login Keychain (service `motioon.<id>`), or an
//! environment variable that takes its place when it is set; set and empty, it means not
//! connected and the Keychain is not read. Whether an integration is connected is written
//! apart, with no secret in it (`integrations.json` in the app's support folder): windows ask
//! it on every frame, and the Keychain is read only when a request needs the key, so a new
//! build of the app (which macOS asks about before it reads the Keychain) and the tests (each
//! with a home of its own) do not touch it just to draw. Agents can see what is connected
//! (`list_integrations`) but never handle a key: the person connects an integration on the
//! Integrations page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Result, bail};

/// An outside service the app can work with.
#[derive(Debug, PartialEq, Eq)]
pub struct Integration {
    /// "elevenlabs".
    pub id: &'static str,
    pub name: &'static str,
    /// What it is, in a line.
    pub about: &'static str,
    /// What it adds to motioon, one line each, naming where (for people and agents alike).
    pub gives: &'static [&'static str],
    /// The environment variable that takes the Keychain's place.
    pub key_env: &'static str,
    /// Where the person makes a key.
    pub key_url: &'static str,
}

/// ElevenLabs: voices and sound effects.
pub const ELEVENLABS: Integration = Integration {
    id: "elevenlabs",
    name: "ElevenLabs",
    about: "Natural voices for voiceovers, with every word timed, and sound effects made from a description.",
    gives: &[
        "Voiceovers in your ElevenLabs voices: the Captions tab's Voiceover section, add_voiceover and list_voices for agents",
        "Captions timed from the voice itself, the script as written, with no speech recognition",
        "Sound effects made from a description: the Sound effects tab's search, generate_sfx for agents",
    ],
    key_env: "ELEVENLABS_API_KEY",
    key_url: "https://elevenlabs.io/app/settings/api-keys",
};

/// Every integration, in the order the page shows them.
pub const INTEGRATIONS: &[&Integration] = &[&ELEVENLABS];

/// Where a person connects an integration, for the messages that send them there.
pub const WHERE: &str =
    "Integrations (in the start window beside App library, or at the editor's top right)";

/// The integration with this id.
pub fn find(id: &str) -> Option<&'static Integration> {
    INTEGRATIONS.iter().copied().find(|i| i.id == id)
}

fn keychain_service(integration: &Integration) -> String {
    format!("motioon.{}", integration.id)
}

const KEYCHAIN_ACCOUNT: &str = "api-key";
/// errSecItemNotFound.
const NOT_FOUND: i32 = -25300;

/// The key: from its environment variable when that is set, else from the Keychain (only
/// when it is connected: an integration never connected is not looked up).
pub fn key(integration: &Integration) -> Option<String> {
    let key = match std::env::var(integration.key_env) {
        Ok(key) => key,
        Err(_) if !connected(integration) => return None,
        Err(_) if let Some(key) = kept(integration) => key,
        Err(_) => match security_framework::passwords::get_generic_password(
            &keychain_service(integration),
            KEYCHAIN_ACCOUNT,
        ) {
            Ok(bytes) => {
                let key = String::from_utf8(bytes).ok()?;
                keep(integration, Some(&key));
                key
            }
            // Removed from the Keychain by hand: no longer connected.
            Err(e) if e.code() == NOT_FOUND => {
                mark(integration, false);
                return None;
            }
            Err(_) => return None,
        },
    };
    Some(key.trim().to_string()).filter(|k| !k.is_empty())
}

/// Whether the key comes from the environment (the page says so, and cannot disconnect it).
pub fn from_environment(integration: &Integration) -> bool {
    std::env::var(integration.key_env).is_ok_and(|k| !k.trim().is_empty())
}

/// Whether it is connected: its environment variable set, or connected here (the Keychain is
/// not read). Read once a run and kept, until it is connected or disconnected here.
pub fn connected(integration: &Integration) -> bool {
    if let Ok(known) = KNOWN.lock()
        && let Some(&has) = known.as_ref().and_then(|k| k.get(integration.id))
    {
        return has;
    }
    let has = match std::env::var(integration.key_env) {
        Ok(key) => !key.trim().is_empty(),
        Err(_) => marked(integration),
    };
    remember(integration, has);
    has
}

static KNOWN: Mutex<Option<HashMap<&'static str, bool>>> = Mutex::new(None);

/// Keys read from the Keychain this run. macOS asks the person before a program reads the
/// Keychain (and asks again for each new build of it), so a key is read once a run, not on
/// every request.
static KEYS: Mutex<Option<HashMap<&'static str, String>>> = Mutex::new(None);

fn kept(integration: &Integration) -> Option<String> {
    KEYS.lock()
        .ok()?
        .as_ref()
        .and_then(|k| k.get(integration.id).cloned())
}

fn keep(integration: &Integration, key: Option<&str>) {
    if let Ok(mut keys) = KEYS.lock() {
        let keys = keys.get_or_insert_with(HashMap::new);
        match key {
            Some(key) => keys.insert(integration.id, key.to_string()),
            None => keys.remove(integration.id),
        };
    }
}

fn remember(integration: &Integration, has: bool) {
    if let Ok(mut known) = KNOWN.lock() {
        known
            .get_or_insert_with(HashMap::new)
            .insert(integration.id, has);
    }
}

/// `integrations.json`: `{"<id>": {"connected": true}}`, no key in it.
fn state_file() -> Option<PathBuf> {
    motioon_model::bundle::app_support_dir().map(|d| d.join("integrations.json"))
}

fn read_state() -> serde_json::Value {
    state_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

fn marked(integration: &Integration) -> bool {
    read_state()[integration.id]["connected"] == serde_json::json!(true)
}

/// Writes whether it is connected here, and keeps it for this run. A failure to write is
/// said on stderr: the key itself is in the Keychain either way.
fn mark(integration: &Integration, on: bool) {
    let mut state = read_state();
    state[integration.id] = serde_json::json!({ "connected": on });
    let written = state_file().map(|file| {
        file.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&file, state.to_string()))
    });
    if let Some(Err(e)) = written {
        eprintln!("motioon: integrations.json could not be written: {e}");
    }
    let has = on || std::env::var(integration.key_env).is_ok_and(|k| !k.trim().is_empty());
    remember(integration, has);
}

/// Checks `key` with the service and keeps it in the Keychain. A key the service does not know
/// is refused and nothing is kept.
pub fn connect(integration: &Integration, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        bail!("there is no key to connect with");
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("the key has spaces or line breaks in it (paste it as the service shows it)");
    }
    match integration.id {
        "elevenlabs" => crate::elevenlabs::check_key(key)?,
        other => bail!("no way to check a key of '{other}'"),
    }
    security_framework::passwords::set_generic_password(
        &keychain_service(integration),
        KEYCHAIN_ACCOUNT,
        key.as_bytes(),
    )
    .map_err(|e| anyhow::anyhow!("the Keychain did not take the key: {e}"))?;
    keep(integration, Some(key));
    mark(integration, true);
    Ok(())
}

/// Removes the key from the Keychain (there being none is no error). A key in the environment
/// stays: the integration is still connected then.
pub fn disconnect(integration: &Integration) -> Result<()> {
    match security_framework::passwords::delete_generic_password(
        &keychain_service(integration),
        KEYCHAIN_ACCOUNT,
    ) {
        Ok(()) => {}
        Err(e) if e.code() == NOT_FOUND => {}
        Err(e) => bail!("the Keychain did not remove the key: {e}"),
    }
    keep(integration, None);
    mark(integration, false);
    Ok(())
}

/// One line per integration for agents: connected or not, what it adds, how it is connected.
pub fn summary() -> String {
    let mut out = String::from(
        "motioon's integrations (the app's on this Mac, the same in every workspace):\n",
    );
    for i in INTEGRATIONS {
        let state = if connected(i) {
            "connected"
        } else {
            "not connected"
        };
        out.push_str(&format!("- {} ({}): {state}. {}\n", i.name, i.id, i.about));
        for g in i.gives {
            out.push_str(&format!("  · {g}\n"));
        }
    }
    out.push_str(&format!(
        "Agents never handle keys: the person connects an integration in {WHERE}."
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_integration_is_found_by_its_id_and_says_what_it_adds() {
        for i in INTEGRATIONS {
            assert_eq!(find(i.id), Some(*i));
            assert!(
                !i.gives.is_empty() && i.key_url.starts_with("https://"),
                "{i:?}"
            );
        }
        assert!(find("nothing").is_none());
    }

    #[test]
    fn a_key_read_once_is_kept_for_the_run_until_it_is_disconnected() {
        let eleven = find("elevenlabs").unwrap();
        assert_eq!(kept(eleven), None);
        keep(eleven, Some("sk-test"));
        assert_eq!(kept(eleven).as_deref(), Some("sk-test"));
        keep(eleven, None);
        assert_eq!(kept(eleven), None);
    }
}
