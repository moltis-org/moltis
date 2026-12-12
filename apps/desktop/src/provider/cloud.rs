//! Local desktop requests. Provider tokens never go to the selected Moltis daemon.
use {
    anyhow::Context,
    moltis_desktop_cloud::{digitalocean, review},
    secrecy::SecretString,
    serde::{Deserialize, Serialize},
    std::path::PathBuf,
    tokio::task::spawn_blocking,
    uuid::Uuid,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Open,
    Quote {
        token: SecretString,
        region: String,
        size: String,
    },
    Recover {
        token: SecretString,
        deployment_id: Uuid,
    },
    Discard {
        deployment_id: Uuid,
    },
}

#[derive(Serialize)]
struct View {
    #[serde(flatten)]
    review: review::Review,
    submitted: bool,
    droplet_id: Option<String>,
}

impl From<review::Saved> for View {
    fn from(saved: review::Saved) -> Self {
        match saved {
            review::Saved::Estimate(review) => Self {
                review,
                submitted: false,
                droplet_id: None,
            },
            review::Saved::Submitted {
                review, droplet_id, ..
            } => Self {
                review,
                submitted: true,
                droplet_id: droplet_id.map(|id| id.to_string()),
            },
        }
    }
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn handle(dir: PathBuf, request: Request) -> anyhow::Result<Option<View>> {
    let saved = match request {
        Request::Open => spawn_blocking(move || review::load(&dir)).await??,
        Request::Quote {
            token,
            size,
            region,
        } => {
            let price = digitalocean::quote(&token, size.trim(), region.trim()).await?;
            Some(spawn_blocking(move || review::save(&dir, price)).await??)
        },
        Request::Discard { deployment_id } => {
            spawn_blocking(move || review::discard(&dir, deployment_id)).await??;
            None
        },
        Request::Recover {
            token,
            deployment_id,
        } => {
            let path = dir.clone();
            let saved = spawn_blocking(move || review::load(&path)).await??;
            let Some(review::Saved::Submitted {
                review,
                owner,
                droplet_id,
            }) = saved
            else {
                anyhow::bail!("Open the pending deployment again.");
            };
            if review.deployment_id != deployment_id {
                anyhow::bail!("The deployment changed. Open it again.");
            }
            let id = match droplet_id {
                Some(id) => id,
                None => digitalocean::lookup(&token, &review, &owner).await?,
            };
            Some(spawn_blocking(move || review::bind(&dir, &review, &owner, id)).await??)
        },
    };
    Ok(saved.map(View::from))
}

fn reply(result: anyhow::Result<Option<View>>) -> moonframe::Data {
    let message = match result {
        Ok(review) => serde_json::json!({ "reply": "cloud-review", "ok": true, "data": review }),
        Err(error) => {
            serde_json::json!({ "reply": "cloud-review", "ok": false, "error": error.to_string() })
        },
    };
    crate::data_conv::json_to_data(&message)
}

pub fn dispatch(host: &moonframe::Handle, from: &str, request: serde_json::Value) {
    let origin = host.origin();
    let host = host.clone();
    let to = from.to_owned();
    tokio::spawn(async move {
        let result = async {
            let dir = moltis_config::config_dir()
                .context("Desktop config directory unavailable")?
                .join("desktop/digitalocean");
            handle(dir, serde_json::from_value(request)?).await
        }
        .await;
        host.send_to_origin(origin, &to, reply(result));
    });
}

#[cfg(test)]
mod tests {
    use {
        crate::{
            data_conv::data_to_json,
            provider::cloud::{handle, reply},
        },
        moltis_desktop_cloud::review::{self, Owner, Quote},
        moonframe::moonframe_core::{Data, Roots, Workspace},
        std::{num::NonZeroU64, path::Path},
    };

    // Start a fresh Servers mod each time, just as after a desktop restart.
    async fn reopen(dir: &Path) -> anyhow::Result<String> {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
        let mut workspace = Workspace::open(Roots::new([app]), false);
        workspace.take_outbox();
        workspace.send("servers", "servers", "cloud-open".into());
        let outbox = workspace.take_outbox();
        let request = outbox
            .iter()
            .find_map(|(_, _, msg)| msg.get("cloud_review"))
            .ok_or_else(|| anyhow::anyhow!("missing cloud request"))?;
        assert_eq!(request, &Data::map([("action", "open".into())]));
        let response = reply(
            handle(
                dir.to_owned(),
                serde_json::from_value(data_to_json(request))?,
            )
            .await,
        );
        assert!(
            response
                .get("data")
                .and_then(|data| data.get("owner"))
                .is_none()
        );
        workspace.send("provider:moltis", "servers", response);
        let view = workspace
            .view_tree("servers", &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        if view
            .nodes
            .iter()
            .any(|n| n.name == "DigitalOcean read token")
        {
            let dummy = uuid::Uuid::new_v4().to_string();
            workspace.send(
                "servers",
                "servers",
                Data::map([
                    ("msg", "cloud-token".into()),
                    ("value", dummy.clone().into()),
                ]),
            );
            for inspect_live in [false, true] {
                let inspected = workspace
                    .view_tree("servers", &|_| true, &|_, id| {
                        (inspect_live && matches!(id, "cloud-token" | "cloud-recovery-token"))
                            .then(|| dummy.clone())
                    })
                    .map_err(anyhow::Error::msg)?;
                assert!(!inspected.lines().contains(&dummy));
                assert!(inspected.nodes.iter().any(|n| !n.disabled
                    && matches!(
                        n.name.as_str(),
                        "Look up and save price" | "Check for existing Droplet"
                    )));
            }
        }
        Ok(view.lines())
    }

    #[tokio::test]
    async fn servers_only_offers_recovery_for_an_uncertain_submission() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        assert!(reopen(dir).await?.contains("DigitalOcean read token"));
        let saved = review::save(dir, Quote {
            size: "s-1vcpu-1gb".into(),
            region: "nyc3".into(),
            hourly_usd: 0.00893,
            monthly_usd: 6.0,
        })?;
        let review = saved.review();
        let estimate = reopen(dir).await?;
        assert!(estimate.contains("Discard estimate"));
        assert!(estimate.contains("$0.00893/hour, $6/month"));
        let owner = Owner::Team("original-team".into());
        review::reserve_submission(dir, review, owner.clone(), &review.quote)?;
        let pending = reopen(dir).await?;
        assert!(pending.contains(&review.deployment_id.to_string()));
        assert!(pending.contains("Check for existing Droplet"));
        assert!(pending.contains("DigitalOcean read token"));
        assert!(!pending.contains("Discard estimate"));
        assert!(!pending.contains("No Droplet has been ordered"));
        review::bind(dir, review, &owner, NonZeroU64::MAX)?;
        let bound = reopen(dir).await?;
        assert!(bound.contains(&format!("Droplet ID: {}", NonZeroU64::MAX)));
        assert!(!bound.contains("Check for existing Droplet"));
        assert!(!bound.contains("Discard estimate"));
        Ok(())
    }
}
