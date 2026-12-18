# API at a glance

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> SigningIn: start() or the first call
    SigningIn --> SignedIn: the person allowed the code
    SigningIn --> Idle: the issuer did not answer (the next call tries again)
    SigningIn --> SignedOut: denied, expired, or not a Bearer token
    SignedIn --> SignedIn: renewed (a rotated refresh token replaces the old one)
    SignedIn --> SignedOut: the renewal was refused, or no refresh token at expiry
    SignedOut --> [*]: every call is Auth until the process restarts
```

The states are `Phase` in `src/lib.rs`.

## API at a glance
