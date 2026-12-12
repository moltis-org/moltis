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

/// Keep legacy flat estimates readable. Distinct shapes keep older readers
/// from treating owner-bound or submitted records as unowned drafts.
#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Saved {
    // Legacy unowned estimates are historical and cannot be reserved.
    Estimate(Review),
    Quoted {
        estimate: Review,
        estimated_for: Owner,
    },
    Submitted {
        review: Review,
        owner: Owner,
        droplet_id: Option<NonZeroU64>,
    },
}

impl Saved {
    pub fn review(&self) -> &Review {
        match self {
            Self::Estimate(review)
            | Self::Quoted {
                estimate: review, ..
            }
            | Self::Submitted { review, .. } => review,
        }
    }
}

/// A discarded review must differ from an empty directory even after restart.
/// Otherwise a lookup started before create + discard could recreate the draft.
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Record {
    Saved(Saved),
    Discarded { discarded: Uuid },
}

pub struct Snapshot {
    pub revision: Uuid,
    pub saved: Option<Saved>,
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
pub fn load(directory: &Path) -> Result<Snapshot, Error> {
    measured!("load", read(directory))
}

fn read(directory: &Path) -> Result<Snapshot, Error> {
    let bytes = match fs::read(directory.join("review.json")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(Snapshot {
                revision: Uuid::nil(),
                saved: None,
            });
        },
        Err(err) => return Err(err.into()),
    };
    match serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRecord)? {
        Record::Discarded { discarded } if !discarded.is_nil() => Ok(Snapshot {
            revision: discarded,
            saved: None,
        }),
        Record::Discarded { .. } => Err(Error::InvalidRecord),
        Record::Saved(saved) => {
            let review = saved.review();
            if review.deployment_id.is_nil() || review.quote.validate().is_err() {
                return Err(Error::InvalidRecord);
            }
            if let Saved::Submitted { owner, .. }
            | Saved::Quoted {
                estimated_for: owner,
                ..
            } = &saved
            {
                owner.validate()?;
            }
            Ok(Snapshot {
                revision: review.deployment_id,
                saved: Some(saved),
            })
        },
    }
}

/// Acquire only after remote reads. Callers can recheck cancellation after
/// waiting for other windows and before committing a single mutation.
pub struct Locked<'a> {
    directory: &'a Path,
    _lock: fs::File,
    snapshot: Snapshot,
}

pub fn lock(directory: &Path) -> Result<Locked<'_>, Error> {
    fs::create_dir_all(directory)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("review.lock"))?;
    lock.lock()?;
    Ok(Locked {
        directory,
        _lock: lock,
        snapshot: read(directory)?,
    })
}

fn persist(directory: &Path, record: &Record) -> Result<(), Error> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut file, record).map_err(std::io::Error::other)?;
    file.as_file().sync_all()?;
    file.persist(directory.join("review.json"))
        .map_err(|err| err.error)?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(())
}

fn estimate(saved: Option<Saved>) -> Result<(Review, Option<Owner>), Error> {
    match saved {
        Some(Saved::Estimate(review)) => Ok((review, None)),
        Some(Saved::Quoted {
            estimate,
            estimated_for,
        }) => Ok((estimate, Some(estimated_for))),
        Some(Saved::Submitted { .. }) => Err(Error::AlreadySubmitted),
        None => Err(Error::StaleReview),
    }
}

impl Locked<'_> {
    pub fn discard(self, expected_id: Uuid) -> Result<Snapshot, Error> {
        let (review, _) = estimate(self.snapshot.saved)?;
        if review.deployment_id != expected_id {
            return Err(Error::StaleReview);
        }
        let revision = Uuid::new_v4();
        measured!(
            "discard",
            persist(self.directory, &Record::Discarded {
                discarded: revision
            })
        )?;
        Ok(Snapshot {
            revision,
            saved: None,
        })
    }

    pub fn save(self, expected_revision: Uuid, owner: Owner, quote: Quote) -> Result<Saved, Error> {
        quote.validate()?;
        owner.validate()?;
        if self.snapshot.revision != expected_revision {
            return Err(Error::StaleReview);
        }
        if let Some(saved) = self.snapshot.saved {
            return match &saved {
                Saved::Submitted { .. } => Err(Error::AlreadySubmitted),
                Saved::Quoted {
                    estimated_for,
                    estimate,
                } if estimated_for == &owner => {
                    if estimate.quote != quote {
                        return Err(Error::PriceChanged);
                    }
                    Ok(saved)
                },
                _ => Err(Error::WrongOwner),
            };
        }
        let saved = Saved::Quoted {
            estimate: Review {
                deployment_id: Uuid::new_v4(),
                quote,
            },
            estimated_for: owner,
        };
        measured!(
            "save",
            persist(self.directory, &Record::Saved(saved.clone()))
        )?;
        Ok(saved)
    }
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
    let locked = lock(directory)?;
    let (review, estimated_for) = estimate(locked.snapshot.saved)?;
    if &review != confirmed {
        return Err(Error::StaleReview);
    }
    if estimated_for.as_ref() != Some(&owner) {
        return Err(Error::WrongOwner);
    }
    if &review.quote != current {
        return Err(Error::PriceChanged);
    }
    let tag = review.tag();
    measured!(
        "reserve",
        persist(
            directory,
            &Record::Saved(Saved::Submitted {
                review,
                owner,
                droplet_id: None
            })
        )
    )?;
    Ok(tag)
}

impl Locked<'_> {
    /// Never replace the ID if another window recovered first.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub fn bind(self, expected: &Review, account: &Owner, id: NonZeroU64) -> Result<Saved, Error> {
        let Some(Saved::Submitted {
            review,
            owner,
            droplet_id,
        }) = self.snapshot.saved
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
            measured!(
                "bind",
                persist(self.directory, &Record::Saved(saved.clone()))
            )?;
        }
        Ok(saved)
    }
}
