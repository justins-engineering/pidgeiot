//! Integration tests at the API. They run against the test stack: see `scripts/test integration`.

mod device_limiters;
mod device_shadow;
mod device_shadow_answers;
mod device_shadow_fuzz;
mod device_shadow_refusals_fuzz;
mod device_shadow_usage;
mod device_values;
mod device_values_fuzz;
mod helpers;
mod internal_consent;
mod internal_consent_fuzz;
mod internal_device_psk;
mod internal_device_psk_fuzz;
mod internal_signup;
mod internal_signup_fuzz;
mod refusals;
mod token_refresh;
mod token_refresh_fuzz;
