//! System D-Bus calls: the charge limit (system76-power), the power profile
//! (`net.hadess.PowerProfiles`, which system76-power also serves) and the
//! charge history (UPower). Every call is async and bounded by a timeout, and
//! the app only runs them from `Task`s, so a stuck daemon can never freeze
//! the panel.

use std::collections::HashMap;
use std::time::Duration;

use zbus::zvariant::{OwnedValue, Value};
use zbus::Connection;

use crate::history::Sample;

const CALL_TIMEOUT: Duration = Duration::from_secs(3);

const S76: &str = "com.system76.PowerDaemon";
const S76_PATH: &str = "/com/system76/PowerDaemon";

const PROFILES: &str = "net.hadess.PowerProfiles";
const PROFILES_PATH: &str = "/net/hadess/PowerProfiles";

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// What the popup's controls show: the charge thresholds and the profiles.
/// Each half is optional, so a machine without system76-power still gets its
/// profile buttons, and the reverse.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerState {
    /// `(start, end)` charge thresholds in percent.
    pub thresholds: Option<(u8, u8)>,
    pub profiles: Vec<String>,
    pub active_profile: Option<String>,
}

async fn bounded<T>(
    what: &str,
    call: impl std::future::Future<Output = zbus::Result<T>>,
) -> Result<T, String> {
    match tokio::time::timeout(CALL_TIMEOUT, call).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(format!("{what}: {e}")),
        Err(_) => Err(format!("{what}: no answer in {}s", CALL_TIMEOUT.as_secs())),
    }
}

async fn system() -> Result<Connection, String> {
    bounded("system bus", Connection::system()).await
}

/// Reads the thresholds and the profiles. Errors in one half are logged and
/// leave that half empty, so the other half still shows.
pub async fn read_state() -> PowerState {
    let Ok(conn) = system().await.inspect_err(|e| log::warn!("{e}")) else {
        return PowerState::default();
    };

    let thresholds = bounded(
        "charge thresholds",
        conn.call_method(Some(S76), S76_PATH, Some(S76), "GetChargeThresholds", &()),
    )
    .await
    .and_then(|reply| {
        reply
            .body()
            .deserialize::<(u8, u8)>()
            .map_err(|e| e.to_string())
    })
    .inspect_err(|e| log::debug!("{e}"))
    .ok();

    let active_profile = get_property(&conn, "ActiveProfile")
        .await
        .and_then(|value| String::try_from(value).map_err(|e| e.to_string()))
        .inspect_err(|e| log::debug!("active profile: {e}"))
        .ok();

    let profiles = get_property(&conn, "Profiles")
        .await
        .and_then(|value| {
            Vec::<HashMap<String, OwnedValue>>::try_from(value).map_err(|e| e.to_string())
        })
        .map(|list| {
            list.into_iter()
                .filter_map(|mut entry| {
                    entry
                        .remove("Profile")
                        .and_then(|name| String::try_from(name).ok())
                })
                .collect()
        })
        .inspect_err(|e| log::debug!("profiles: {e}"))
        .unwrap_or_default();

    PowerState {
        thresholds,
        profiles,
        active_profile,
    }
}

async fn get_property(conn: &Connection, name: &str) -> Result<OwnedValue, String> {
    let reply = bounded(
        name,
        conn.call_method(
            Some(PROFILES),
            PROFILES_PATH,
            Some(PROPERTIES),
            "Get",
            &(PROFILES, name),
        ),
    )
    .await?;
    reply
        .body()
        .deserialize::<OwnedValue>()
        .map_err(|e| e.to_string())
}

pub async fn set_thresholds(start: u8, end: u8) -> Result<(), String> {
    let conn = system().await?;
    bounded(
        "set charge thresholds",
        conn.call_method(
            Some(S76),
            S76_PATH,
            Some(S76),
            "SetChargeThresholds",
            &((start, end),),
        ),
    )
    .await
    .map(|_| ())
}

pub async fn set_profile(profile: String) -> Result<(), String> {
    let conn = system().await?;
    bounded(
        "set power profile",
        conn.call_method(
            Some(PROFILES),
            PROFILES_PATH,
            Some(PROPERTIES),
            "Set",
            &(PROFILES, "ActiveProfile", Value::from(profile.as_str())),
        ),
    )
    .await
    .map(|_| ())
}

/// UPower's charge history for one battery (`BAT0` and so on) over the last
/// `seconds`. UPower stores a sample only when the level or state changes.
pub async fn charge_history(battery: String, seconds: u32) -> Result<Vec<Sample>, String> {
    let conn = system().await?;
    let path = format!("/org/freedesktop/UPower/devices/battery_{battery}");
    let reply = bounded(
        "charge history",
        conn.call_method(
            Some(UPOWER),
            path.as_str(),
            Some(UPOWER_DEVICE),
            "GetHistory",
            &("charge", seconds, 1000_u32),
        ),
    )
    .await?;
    let rows: Vec<(u32, f64, u32)> = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(time, value, state)| Sample { time, value, state })
        .collect())
}
