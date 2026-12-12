use std::time::Duration;

use {
    anyhow::{Context, bail},
    secrecy::{ExposeSecret, SecretString},
    serde::Deserialize,
};

use crate::review::Quote;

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
    fn quote(self, region: &str) -> anyhow::Result<Quote> {
        if !self.available || !self.regions.iter().any(|r| r == region) {
            bail!("{} is unavailable in {region}", self.slug);
        }
        if self.price_hourly <= 0.0 || self.price_monthly <= 0.0 {
            bail!("DigitalOcean returned an invalid price");
        }
        Ok(Quote {
            size: self.slug,
            region: region.to_owned(),
            hourly_usd: self.price_hourly,
            monthly_usd: self.price_monthly,
        })
    }
}

/// Look up the provider's current base compute price for the selected region.
pub async fn quote(token: &SecretString, size: &str, region: &str) -> anyhow::Result<Quote> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut count = 0;
    for page in 1..=100 {
        let result: Page = client
            .get(format!("https://api.digitalocean.com/v2/sizes?page={page}&per_page=200"))
            .bearer_auth(token.expose_secret())
            .send()
            .await?
            .error_for_status()
            .context("DigitalOcean size lookup failed. Check the token and its sizes:read and regions:read scopes")?
            .json()
            .await?;
        count += result.sizes.len();
        let finished = result.sizes.is_empty() || count >= result.meta.total;
        if let Some(selected) = result.sizes.into_iter().find(|s| s.slug == size) {
            return selected.quote(region);
        }
        if finished {
            break;
        }
    }
    bail!("DigitalOcean did not list size {size}");
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use crate::digitalocean::Size;

    fn size(available: bool) -> Size {
        Size {
            slug: "s-1vcpu-1gb".into(),
            regions: vec!["nyc3".into()],
            available,
            price_hourly: 0.00893,
            price_monthly: 6.0,
        }
    }

    #[test]
    fn regional_availability_and_provider_prices() {
        assert!(size(true).quote("nyc1").is_err());
        assert!(size(false).quote("nyc3").is_err());
        let quote = size(true).quote("nyc3").unwrap();
        assert_eq!((quote.hourly_usd, quote.monthly_usd), (0.00893, 6.0));
    }
}
