#![allow(clippy::unwrap_used)]

use std::{fs, num::NonZeroU64, path::Path, process::Command, thread};

use {
    moltis_desktop_cloud::{
        error::Error,
        review::{Owner, Quote, Saved, load, lock, reserve_submission},
    },
    uuid::Uuid,
};

fn quote() -> Quote {
    Quote {
        region: "nyc3".into(),
        size: "s-1vcpu-1gb".into(),
        hourly_usd: 0.00893,
        monthly_usd: 6.0,
    }
}

fn owner() -> Owner {
    Owner::Team("team-a".into())
}

fn save(dir: &Path, quote: Quote) -> Result<Saved, Error> {
    let revision = load(dir)?.revision;
    lock(dir)?.save(revision, owner(), quote)
}

#[test]
fn concurrent_reviews_resume_one_durable_identity() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let initial = load(dir)?.revision;
    let jobs = thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| lock(dir)?.save(initial, owner(), quote())))
            .collect();
        jobs.into_iter()
            .map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(jobs.iter().filter(|j| j.is_ok()).count(), 1);
    assert_eq!(
        jobs.iter()
            .filter(|j| matches!(j, Err(Error::StaleReview)))
            .count(),
        7
    );
    let saved = load(dir)?.saved.unwrap();
    let id = saved.review().deployment_id;
    assert_eq!(save(dir, quote())?.review(), saved.review());
    assert!(matches!(
        save(dir, Quote {
            monthly_usd: 7.0,
            ..quote()
        }),
        Err(Error::PriceChanged)
    ));
    assert!(matches!(
        lock(dir)?.discard(Uuid::new_v4()),
        Err(Error::StaleReview)
    ));
    lock(dir)?.discard(id)?;
    assert_ne!(save(dir, quote())?.review().deployment_id, id);
    Ok(())
}

#[test]
fn discard_invalidates_empty_and_existing_lookups_across_restart()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let empty = load(dir)?.revision;
    let saved = save(dir, quote())?;
    let id = saved.review().deployment_id;
    let identical_other = Owner::User("team-a".into());
    assert!(matches!(
        lock(dir)?.save(id, identical_other.clone(), quote()),
        Err(Error::WrongOwner)
    ));
    assert!(matches!(
        reserve_submission(dir, saved.review(), identical_other, &quote()),
        Err(Error::WrongOwner)
    ));
    let discarded = lock(dir)?.discard(id)?;
    let tombstone = fs::read(dir.join("review.json"))?;
    for revision in [empty, id] {
        assert!(matches!(
            lock(dir)?.save(revision, owner(), quote()),
            Err(Error::StaleReview)
        ));
        assert_eq!(fs::read(dir.join("review.json"))?, tombstone);
    }
    assert!(load(dir)?.saved.is_none());
    assert_eq!(load(dir)?.revision, discarded.revision);
    let recreated = lock(dir)?.save(discarded.revision, owner(), quote())?;
    assert_ne!(recreated.review().deployment_id, id);
    assert!(matches!(lock(dir)?.discard(id), Err(Error::StaleReview)));
    Ok(())
}

#[test]
fn only_one_submitter_wins_and_old_windows_cannot_retarget_it()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let saved = save(dir, quote())?;
    let review = saved.review();
    let changed = Quote {
        hourly_usd: 0.01,
        ..quote()
    };
    assert!(matches!(
        reserve_submission(dir, review, owner(), &changed),
        Err(Error::PriceChanged)
    ));
    let mut stale = review.clone();
    stale.deployment_id = Uuid::new_v4();
    assert!(matches!(
        reserve_submission(dir, &stale, owner(), &quote()),
        Err(Error::StaleReview)
    ));
    thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| reserve_submission(dir, review, owner(), &quote())))
            .collect();
        let mut winners = 0;
        for job in jobs {
            match job.join().unwrap() {
                Ok(tag) => {
                    assert_eq!(tag, review.tag());
                    winners += 1;
                },
                Err(Error::AlreadySubmitted) => {},
                Err(err) => panic!("unexpected reservation error: {err}"),
            }
        }
        assert_eq!(winners, 1);
    });
    assert!(matches!(
        lock(dir)?.discard(review.deployment_id),
        Err(Error::AlreadySubmitted)
    ));
    assert!(matches!(save(dir, quote()), Err(Error::AlreadySubmitted)));
    let id = NonZeroU64::new(123).unwrap();
    assert!(matches!(
        lock(dir)?.bind(review, &Owner::User("team-a".into()), id),
        Err(Error::WrongOwner)
    ));
    assert!(matches!(
        lock(dir)?.bind(&stale, &owner(), id),
        Err(Error::StaleReview)
    ));
    lock(dir)?.bind(review, &owner(), id)?;
    lock(dir)?.bind(review, &owner(), id)?;
    assert!(matches!(
        lock(dir)?.bind(review, &owner(), NonZeroU64::new(456).unwrap()),
        Err(Error::Conflict)
    ));
    assert!(
        matches!(load(dir)?.saved, Some(Saved::Submitted { droplet_id: Some(actual), .. }) if actual == id)
    );
    assert!(matches!(
        reserve_submission(dir, review, owner(), &quote()),
        Err(Error::AlreadySubmitted)
    ));
    Ok(())
}

#[test]
fn interruption_after_reservation_survives_process_exit() -> Result<(), Box<dyn std::error::Error>>
{
    const CHILD_DIR: &str = "MOLTIS_CLOUD_TEST_SUBMISSION_DIR";
    if let Some(path) = std::env::var_os(CHILD_DIR) {
        let dir = Path::new(&path);
        let saved = load(dir)?.saved.unwrap();
        reserve_submission(dir, saved.review(), owner(), &quote())?;
        // Simulate the creator exiting before a provider response is recorded.
        std::process::exit(42);
    }
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let original = save(dir, quote())?;
    let result = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "interruption_after_reservation_survives_process_exit",
        ])
        .env(CHILD_DIR, dir)
        .status()?;
    assert_eq!(result.code(), Some(42));
    let resumed = load(dir)?.saved.unwrap();
    assert_eq!(resumed.review(), original.review());
    assert!(matches!(resumed, Saved::Submitted {
        droplet_id: None,
        ..
    }));
    assert!(matches!(
        reserve_submission(dir, original.review(), owner(), &quote()),
        Err(Error::AlreadySubmitted)
    ));
    let path = dir.join("review.json");
    // Legacy readers require both fields at the top level to allow discard.
    let submitted: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert!(submitted.get("deployment_id").is_none());
    assert!(submitted.get("quote").is_none());
    for (field, invalid) in [
        ("owner", serde_json::Value::Null),
        ("droplet_id", serde_json::json!(0)),
        ("phase", serde_json::json!("unexpected")),
    ] {
        let mut damaged = submitted.clone();
        damaged[field] = invalid;
        let bytes = serde_json::to_vec(&damaged)?;
        fs::write(&path, &bytes)?;
        assert!(matches!(save(dir, quote()), Err(Error::InvalidRecord)));
        assert!(matches!(
            lock(dir).and_then(|current| current.discard(original.review().deployment_id)),
            Err(Error::InvalidRecord)
        ));
        assert_eq!(fs::read(&path)?, bytes);
    }
    Ok(())
}

#[test]
fn old_estimate_loads_and_invalid_records_fail_closed() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let path = dir.join("review.json");
    let legacy = serde_json::json!({"deployment_id": Uuid::new_v4(), "quote": quote()});
    fs::write(&path, serde_json::to_vec(&legacy)?)?;
    let saved = load(dir)?.saved.unwrap();
    assert_eq!(serde_json::to_value(&saved)?, legacy);
    assert!(matches!(
        reserve_submission(dir, saved.review(), owner(), &quote()),
        Err(Error::WrongOwner)
    ));
    assert!(matches!(save(dir, quote()), Err(Error::WrongOwner)));
    for bad in [
        "incomplete".into(),
        legacy
            .to_string()
            .replace(&saved.review().deployment_id.to_string(), "invalid"),
        format!(r#"{{"phase":"unknown",{}"#, &legacy.to_string()[1..]),
    ] {
        fs::write(&path, &bad)?;
        assert!(matches!(save(dir, quote()), Err(Error::InvalidRecord)));
        assert_eq!(fs::read_to_string(&path)?, bad);
    }
    Ok(())
}
