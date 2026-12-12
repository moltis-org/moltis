use std::{fs, io::ErrorKind, path::Path};

use {
    anyhow::{Context, bail},
    serde::{Deserialize, Serialize},
    uuid::Uuid,
};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Quote {
    pub region: String,
    pub size: String,
    pub hourly_usd: f64,
    pub monthly_usd: f64,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct Review {
    pub deployment_id: String,
    pub quote: Quote,
}

pub fn load(directory: &Path) -> anyhow::Result<Option<Review>> {
    match fs::File::open(directory.join("review.json")) {
        Ok(file) => Ok(Some(
            serde_json::from_reader(file).context("invalid saved deployment review")?,
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn writer(directory: &Path) -> anyhow::Result<fs::File> {
    fs::create_dir_all(directory)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("review.lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn discard(directory: &Path, expected_id: &str) -> anyhow::Result<()> {
    let _lock = writer(directory)?;
    let saved = load(directory)?.context("No review to discard")?;
    if saved.deployment_id != expected_id {
        bail!("The saved review changed. Open it again.");
    }
    fs::remove_file(directory.join("review.json"))?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(())
}

/// Publish a complete review once. Concurrent requests for the same quote converge
/// on the same ID. A different price or region requires explicitly clearing it.
pub fn save(directory: &Path, quote: Quote) -> anyhow::Result<Review> {
    let _lock = writer(directory)?;
    if let Some(saved) = load(directory)? {
        if saved.quote != quote {
            bail!("A different review is already saved. Open or discard it first.");
        }
        return Ok(saved);
    }
    let review = Review {
        deployment_id: Uuid::new_v4().to_string(),
        quote,
    };
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut file, &review)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(directory.join("review.json"))?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(review)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use {
        crate::review::{Quote, discard, load, save},
        std::{fs, thread},
    };

    #[test]
    fn concurrent_reviews_resume_one_durable_identity() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let quote = Quote {
            region: "nyc3".into(),
            size: "s-1vcpu-1gb".into(),
            hourly_usd: 0.00893,
            monthly_usd: 6.0,
        };
        thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| save(dir, quote.clone()).unwrap()))
                .collect();
            let ids: Vec<_> = jobs
                .into_iter()
                .map(|j| j.join().unwrap().deployment_id)
                .collect();
            assert!(ids.iter().all(|id| *id == ids[0]));
            assert_eq!(load(dir).unwrap().unwrap().deployment_id, ids[0]);
        });
        assert!(
            save(dir, Quote {
                monthly_usd: 7.0,
                ..quote.clone()
            })
            .is_err()
        );
        let id = load(dir).unwrap().unwrap().deployment_id;
        assert!(discard(dir, "stale-id").is_err());
        discard(dir, &id).unwrap();
        assert_ne!(save(dir, quote.clone()).unwrap().deployment_id, id);
        fs::write(dir.join("review.json"), b"incomplete").unwrap();
        assert!(save(dir, quote).is_err());
    }
}
