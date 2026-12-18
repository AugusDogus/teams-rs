pub mod attendance;
pub mod client;
pub mod custom_emoji;
pub mod gate;
pub mod mail;
pub mod mail_filing;
pub mod mail_rules;
pub mod models;

pub use client::{OrgChart, OrgPerson, PeopleCard, PersonRef, TeamsClient};
pub use gate::{Change, LoopWrite, Mode, Refused};
