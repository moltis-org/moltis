//! Local desktop requests. Provider tokens never go to the selected Moltis daemon.
use {
    anyhow::Context,
    moltis_desktop_cloud::{digitalocean, review},
    secrecy::SecretString,
    serde::Deserialize,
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
    Discard {
        deployment_id: String,
    },
}

async fn handle(request: Request) -> anyhow::Result<Option<review::Review>> {
    let dir = moltis_config::config_dir()
        .context("Desktop config directory unavailable")?
        .join("desktop/digitalocean");
    match request {
        Request::Open => Ok(review::load(&dir)?),
        Request::Quote {
            token,
            size,
            region,
        } => {
            let price = digitalocean::quote(&token, size.trim(), region.trim()).await?;
            Ok(Some(review::save(&dir, price)?))
        },
        Request::Discard { deployment_id } => {
            review::discard(&dir, &deployment_id)?;
            Ok(None)
        },
    }
}

pub fn dispatch(host: &moonframe::Handle, from: &str, request: serde_json::Value) {
    let origin = host.origin();
    let host = host.clone();
    let to = from.to_owned();
    tokio::spawn(async move {
        let result = async { handle(serde_json::from_value(request)?).await }.await;
        let reply = match result {
            Ok(review) => {
                serde_json::json!({ "reply": "cloud-review", "ok": true, "data": review })
            },
            Err(error) => {
                serde_json::json!({ "reply": "cloud-review", "ok": false, "error": error.to_string() })
            },
        };
        host.send_to_origin(origin, &to, crate::data_conv::json_to_data(&reply));
    });
}
