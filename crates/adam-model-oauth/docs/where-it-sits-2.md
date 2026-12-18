# Where it sits (2)

```mermaid
sequenceDiagram
    participant H as host (adam-service)
    participant D as DeviceGrant
    participant I as issuer
    participant P as person
    participant M as model endpoint
    H->>D: start()
    D->>I: GET /.well-known/openid-configuration
    D->>I: POST device_authorization (client_id, scope)
    I-->>D: device_code, user_code, verification_uri, interval
    D-->>P: SignInPrompt::show (LogPrompt: a WARN line)
    loop every interval until answered or expired
        D->>I: POST token (device_code)
        I-->>D: authorization_pending / slow_down / the tokens
    end
    P->>I: signs in, allows the code
    H->>D: headers() for a model call
    D-->>H: Authorization: Bearer access
    H->>M: the call
    Note over D,I: renew_before the expiry, or after a 401: POST token (refresh_token)
```
