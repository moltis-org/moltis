//! One durable deployment per desktop. Serialize every mutation across processes.
use std::{fs, io::ErrorKind, num::NonZeroU64, path::Path};

use {
    serde::{Deserialize, Serialize},
    uuid::Uuid,
};

use crate::{error::Error, observe::measured};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Quote {
    pub region: String,
    pub size: String,
    pub hourly_usd: f64,
    pub monthly_usd: f64,
}

impl Quote {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.region.trim().is_empty() || self.size.trim().is_empty() {
            return Err(Error::Unavailable);
        }
        if [self.hourly_usd, self.monthly_usd]
            .iter()
            .any(|rate| !rate.is_finite() || *rate <= 0.0)
        {
            return Err(Error::InvalidPrice);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub deployment_id: Uuid,
    pub quote: Quote,
}

impl Review {
    pub fn tag(&self) -> String {
        format!("moltis-{}", self.deployment_id)
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Team(String),
    User(String),
}

impl Owner {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let (Self::Team(id) | Self::User(id)) = self;
        if id.trim().is_empty() {
            return Err(Error::WrongOwner);
        }
        Ok(())
    }
}

/// Keep the original flat estimate readable. Nest it once a request could be
/// in flight so an older client cannot mistake a pending purchase for a draft.
#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Saved {
    Estimate(Review),
    Submitted {
        review: Review,
        owner: Owner,
        droplet_id: Option<NonZeroU64>,
    },
}

impl Saved {
    pub fn review(&self) -> &Review {
        match self {
            Self::Estimate(review) | Self::Submitted { review, .. } => review,
        }
    }
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn load(directory: &Path) -> Result<Option<Saved>, Error> {
    measured!("load", read(directory))
}

fn read(directory: &Path) -> Result<Option<Saved>, Error> {
    let bytes = match fs::read(directory.join("review.json")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRecord)?;
    let review = saved.review();
    if review.deployment_id.is_nil() || review.quote.validate().is_err() {
        return Err(Error::InvalidRecord);
    }
    if let Saved::Submitted { owner, .. } = &saved {
        owner.validate()?;
    }
    Ok(Some(saved))
}

fn update<T>(
    directory: &Path,
    change: impl FnOnce(Option<Saved>) -> Result<T, Error>,
) -> Result<T, Error> {
    fs::create_dir_all(directory)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("review.lock"))?;
    lock.lock()?;
    let result = change(read(directory)?)?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(result)
}

fn persist(directory: &Path, saved: &Saved) -> Result<(), Error> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut file, saved).map_err(std::io::Error::other)?;
    file.as_file().sync_all()?;
    file.persist(directory.join("review.json"))
        .map_err(|err| err.error)?;
    Ok(())
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn discard(directory: &Path, expected_id: Uuid) -> Result<(), Error> {
    measured!(
        "discard",
        update(directory, |saved| {
            let review = estimate(saved)?;
            if review.deployment_id != expected_id {
                return Err(Error::StaleReview);
            }
            fs::remove_file(directory.join("review.json"))?;
            Ok(())
        })
    )
}

fn estimate(saved: Option<Saved>) -> Result<Review, Error> {
    match saved {
        Some(Saved::Estimate(review)) => Ok(review),
        Some(Saved::Submitted { .. }) => Err(Error::AlreadySubmitted),
        None => Err(Error::StaleReview),
    }
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn save(directory: &Path, quote: Quote) -> Result<Saved, Error> {
    measured!(
        "save",
        update(directory, |saved| {
            quote.validate()?;
            match saved {
                Some(Saved::Submitted { .. }) => Err(Error::AlreadySubmitted),
                Some(Saved::Estimate(review)) if review.quote != quote => Err(Error::StaleReview),
                Some(existing) => Ok(existing),
                None => {
                    let saved = Saved::Estimate(Review {
                        deployment_id: Uuid::new_v4(),
                        quote,
                    });
                    persist(directory, &saved)?;
                    Ok(saved)
                },
            }
        })
    )
}

/// Reserve the sole submission after explicit confirmation and a fresh price
/// lookup. Only the winner can submit. Even a crash before sending must go
/// through reconciliation because a restart cannot establish what was sent.
#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn reserve_submission(
    directory: &Path,
    confirmed: &Review,
    owner: Owner,
    current: &Quote,
) -> Result<String, Error> {
    measured!(
        "reserve",
        update(directory, |saved| {
            let review = estimate(saved)?;
            if &review != confirmed {
                return Err(Error::StaleReview);
            }
            if &review.quote != current {
                return Err(Error::PriceChanged);
            }
            owner.validate()?;
            let tag = review.tag();
            persist(directory, &Saved::Submitted {
                review,
                owner,
                droplet_id: None,
            })?;
            Ok(tag)
        })
    )
}

/// Compare against the live record after network I/O. A delayed response
/// cannot retarget a deployment after another window has already recovered it.
#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn bind(
    directory: &Path,
    expected: &Review,
    account: &Owner,
    id: NonZeroU64,
) -> Result<Saved, Error> {
    measured!(
        "bind",
        update(directory, |saved| {
            let Some(Saved::Submitted {
                review,
                owner,
                droplet_id,
            }) = saved
            else {
                return Err(Error::StaleReview);
            };
            if &review != expected {
                return Err(Error::StaleReview);
            }
            if &owner != account {
                return Err(Error::WrongOwner);
            }
            if droplet_id.is_some_and(|known| known != id) {
                return Err(Error::Conflict);
            }
            let saved = Saved::Submitted {
                review,
                owner,
                droplet_id: Some(id),
            };
            if droplet_id.is_none() {
                persist(directory, &saved)?;
            }
            Ok(saved)
        })
    )
}
