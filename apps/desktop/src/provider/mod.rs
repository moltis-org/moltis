//! Moonframe [`moonframe::AsyncNative`] provider bridging Luau mods (`provider:moltis`)
//! with the local or remote Moltis daemon.

pub(crate) mod action_target;
#[cfg(test)]
mod catalog_tests;
mod cloud;
mod connection;
pub mod demo;
mod demo_external_agents;
mod demo_fixtures;
mod demo_records;
mod demo_seed;
mod desktop;
pub(crate) mod external_agents;
mod guest;
mod guest_media;
mod guest_policy;
mod guest_turn;
#[cfg(all(target_os = "macos", feature = "local-daemon"))]
mod guest_video;
mod http;
mod knowledge;
mod onboarding;
pub mod state;
mod voice;

pub use desktop::MoltisProvider;
