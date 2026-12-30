// Body of the after-registration signup web hook: what Kratos posts to
// dovecote's POST /internal/signup (capsules::SignupHookPayload).
//
// dovecote reads the email for its domain and never stores it. The IP address
// and browser the signup came from are not sent, for the reason
// consent-registration.jsonnet gives.
function(ctx) {
  identity_id: ctx.identity.id,
  email: ctx.identity.traits.email,
}
