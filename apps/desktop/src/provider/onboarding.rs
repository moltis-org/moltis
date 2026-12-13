//! Complete local setup through the same identity write as the web wizard.
use {
    anyhow::{Result, ensure},
    moltis_client::{Connection, Endpoint, api::Rpc, protocol::client_api::AgentIdentity},
    moltis_config::Timezone,
    serde::{Deserialize, Serialize},
    serde_json::{Map, Value, json},
};

use crate::{data_conv::json_to_data, provider::connection::RuntimeCtx, servers::ServerProfile};

// Local WebSockets can connect before onboarding. Only the built-in profile
// shares the desktop user's completion marker, never an SSH tunnel or LAN URL.
pub(super) async fn pending(
    profile: &ServerProfile,
    endpoint: &Endpoint,
    marker: &std::path::Path,
) -> bool {
    profile.is_local()
        && endpoint.is_loopback()
        && matches!(tokio::fs::try_exists(marker).await, Ok(false))
}

#[derive(Deserialize, Serialize)]
struct Profile {
    name: String,
    user_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    emoji: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    user_timezone: Option<Timezone>,
    #[serde(skip_serializing)]
    model: Option<String>,
}

// macOS and most Linux systems link /etc/localtime into their IANA database.
// If the link is missing or unknown, leave any gateway time zone untouched.
fn zone_from_link(link: &std::path::Path) -> Option<Timezone> {
    let (_, name) = link.to_str()?.rsplit_once("zoneinfo/")?;
    name.parse().ok()
}

async fn save(
    client: &Connection,
    mut profile: Profile,
    marker: &std::path::Path,
) -> Result<AgentIdentity> {
    profile.name = profile.name.trim().to_owned();
    profile.user_name = profile.user_name.trim().to_owned();
    ensure!(
        !profile.name.is_empty() && !profile.user_name.is_empty(),
        "Enter both names."
    );
    if tokio::fs::try_exists(marker).await? {
        return Ok(client.agent_identity().await?);
    }
    profile.user_timezone = tokio::fs::read_link("/etc/localtime")
        .await
        .ok()
        .as_deref()
        .and_then(zone_from_link);
    let identity = client.call_typed("agent.identity.update", &profile).await?;
    ensure!(
        tokio::fs::try_exists(marker).await?,
        "Moltis could not save setup. Check that its data folder is writable and try again."
    );
    Ok(identity)
}

pub(super) async fn finish(ctx: RuntimeCtx, message: &Map<String, Value>) {
    let (connection, generation, epoch, marker) = {
        let state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(profile) = state.active.as_ref().filter(|profile| profile.is_local()) else {
            return;
        };
        if !state.local_setup
            || !state.is_connected()
            || state.demo
            || message.get("generation").and_then(Value::as_u64) != Some(state.generation)
            || message.get("epoch").and_then(Value::as_u64) != Some(state.data_epoch)
        {
            return;
        }
        (
            ctx.live_client().and_then(|client| client.connection()),
            state.generation,
            state.data_epoch,
            profile.onboarding_marker(),
        )
    };

    let Some(input) = message.get("finish_setup") else {
        return;
    };
    let result = async {
        let connection = connection.ok_or_else(|| {
            anyhow::anyhow!("Lost connection to Moltis. Reconnect and try again.")
        })?;
        let mut profile: Profile = serde_json::from_value(input.clone())?;
        let model = profile.model.take();
        let identity = save(&connection, profile, &marker).await?;
        anyhow::Ok((identity, model))
    }
    .await;
    let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    if state.generation != generation || state.data_epoch != epoch || !state.is_connected() {
        return;
    }
    match result {
        Ok((identity, model)) => {
            if let Some(id) = model
                && state.models.iter().flatten().any(|entry| entry.id == id)
            {
                state.active_model = Some(id);
            }
            state.identity = Some(identity);
            state.local_setup = false;
            drop(state);
            ctx.publish();
        },
        Err(error) => {
            drop(state);
            ctx.host.send(
                "onboarding",
                json_to_data(&json!({
                    "error":error.to_string(), "generation":generation, "epoch":epoch
                })),
            );
        },
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            provider::onboarding::{Profile, pending, zone_from_link},
            servers::{LOCAL_ID, ServerProfile},
        },
        moltis_client::{Endpoint, TlsTrust},
    };

    #[test]
    fn native_onboarding_uses_a_known_local_zone_and_keeps_model_out_of_identity()
    -> anyhow::Result<()> {
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "name": "Moltis", "user_name": "Alex", "model": "local", "user_timezone": "UTC"
        }))?;
        assert!(profile.user_timezone.is_none());
        assert!(zone_from_link("zoneinfo/invalid".as_ref()).is_none());
        profile.user_timezone =
            zone_from_link("/var/db/timezone/zoneinfo/America/Los_Angeles".as_ref());
        assert_eq!(
            serde_json::to_value(profile)?,
            serde_json::json!({
                "name": "Moltis", "user_name": "Alex", "user_timezone": "America/Los_Angeles"
            })
        );
        Ok(())
    }

    #[tokio::test]
    async fn native_onboarding_only_for_unfinished_builtin_loopback() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join(".onboarded");
        let local = Endpoint::parse("http://localhost:5000", TlsTrust::System)?;
        let external = Endpoint::parse("https://example.org", TlsTrust::System)?;
        let mut profile = ServerProfile::direct("This computer", local.clone());
        assert!(!pending(&profile, &local, &marker).await);
        profile.id = LOCAL_ID.into();
        assert!(!pending(&profile, &external, &marker).await);
        assert!(pending(&profile, &local, &marker).await);
        std::fs::write(&marker, "")?;
        assert!(!pending(&profile, &local, &marker).await);
        Ok(())
    }
}
