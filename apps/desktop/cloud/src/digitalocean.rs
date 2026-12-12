//! Read-only DigitalOcean API. Follow pagination by number on the pinned origin.
use std::{num::NonZeroU64, time::Duration};

use {
    reqwest::{Client, Request, StatusCode},
    secrecy::{ExposeSecret, SecretString},
    serde::{Deserialize, de::DeserializeOwned},
};

use crate::{
    error::Error,
    observe::measured,
    review::{Owner, Quote, Review},
};

#[derive(Deserialize)]
struct Page {
    sizes: Vec<Size>,
    meta: Meta,
}

#[derive(Deserialize)]
struct Meta {
    total: usize,
}

#[derive(Deserialize)]
struct Size {
    slug: String,
    available: bool,
    regions: Vec<String>,
    price_hourly: f64,
    price_monthly: f64,
}

impl Size {
    fn quote(self, region: &str) -> Result<Quote, Error> {
        if !self.available || !self.regions.iter().any(|r| r == region) {
            return Err(Error::Unavailable);
        }
        let quote = Quote {
            size: self.slug,
            region: region.to_owned(),
            hourly_usd: self.price_hourly,
            monthly_usd: self.price_monthly,
        };
        quote.validate()?;
        Ok(quote)
    }
}

const API: &str = "https://api.digitalocean.com/v2";

fn client() -> Result<Client, Error> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

fn request(client: &Client, token: &SecretString, url: String) -> Result<Request, Error> {
    Ok(client.get(url).bearer_auth(token.expose_secret()).build()?)
}

fn check_status(status: StatusCode) -> Result<(), Error> {
    match status {
        StatusCode::OK => Ok(()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::Denied),
        other => Err(Error::Status(other)),
    }
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn fetch<T: DeserializeOwned>(client: &Client, request: Request) -> Result<T, Error> {
    let response = client.execute(request).await?;
    check_status(response.status())?;
    Ok(response.json().await?)
}

#[derive(Default)]
struct Catalog {
    seen: usize,
    page: usize,
}

impl Catalog {
    fn next(&mut self, client: &Client, token: &SecretString, api: &str) -> Result<Request, Error> {
        self.page += 1;
        if self.page > 100 {
            return Err(Error::InvalidResponse);
        }
        request(
            client,
            token,
            format!("{api}/sizes?page={}&per_page=200", self.page),
        )
    }

    fn select(&mut self, page: Page, size: &str, region: &str) -> Result<Option<Quote>, Error> {
        self.seen += page.sizes.len();
        let done = self.seen >= page.meta.total || page.sizes.is_empty();
        if let Some(selected) = page.sizes.into_iter().find(|s| s.slug == size) {
            return selected.quote(region).map(Some);
        }
        if done {
            return Err(Error::Unavailable);
        }
        Ok(None)
    }
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub async fn quote(token: &SecretString, size: &str, region: &str) -> Result<Quote, Error> {
    measured!(
        "quote",
        async { quote_from(&client()?, API, token, size, region).await }.await
    )
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn quote_from(
    client: &Client,
    api: &str,
    token: &SecretString,
    size: &str,
    region: &str,
) -> Result<Quote, Error> {
    let mut catalog = Catalog::default();
    loop {
        let page = fetch(client, catalog.next(client, token, api)?).await?;
        if let Some(quote) = catalog.select(page, size, region)? {
            return Ok(quote);
        }
    }
}

#[derive(Deserialize)]
struct AccountResponse {
    account: Account,
}

#[derive(Deserialize)]
struct Account {
    uuid: String,
    team: Option<Team>,
}

#[derive(Deserialize)]
struct Team {
    uuid: String,
}

impl Account {
    fn owner(self) -> Result<Owner, Error> {
        let owner = match self.team {
            Some(team) => Owner::Team(team.uuid),
            None => Owner::User(self.uuid),
        };
        owner.validate()?;
        Ok(owner)
    }
}

#[derive(Deserialize)]
struct Matches {
    droplets: Vec<Droplet>,
    meta: Meta,
}

#[derive(Deserialize)]
struct Droplet {
    id: NonZeroU64,
    tags: Vec<String>,
    size_slug: String,
    region: Region,
}

#[derive(Deserialize)]
struct Region {
    slug: String,
}

impl Matches {
    fn unique(&self, review: &Review) -> Result<NonZeroU64, Error> {
        match (self.meta.total, self.droplets.as_slice()) {
            (0, []) => Err(Error::NotVisible),
            (1, [one])
                if one.tags.contains(&review.tag())
                    && one.region.slug == review.quote.region
                    && one.size_slug == review.quote.size =>
            {
                Ok(one.id)
            },
            _ => Err(Error::Conflict),
        }
    }
}

/// Resolve an uncertain submission using the original team and deployment tag.
/// No match, pagination, or multiple matches must never authorize another POST.
#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub async fn lookup(
    token: &SecretString,
    review: &Review,
    expected: &Owner,
) -> Result<NonZeroU64, Error> {
    measured!(
        "lookup",
        async {
            let client = client()?;
            let identity: AccountResponse =
                fetch(&client, request(&client, token, format!("{API}/account"))?).await?;
            if &identity.account.owner()? != expected {
                return Err(Error::WrongOwner);
            }
            let path = format!("{API}/droplets?tag_name={}&per_page=2", review.tag());
            let matches: Matches = fetch(&client, request(&client, token, path)?).await?;
            matches.unique(review)
        }
        .await
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use {
        crate::{
            digitalocean::{
                API, Account, Catalog, Matches, Page, check_status, client, quote_from,
            },
            error::Error,
            review::{Owner, Quote, Review},
        },
        reqwest::{Method, StatusCode, header::AUTHORIZATION},
        secrecy::SecretString,
        uuid::Uuid,
    };

    // Serve fixed HTTP responses over a real socket, exercising reqwest's
    // request serialization, response decoding and the complete page loop.
    async fn lookup_pages(responses: &[(u16, &str)]) -> Result<Quote, Error> {
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}/v2", listener.local_addr().unwrap());
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let token = SecretString::new("fixture".into());
        let serve = async {
            for (index, (status, body)) in responses.iter().enumerate() {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut lines = BufReader::new(&mut socket).lines();
                let path = format!("GET /v2/sizes?page={}&per_page=200 HTTP/1.1", index + 1);
                assert_eq!(lines.next_line().await.unwrap().unwrap(), path);
                let mut authorized = false;
                while let Some(line) = lines.next_line().await.unwrap() {
                    if line.is_empty() {
                        break;
                    }
                    authorized |= line.eq_ignore_ascii_case("authorization: Bearer fixture");
                }
                assert!(authorized);
                let response = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (result, ()) = tokio::join!(quote_from(&http, &api, &token, "s", "nyc3"), serve);
            result
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn catalog_http_follows_pages_and_rejects_failed_or_malformed_responses() {
        let first = r#"{"meta":{"total":2},"sizes":[{"slug":"other","regions":["nyc3"],"available":true,"price_hourly":1,"price_monthly":20}]}"#;
        let second = r#"{"meta":{"total":2},"sizes":[{"slug":"s","regions":["nyc3"],"available":true,"price_hourly":0.01,"price_monthly":6}]}"#;
        let quote = lookup_pages(&[(200, first), (200, second)]).await.unwrap();
        assert_eq!((quote.hourly_usd, quote.monthly_usd), (0.01, 6.0));
        assert!(matches!(
            lookup_pages(&[(200, first), (401, "denied")]).await,
            Err(Error::Denied)
        ));
        assert!(
            matches!(lookup_pages(&[(200, "{")]).await, Err(Error::Transport(error)) if error.is_decode())
        );
    }

    fn page(slug: &str, available: bool) -> Page {
        serde_json::from_value(serde_json::json!({
            "meta":{"total":2},
            "sizes":[{"slug":slug,"regions":["nyc3"],"available":available,
                "price_hourly":0.00893,"price_monthly":6.0}]
        }))
        .unwrap()
    }

    #[test]
    fn regional_availability_and_provider_prices() {
        let mut catalog = Catalog::default();
        let http = client().unwrap();
        let token = SecretString::new(Uuid::new_v4().to_string());
        for (number, slug) in [(1, "other"), (2, "selected")] {
            let request = catalog.next(&http, &token, API).unwrap();
            assert_eq!(request.method(), Method::GET);
            assert_eq!(
                request.url().as_str(),
                format!("https://api.digitalocean.com/v2/sizes?page={number}&per_page=200")
            );
            assert!(request.headers()[AUTHORIZATION].is_sensitive());
            let result = catalog
                .select(page(slug, true), "selected", "nyc3")
                .unwrap();
            if number == 1 {
                assert!(result.is_none());
            } else {
                let quote = result.unwrap();
                assert_eq!((quote.hourly_usd, quote.monthly_usd), (0.00893, 6.0));
            }
        }
        assert!(matches!(
            Catalog::default().select(page("s", false), "s", "nyc3"),
            Err(Error::Unavailable)
        ));
        assert!(matches!(
            Catalog::default().select(page("s", true), "s", "ams3"),
            Err(Error::Unavailable)
        ));
    }

    #[test]
    fn rejected_tokens_and_incomplete_catalogs_fail_closed() {
        for code in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
            assert!(matches!(check_status(code), Err(Error::Denied)));
        }
        assert!(matches!(
            check_status(StatusCode::FOUND),
            Err(Error::Status(StatusCode::FOUND))
        ));
        assert!(serde_json::from_str::<Page>(r#"{"sizes":[{}],"meta":{"total":1}}"#).is_err());
        let mut invalid = page("s", true);
        invalid.sizes[0].price_hourly = 0.0;
        assert!(matches!(
            Catalog::default().select(invalid, "s", "nyc3"),
            Err(Error::InvalidPrice)
        ));
    }

    #[test]
    fn original_team_and_one_exact_match_are_required() {
        let account: Account =
            serde_json::from_str(r#"{"uuid":"user","team":{"uuid":"team"}}"#).unwrap();
        assert!(account.owner().unwrap() == Owner::Team("team".into()));
        assert!(serde_json::from_str::<Account>(r#"{"uuid":"user","team":{}}"#).is_err());
        let review = Review {
            deployment_id: Uuid::new_v4(),
            quote: Quote {
                region: "nyc3".into(),
                size: "s".into(),
                hourly_usd: 0.00893,
                monthly_usd: 6.0,
            },
        };
        let droplet = serde_json::json!({"id":42,"tags":[review.tag()],"size_slug":"s","region":{"slug":"nyc3"}});
        let matches = |total: usize, droplets: Vec<serde_json::Value>| {
            serde_json::from_value::<Matches>(
                serde_json::json!({"meta":{"total":total},"droplets":droplets}),
            )
            .unwrap()
            .unique(&review)
        };
        assert_eq!(matches(1, vec![droplet.clone()]).unwrap().get(), 42);
        assert!(matches!(matches(0, vec![]), Err(Error::NotVisible)));
        assert!(matches!(
            matches(2, vec![droplet.clone()]),
            Err(Error::Conflict)
        ));
        assert!(matches!(
            matches(2, vec![droplet.clone(), droplet.clone()]),
            Err(Error::Conflict)
        ));
        for (field, value) in [
            ("tags", serde_json::json!(["other"])),
            ("region", serde_json::json!({"slug":"other"})),
            ("size_slug", serde_json::json!("other")),
        ] {
            let mut other = droplet.clone();
            other[field] = value;
            assert!(matches!(matches(1, vec![other]), Err(Error::Conflict)));
        }
    }
}
