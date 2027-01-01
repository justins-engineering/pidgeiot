//! Set-up helpers for the API tests, written apart from the product.
//!
//! They reach the product the way a customer or a device does: its public routes, Kratos's public
//! routes and the mail. No message printed here holds a token, a cookie, a password or a code.
//!
//! No test and no generator may make a well-formed EU VAT number, and no test may fire the schedule
//! with one stored. The backend then asks the real EU service, at an address that no setting changes
//! and that has no stub yet.

pub mod activity;
pub mod alerts;
pub mod customer;
pub mod dashboards;
pub mod db;
pub mod device;
pub mod firmware;
pub mod flock_firmware;
pub mod flocks;
pub mod forms;
pub mod fuzz;
pub mod http;
pub mod internal;
pub mod mail;
pub mod nul;
pub mod org_firmware;
pub mod orgs;
pub mod pigeons;
pub mod roles;
pub mod stack;
pub mod timing;

pub use customer::{Customer, Pigeon, new_customer, new_pigeon, shared_customer};
pub use db::db;
pub use firmware::Image;
pub use fuzz::fuzz;
pub use timing::{Timed, timed};
