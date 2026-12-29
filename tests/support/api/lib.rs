//! Set-up helpers for the API tests, written apart from the product.
//!
//! They reach the product the way a customer or a device does: its public routes, Kratos's public
//! routes and the mail. No message printed here holds a token, a cookie, a password or a code.

pub mod customer;
pub mod db;
pub mod fuzz;
pub mod http;
pub mod mail;
pub mod stack;
pub mod timing;

pub use customer::{Customer, Pigeon, new_customer, new_pigeon, shared_customer};
pub use db::db;
pub use fuzz::fuzz;
pub use timing::{Timed, timed};
