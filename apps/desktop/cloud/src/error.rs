use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Could not access the saved deployment: {0}")]
    Storage(#[from] std::io::Error),
    #[error("Invalid saved deployment. Check the review file before continuing.")]
    InvalidRecord,
    #[error("The saved review changed. Open it again.")]
    StaleReview,
    #[error("A deployment may already exist. Check its status before continuing.")]
    AlreadySubmitted,
    #[error("DigitalOcean pricing changed. Review the latest estimate before continuing.")]
    PriceChanged,
    #[error("DigitalOcean did not list this size in the selected region.")]
    Unavailable,
    #[error("DigitalOcean returned an invalid price.")]
    InvalidPrice,
    #[error("DigitalOcean request failed: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("DigitalOcean denied the request. Check the token and its read permissions.")]
    Denied,
    #[error("DigitalOcean returned HTTP {0}. Try again later.")]
    Status(reqwest::StatusCode),
    #[error("DigitalOcean returned incomplete or invalid data.")]
    InvalidResponse,
    #[error("Use a token for the original DigitalOcean account or team.")]
    WrongOwner,
    #[error("No Droplet is visible yet. Check again later with the same deployment ID.")]
    NotVisible,
    #[error("The Droplet identity is ambiguous. Check the deployment tag in DigitalOcean.")]
    Conflict,
}
